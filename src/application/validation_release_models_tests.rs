//! Synthetic model decisions, using the original fitter/Tune selector where selection matters.
use super::*;
use crate::{
    application::{
        comparison_tuning_preparation::ComparisonTuningResult,
        error::AppError,
        validation_sensitivity::{ValidationSensitivityCandidate, ValidationSensitivityTraining},
    },
    domain::{
        comparison_b0::{
            ComparisonB0Control, ComparisonB0ControlKind as Kind,
            ComparisonB0ControlStatus as Control, ComparisonB0TrainingState as State,
        },
        comparison_linear::{
            ComparisonCandidateFailure, ComparisonCandidateFailureStage,
            ComparisonCandidateFitStatus as Fit,
        },
        comparison_scaling::tests::value,
        comparison_statistics::tests::label,
        comparison_tuning::{
            ComparisonTuningLossStatus as Loss, ComparisonTuningStatus,
            tests::{Fixture, dataset},
        },
        error::DomainError,
        validation_scope::ValidationComponent as Component,
    },
};
use models::ValidationModelGap as Gap;

fn training(f: &Fixture) -> ValidationSensitivityTraining<'_> {
    ValidationSensitivityTraining::Calculated {
        candidate_hash: f.model.content_hash(),
        parameter_hash: f.model.parameter_hash(),
        capability: f.model.original_capability(),
        eligibility: f.model.training(),
        candidates: f
            .model
            .candidates()
            .iter()
            .map(|c| ValidationSensitivityCandidate {
                penalty: &c.penalty,
                status: c.status,
                error: c.error.as_ref(),
            })
            .collect(),
    }
}
fn tuning(f: &Fixture) -> ComparisonTuningResult {
    ComparisonTuningResult::Calculated {
        selection: Box::new(f.select()),
    }
}
fn run(f: &Fixture) -> ValidationComponentReadiness {
    models::linear(
        Component::B1,
        &training(f),
        &tuning(f),
        [false],
        &mut 0,
        &|| Ok(()),
    )
    .unwrap()
}
fn control(status: Control) -> ComparisonB0Control {
    ComparisonB0Control {
        kind: Kind::TrainingMean,
        status,
        value: (status == Control::Available).then(|| "1".into()),
        error: (status == Control::NumericalFailure)
            .then(|| DomainError::new("numerical_failure", "synthetic_mean", "original overflow")),
    }
}

#[test]
fn original_selected_candidate_is_required_even_when_every_fit_succeeds() {
    let selected = Fixture::new(dataset(8));
    let result = run(&selected);
    assert!(result.model_ready);
    assert_eq!(result.selected_penalty.as_deref(), Some("0.001"));
    assert!(result.gaps.is_empty());
    let no_tune = Fixture::new(dataset(0));
    assert!(
        no_tune
            .model
            .candidates()
            .iter()
            .all(|c| c.status == Fit::Fitted)
    );
    let result = run(&no_tune);
    assert!(!result.model_ready);
    assert_eq!(result.selected_penalty, None);
    assert_eq!(result.gaps, [Gap::NoSelectedCandidate]);
}

#[test]
fn unselected_tune_failures_do_not_erase_the_actual_selected_model() {
    let mut cases = dataset(8);
    value(&mut cases[32], 0, "1");
    label(&mut cases[32], "0.00000000000001");
    let f = Fixture::new(cases.clone());
    let selection = f.select();
    assert!(
        selection.losses()[..2]
            .iter()
            .all(|l| l.status == Loss::NumericalFailure)
    );
    let before = content_hash(&selection).unwrap();
    let result = run(&f);
    assert!(result.model_ready);
    assert_eq!(result.selected_penalty.as_deref(), Some("0.1"));
    assert_eq!(content_hash(&f.select()).unwrap(), before);
    value(&mut cases[32], 0, "2");
    let f = Fixture::new(cases);
    assert!(
        f.select()
            .losses()
            .iter()
            .all(|l| l.status == Loss::NumericalFailure)
    );
    assert_eq!(run(&f).gaps, [Gap::NoSelectedCandidate]);
}

#[test]
fn original_fit_failures_remain_unselected_without_hiding_other_candidates() {
    let mut cases = dataset(8);
    for (i, c) in cases[..32].iter_mut().enumerate() {
        value(c, 0, &(i % 3).to_string());
        label(c, &((i % 3) as u64 * 1_000_000_000_000).to_string());
    }
    let f = Fixture::new(cases);
    let before = content_hash(&(&f.model, f.select())).unwrap();
    assert!(
        f.model
            .candidates()
            .iter()
            .any(|c| c.status == Fit::NumericalFailure)
    );
    let selection = f.select();
    let result = run(&f);
    assert_eq!(
        result.model_ready,
        selection.status() == ComparisonTuningStatus::Selected
    );
    assert_eq!(
        result.selected_penalty.as_deref(),
        selection.selected_penalty()
    );
    assert_eq!(content_hash(&(&f.model, f.select())).unwrap(), before);
}

#[test]
fn empty_training_keeps_exclusion_and_unfitted_and_unselected_gaps() {
    let f = Fixture::new(vec![]);
    let result = run(&f);
    assert!(!result.model_ready);
    assert_eq!(
        result.gaps,
        [
            Gap::TrainingExcluded,
            Gap::NoFittedCandidate,
            Gap::NoSelectedCandidate
        ]
    );
}

#[test]
fn candidate_and_batch_numerical_failures_are_not_an_empty_success() {
    let failure = ComparisonCandidateFailure {
        stage: ComparisonCandidateFailureStage::Statistics,
        batch: Some(3),
        error: DomainError::new(
            "numerical_failure",
            "synthetic_statistics",
            "original overflow",
        ),
    };
    let before = content_hash(&failure).unwrap();
    let training = ValidationSensitivityTraining::NumericalFailure { failure: &failure };
    let tuning = ComparisonTuningResult::CandidateNumericalFailure {
        failure: failure.clone(),
    };
    let result = models::linear(
        Component::B6,
        &training,
        &tuning,
        [false, true],
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(result.component, Component::B6);
    assert!(!result.model_ready);
    assert_eq!(
        result.gaps,
        [
            Gap::OriginalBatchNumericalFailure,
            Gap::TrainingNumericalFailure,
            Gap::TuningNumericalFailure,
            Gap::NoSelectedCandidate
        ]
    );
    assert_eq!(content_hash(&failure).unwrap(), before);
}

#[test]
fn mismatched_selected_candidate_and_failed_batch_are_rejected() {
    let f = Fixture::new(dataset(8));
    let tuning = tuning(&f);
    let mut altered = training(&f);
    let ValidationSensitivityTraining::Calculated { candidates, .. } = &mut altered else {
        unreachable!()
    };
    candidates.retain(|c| c.penalty != "0.001");
    assert_eq!(
        models::linear(Component::B1, &altered, &tuning, [], &mut 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        models::linear(
            Component::B1,
            &training(&f),
            &tuning,
            [true],
            &mut 0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
}

#[test]
fn b0_controls_keep_independent_history_random_and_single_class_states() {
    let result = models::b0(0, State::NoTrainingData, &control(Control::NoTrainingData)).unwrap();
    assert_eq!(
        result[0].gaps,
        [Gap::NoTrainingSamples, Gap::HistoricalControlUnavailable]
    );
    assert_eq!(result[1].gaps, [Gap::NoTrainingSamples]);
    let result = models::b0(32, State::Available, &control(Control::NumericalFailure)).unwrap();
    assert_eq!(result[0].component, Component::B0Historical);
    assert_eq!(result[0].gaps, [Gap::HistoricalNumericalFailure]);
    assert_eq!(result[1].component, Component::B0Random);
    assert!(result[1].model_ready);
    for state in [State::Available, State::SingleClass] {
        assert!(
            models::b0(32, state, &control(Control::Available))
                .unwrap()
                .iter()
                .all(|c| c.model_ready)
        );
    }
}

#[test]
fn contradictory_b0_training_or_per_row_status_cannot_be_frozen_model_readiness() {
    for (count, state, status) in [
        (0, State::Available, Control::Available),
        (1, State::NoTrainingData, Control::NoTrainingData),
        (0, State::NoTrainingData, Control::Available),
        (1, State::Available, Control::InputExcluded),
    ] {
        assert_eq!(
            models::b0(count, state, &control(status))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}

#[test]
fn cancellation_and_cumulative_visit_limit_preserve_original_models() {
    let f = Fixture::new(dataset(8));
    let training = training(&f);
    let tuning = tuning(&f);
    let before = content_hash(&(&training, &tuning)).unwrap();
    let mut used = 0;
    models::linear(
        Component::B1,
        &training,
        &tuning,
        [false; 2],
        &mut used,
        &|| Ok(()),
    )
    .unwrap();
    let max = ValidationRules::baseline().maximum_visits;
    let mut exact = max - used;
    models::linear(
        Component::B1,
        &training,
        &tuning,
        [false; 2],
        &mut exact,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(exact, max);
    assert_eq!(
        models::linear(
            Component::B1,
            &training,
            &tuning,
            [false; 2],
            &mut (max - used + 1),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    let calls = std::sync::atomic::AtomicUsize::new(0);
    for stop in [0, used / 2, used - 1] {
        calls.store(0, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            models::linear(
                Component::B1,
                &training,
                &tuning,
                [false; 2],
                &mut 0,
                &|| {
                    if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == stop {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                }
            )
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    assert_eq!(content_hash(&(&training, &tuning)).unwrap(), before);
}

#[test]
fn full_original_source_limits_are_independent_of_successful_fitting() {
    let f = Fixture::new(dataset(8));
    assert!(run(&f).model_ready);
    let caps = &f.template.capabilities;
    let before = content_hash(caps).unwrap();
    let result = source_gaps(caps);
    assert!(result.contains(&ValidationSourceGap::ExploratorySource));
    assert!(result.contains(&ValidationSourceGap::SyntheticEvidence));
    assert!(result.contains(&ValidationSourceGap::OriginalSourceNotResearchEligible));
    assert_eq!(
        result.contains(&ValidationSourceGap::LimitedFeatureScope),
        caps.limited_scope
    );
    assert_eq!(content_hash(caps).unwrap(), before);
}
