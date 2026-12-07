use super::*;
use crate::{
    application::{
        comparison_statistics_preparation::ComparisonStatisticsFailureStage,
        comparison_training::ComparisonTrainingScale, error::AppError,
        validation_comparison_model_history::ValidationCandidateFitEvidence,
        validation_comparison_publications::ValidationStatisticsEvidence,
    },
    domain::{
        comparison_linear::{ComparisonCandidateFit, ComparisonCandidateFitStatus},
        comparison_scaling::tests::value,
        comparison_statistics::tests::{label, stage},
        comparison_tuning::{
            ComparisonTuningStatus,
            tests::{Fixture, dataset},
        },
        error::DomainError,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};
fn key(n: usize) -> ValidationObservationKey {
    ValidationObservationKey {
        session_date: chrono::NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
        observation_id: format!("{n:064x}"),
    }
}
fn evidence(phase: ValidationComparisonUsePhase, range: Range<usize>) -> Evidence<'static> {
    Evidence {
        source_index: 1,
        job_id: Uuid::from_u128(2),
        phase,
        baseline: Some(ResearchBaseline::B1),
        penalty: None,
        stage: Some(ResearchStage::Train),
        receipt: None,
        at: DateTime::from_timestamp(1000, 0).unwrap(),
        body_hash: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        range,
    }
}
fn rows(keys: &[ValidationObservationKey], first: usize) -> Vec<UseRow<'_>> {
    keys.iter()
        .enumerate()
        .map(|(i, k)| UseRow {
            ordinal: first + i,
            stage: Some(ResearchStage::Train),
            label: 0,
            mask: 2,
            key: k,
            scope_source: Some(4),
        })
        .collect()
}
fn fit(original: &ComparisonCandidateFit) -> ValidationCandidateFitEvidence {
    ValidationCandidateFitEvidence {
        penalty: original.penalty.clone(),
        status: original.status,
        error: original.error.clone(),
        parameter_hash: original
            .solution
            .as_ref()
            .map(|s| s.parameter_hash().to_owned()),
    }
}
#[test]
fn actual_fitted_candidates_keep_scored_tune_even_when_final_selection_is_not_selected() {
    for count in [0, 1, 8] {
        let fixture = Fixture::new(dataset(count));
        let selection = fixture.select();
        assert_eq!(
            selection.status(),
            if count == 8 {
                ComparisonTuningStatus::Selected
            } else {
                ComparisonTuningStatus::NotSelected
            }
        );
        let inputs = rules::tuning_inputs(&selection).unwrap();
        assert_eq!(inputs.expected_used, Some(count));
        for (original, loss) in fixture.model.candidates().iter().zip(selection.losses()) {
            let candidate = fit(original);
            assert_eq!(candidate.status, ComparisonCandidateFitStatus::Fitted);
            let training = rules::candidate(fixture.model.training(), &candidate).unwrap();
            assert_eq!(training.selection, Selection::Eligible);
            assert_eq!(training.expected_used, Some(32));
            let scored = rules::score(&selection, &candidate, loss).unwrap();
            assert_eq!(scored.expected_used, Some(count));
            assert_eq!(
                scored.selection,
                if count > 0 {
                    Selection::Eligible
                } else {
                    Selection::None
                }
            );
            let json = serde_json::to_value(&scored.outcome).unwrap();
            assert_eq!(json["loss"], serde_json::to_value(loss).unwrap());
        }
    }
}
#[test]
fn insufficient_training_can_read_tune_labels_without_fitting_or_scoring() {
    let mut cases = dataset(0);
    cases.truncate(3);
    let mut tune = cases[0].clone();
    stage(&mut tune, ResearchStage::Tune);
    crate::domain::comparison_scaling::tests::identify(&mut tune, 100);
    cases.push(tune);
    let fixture = Fixture::new(cases);
    let selection = fixture.select();
    assert_eq!(selection.used_samples(), 1);
    assert_eq!(selection.status(), ComparisonTuningStatus::NotSelected);
    assert_eq!(
        rules::tuning_inputs(&selection).unwrap().expected_used,
        Some(1)
    );
    for (original, loss) in fixture.model.candidates().iter().zip(selection.losses()) {
        let candidate = fit(original);
        assert_eq!(
            candidate.status,
            ComparisonCandidateFitStatus::TrainingUnavailable
        );
        let trained = rules::candidate(fixture.model.training(), &candidate).unwrap();
        assert_eq!(trained.selection, Selection::None);
        assert_eq!(trained.expected_used, Some(0));
        assert_eq!(trained.expected_eligible, Some(3));
        assert_eq!(
            rules::score(&selection, &candidate, loss)
                .unwrap()
                .selection,
            Selection::None
        );
    }
}
#[test]
fn actual_solver_failure_is_a_training_attempt_but_does_not_fabricate_tune_scores() {
    let mut cases = dataset(8);
    for (i, c) in cases[..32].iter_mut().enumerate() {
        value(c, 0, &(i % 3).to_string());
        label(c, &((i % 3) as u64 * 1_000_000_000_000).to_string());
    }
    let fixture = Fixture::new(cases);
    let selection = fixture.select();
    let mut failed = 0;
    for (original, loss) in fixture.model.candidates().iter().zip(selection.losses()) {
        let candidate = fit(original);
        if candidate.status == ComparisonCandidateFitStatus::NumericalFailure {
            failed += 1;
            let trained = rules::candidate(fixture.model.training(), &candidate).unwrap();
            assert_eq!(trained.selection, Selection::Eligible);
            assert_eq!(trained.expected_used, Some(32));
            assert!(candidate.error.is_some());
            let scored = rules::score(&selection, &candidate, loss).unwrap();
            assert_eq!(scored.selection, Selection::None);
            assert_eq!(scored.expected_used, Some(0));
            assert_eq!(loss.fit_error, candidate.error);
        }
    }
    assert!(failed > 0);
}

#[test]
fn actual_failed_tune_row_keeps_all_attempts_and_original_failure() {
    let mut cases = dataset(8);
    value(&mut cases[32], 0, "1");
    label(&mut cases[32], "0.00000000000001");
    let fixture = Fixture::new(cases);
    let selected = fixture.select();
    let mut failures = 0;
    for (original, loss) in fixture.model.candidates().iter().zip(selected.losses()) {
        let fit = fit(original);
        let plan = rules::score(&selected, &fit, loss).unwrap();
        assert_eq!(plan.selection, Selection::Eligible);
        assert_eq!(plan.expected_used, Some(8));
        if loss.failed_samples > 0 {
            failures += 1;
            assert_eq!((loss.scored_samples, loss.failed_samples), (7, 1));
            assert_eq!(loss.first_failure.as_ref().unwrap().ordinal, 32);
        }
        assert_eq!(
            serde_json::to_value(&plan.outcome).unwrap()["loss"],
            serde_json::to_value(loss).unwrap()
        );
    }
    assert_eq!(failures, 2);
}
#[test]
fn completed_scaling_failure_and_partial_statistics_failure_keep_different_original_scopes() {
    let error = DomainError::new("numerical_failure", "original", "full original diagnostic");
    let keys = [key(1), key(2)];
    let input = rows(&keys, 0);
    let scale = ComparisonTrainingScale::NumericalFailure {
        error: error.clone(),
    };
    let complete = collect(
        evidence(ValidationComparisonUsePhase::Scaling, 0..2),
        rules::scaler(&scale),
        input.iter().copied(),
        0,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        (complete.scope(), complete.used_rows()),
        (ValidationComparisonUseScope::Confirmed, Some(2))
    );
    for (stage, expected) in [
        (
            ComparisonStatisticsFailureStage::Scaling,
            ValidationComparisonUseScope::NotExecuted,
        ),
        (
            ComparisonStatisticsFailureStage::Statistics,
            ValidationComparisonUseScope::Possible,
        ),
    ] {
        let original = ValidationStatisticsEvidence::NumericalFailure {
            stage,
            error: error.clone(),
        };
        let use_ = collect(
            evidence(ValidationComparisonUsePhase::Statistics, 0..2),
            rules::statistics(&original, ResearchStage::Train).unwrap(),
            input.iter().copied(),
            0,
            &mut 0,
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(use_.scope(), expected);
        assert_eq!(use_.eligible_rows(), 2);
        if expected == ValidationComparisonUseScope::Possible {
            assert_eq!(use_.used_rows(), None);
            assert_eq!(use_.scope_rows(), 2);
            assert_eq!(use_.observations().len(), 2);
            assert!(matches!(use_.kind(), ValidationHoldoutUseKind::UnknownUse));
        } else {
            assert_eq!(use_.used_rows(), Some(0));
            assert!(use_.observations().is_empty());
        }
        assert_eq!(
            serde_json::to_value(use_.outcome()).unwrap()["error"],
            serde_json::to_value(&error).unwrap()
        );
    }
}
#[test]
fn original_purposes_model_bits_and_label_denominators_never_select_a_future_test_for_training() {
    let keys: Vec<_> = (0..35).map(key).collect();
    let mut input = rows(&keys, 0);
    for (i, row) in input.iter_mut().enumerate() {
        row.stage = PURPOSES[i / 7];
        row.mask = 1 << (i % 7);
    }
    for (bit, baseline) in ResearchBaseline::ALL.into_iter().enumerate() {
        for stage in PURPOSES {
            let mut ev = evidence(ValidationComparisonUsePhase::Statistics, 0..35);
            ev.baseline = Some(baseline);
            ev.stage = stage;
            let use_ = collect(
                ev,
                Plan::new(
                    Selection::Eligible,
                    ValidationComparisonUseOutcome::Observed,
                ),
                input.iter().copied(),
                0,
                &mut 0,
                &|| Ok(()),
            )
            .unwrap();
            assert_eq!(
                (use_.original_rows(), use_.eligible_rows(), use_.used_rows()),
                (7, 1, Some(1))
            );
            let group = PURPOSES.iter().position(|s| *s == stage).unwrap();
            assert_eq!(use_.observations()[0].key(), &keys[group * 7 + bit]);
        }
    }
    input[0].label = 1;
    assert!(
        collect(
            evidence(ValidationComparisonUsePhase::Scaling, 0..35),
            Plan::new(
                Selection::Eligible,
                ValidationComparisonUseOutcome::Observed
            ),
            input.iter().copied().map(|mut r| {
                r.mask = 2;
                r
            }),
            0,
            &mut 0,
            &|| Ok(())
        )
        .is_err()
    );
}
#[test]
fn visible_labels_and_published_ranges_keep_unknown_absent_and_physical_aliases() {
    let keys = [key(9), key(2), key(9), key(3)];
    let mut input = rows(&keys, 128);
    input[1].label = 1;
    input[2].label = 2;
    input[3].scope_source = None;
    for (selection, count) in [(Selection::KnownLabels, 2), (Selection::All, 4)] {
        let mut ev = evidence(ValidationComparisonUsePhase::PredictionBatch, 128..132);
        ev.baseline = None;
        let use_ = collect(
            ev,
            Plan::new(selection, ValidationComparisonUseOutcome::Observed),
            input.iter().copied(),
            0,
            &mut 0,
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(*use_.label_counts(), [2, 1, 1]);
        assert_eq!(use_.used_rows(), Some(count));
        assert_eq!(use_.original_rows(), 4);
        if selection == Selection::All {
            assert_eq!(use_.overlap_physical_rows(), 3);
            assert_eq!(
                use_.observations()
                    .iter()
                    .map(|o| o.key())
                    .collect::<Vec<_>>(),
                [&keys[1], &keys[0]]
            );
        }
    }
    for bad in 0..4 {
        let mut rows = input.clone();
        match bad {
            0 => {
                rows.pop();
            }
            1 => rows.swap(0, 1),
            2 => rows[2].ordinal += 1,
            _ => rows[2].scope_source = Some(8),
        };
        let mut ev = evidence(ValidationComparisonUsePhase::PredictionBatch, 128..132);
        ev.baseline = None;
        assert!(
            collect(
                ev,
                Plan::new(Selection::All, ValidationComparisonUseOutcome::Observed),
                rows,
                0,
                &mut 0,
                &|| Ok(())
            )
            .is_err()
        );
    }
}
#[test]
fn complete_counts_cancellation_and_cumulative_workspace_do_not_return_partial_uses() {
    let keys: Vec<_> = (0..2048).map(key).collect();
    let input = rows(&keys, 0);
    let max = ValidationRules::baseline();
    let mut visits = max.maximum_visits - 2049;
    let full = collect(
        evidence(ValidationComparisonUsePhase::CandidateFit, 0..2048),
        Plan::new(
            Selection::Eligible,
            ValidationComparisonUseOutcome::Observed,
        )
        .counts(2048, 2048),
        input.iter().copied(),
        0,
        &mut visits,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(full.observations().len(), 2048);
    assert_eq!(visits, max.maximum_visits);
    for plan in [
        Plan::new(
            Selection::Eligible,
            ValidationComparisonUseOutcome::Observed,
        )
        .counts(2047, 2048),
        Plan::new(
            Selection::Eligible,
            ValidationComparisonUseOutcome::Observed,
        )
        .counts(2048, 2047),
    ] {
        assert!(
            collect(
                evidence(ValidationComparisonUsePhase::CandidateFit, 0..2048),
                plan,
                input.iter().copied(),
                0,
                &mut 0,
                &|| Ok(())
            )
            .is_err()
        );
    }
    assert_eq!(
        collect(
            evidence(ValidationComparisonUsePhase::CandidateFit, 0..2048),
            Plan::new(
                Selection::Eligible,
                ValidationComparisonUseOutcome::Observed
            ),
            input.iter().copied(),
            max.maximum_frozen_bytes - 65536 - 512 * 2047,
            &mut 0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        collect(
            evidence(ValidationComparisonUsePhase::CandidateFit, 0..2048),
            Plan::new(
                Selection::Eligible,
                ValidationComparisonUseOutcome::Observed
            ),
            input.iter().copied(),
            0,
            &mut (max.maximum_visits - 2048),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    for stop in 0..4 {
        let count = AtomicUsize::new(0);
        let check = || {
            if count.fetch_add(1, Ordering::SeqCst) == stop {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        };
        assert_eq!(
            collect(
                evidence(ValidationComparisonUsePhase::CandidateFit, 0..2),
                Plan::new(
                    Selection::Eligible,
                    ValidationComparisonUseOutcome::Observed
                ),
                input[..2].iter().copied(),
                0,
                &mut 0,
                &check
            )
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
}
#[test]
fn use_identity_binds_original_model_penalty_and_range_not_current_overlap_or_budget() {
    let keys = [key(1), key(2)];
    let input = rows(&keys, 0);
    let original = collect(
        evidence(ValidationComparisonUsePhase::CandidateFit, 0..2),
        Plan::new(
            Selection::Eligible,
            ValidationComparisonUseOutcome::Observed,
        ),
        input.iter().copied(),
        0,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    let other = collect(
        evidence(ValidationComparisonUsePhase::CandidateFit, 0..2),
        Plan::new(
            Selection::Eligible,
            ValidationComparisonUseOutcome::Observed,
        ),
        input.iter().copied().map(|mut r| {
            r.scope_source = None;
            r
        }),
        5000,
        &mut 20,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(original.evidence_hash(), other.evidence_hash());
    assert!(other.observations().is_empty());
    for change in 0..5 {
        let mut ev = evidence(ValidationComparisonUsePhase::CandidateFit, 0..2);
        match change {
            0 => ev.job_id = Uuid::from_u128(3),
            1 => ev.baseline = Some(ResearchBaseline::B2),
            2 => ev.penalty = Some("0.01"),
            3 => ev.at += chrono::Duration::microseconds(1),
            _ => ev.phase = ValidationComparisonUsePhase::CandidatePreparation,
        };
        let changed = collect(
            ev,
            Plan::new(
                Selection::Eligible,
                ValidationComparisonUseOutcome::Observed,
            ),
            input.iter().copied(),
            0,
            &mut 0,
            &|| Ok(()),
        )
        .unwrap();
        assert_ne!(original.evidence_hash(), changed.evidence_hash());
    }
}
#[test]
fn empty_actual_history_preserves_prefix_and_has_no_fabricated_model_uses() {
    let original = ValidationComparisonModelHistory {
        version: "m4-validation-comparison-model-history-v4",
        protocol_id: Uuid::from_u128(1),
        protocol_hash: "a".repeat(64),
        inventory_hash: "b".repeat(64),
        snapshot_revision: 1,
        snapshot_read_at: DateTime::from_timestamp(1000, 0).unwrap(),
        sources: vec![],
        content_hash: "c".repeat(64),
        retained: 0,
        source_bytes: 10,
        visits: 20,
    };
    let uses = prepare_validation_comparison_uses(&original, 0, 20, &|| Ok(())).unwrap();
    assert!(uses.uses().is_empty());
    assert!(std::ptr::eq(uses.original(), &original));
    assert_eq!(
        prepare_validation_comparison_uses(&original, 0, 19, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let max = ValidationRules::baseline();
    assert!(
        prepare_validation_comparison_uses(&original, 0, max.maximum_visits, &|| Ok(())).is_ok()
    );
    assert_eq!(
        prepare_validation_comparison_uses(&original, 0, max.maximum_visits + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        prepare_validation_comparison_uses(&original, max.maximum_frozen_bytes, 20, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}
