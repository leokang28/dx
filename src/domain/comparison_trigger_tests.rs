//! Explicit synthetic numeric controls, not evidence of real detection quality.
use super::*;
use crate::domain::{
    comparison_b0::{
        ComparisonB0TrainingState,
        tests::{build, continuous},
    },
    comparison_cohorts::tests::{Case, case},
    comparison_linear::tests::binary,
    comparison_scaling::tests::{identify, row, value},
    comparison_statistics::tests::{dependencies, label, stage},
    comparison_tuning::tests::{Fixture, dataset},
    research_capabilities::ResearchFeatureFamily,
    research_labels::ResearchLabelValue,
    research_partitions::ResearchStage,
    research_request::ResearchComparison,
    time::TimeEvidence,
};
use chrono::Duration;
use rust_decimal::Decimal;

fn threshold(comparison: ResearchComparison, value: &str) -> ComparisonThreshold {
    ComparisonThreshold {
        comparison,
        threshold: value.into(),
    }
}
fn policy(
    c: &Case,
    score: ComparisonThreshold,
    event: Option<ComparisonThreshold>,
) -> ComparisonTriggerPolicy {
    ComparisonTriggerPolicy::new(
        &c.label.as_ref().unwrap().target,
        &score,
        event.as_ref(),
        &ComparisonRules::baseline(),
    )
    .unwrap()
}
fn linear(f: &Fixture, c: &Case, p: &ComparisonTriggerPolicy) -> Result<ComparisonTriggerRow> {
    evaluate_trigger(
        p,
        ComparisonTriggerModel::Linear {
            model: &f.model,
            selection: &f.select(),
        },
        &c.schema,
        row(c),
        &c.sources,
        &ComparisonRules::baseline(),
    )
}
fn b0(
    model: &ComparisonB0Model,
    c: &Case,
    p: &ComparisonTriggerPolicy,
) -> Result<ComparisonTriggerRow> {
    evaluate_trigger(
        p,
        ComparisonTriggerModel::B0(model),
        &c.schema,
        row(c),
        &c.sources,
        &ComparisonRules::baseline(),
    )
}
fn standard(c: &Case) -> ComparisonTriggerPolicy {
    policy(
        c,
        threshold(ResearchComparison::Ge, "2.5"),
        Some(threshold(ResearchComparison::Ge, "2")),
    )
}

#[test]
fn comparison_trigger_all_directions_compare_the_selected_score_at_exact_boundaries() {
    let f = Fixture::new(dataset(8));
    let q = &f.cases[33];
    for (direction, cut, expected) in [
        (
            ResearchComparison::Gt,
            "2.996015936255",
            ComparisonTriggerState::NotTriggered,
        ),
        (
            ResearchComparison::Ge,
            "2.996015936255",
            ComparisonTriggerState::Triggered,
        ),
        (
            ResearchComparison::Lt,
            "2.996015936255",
            ComparisonTriggerState::NotTriggered,
        ),
        (
            ResearchComparison::Le,
            "2.996015936255",
            ComparisonTriggerState::Triggered,
        ),
        (
            ResearchComparison::Lt,
            "2.9960159362550000000000000001",
            ComparisonTriggerState::Triggered,
        ),
        (
            ResearchComparison::Ge,
            "2.9960159362550000000000000001",
            ComparisonTriggerState::NotTriggered,
        ),
        (
            ResearchComparison::Gt,
            "2.9960159362549999999999999999",
            ComparisonTriggerState::Triggered,
        ),
    ] {
        let p = policy(q, threshold(direction, cut), None);
        let result = linear(&f, q, &p).unwrap();
        assert_eq!(
            result.components()[0].score.as_deref(),
            Some("2.996015936255")
        );
        assert_eq!(result.components()[0].state, expected);
        assert_eq!(result.components()[0].unknown_reason, None);
        assert_eq!(p.score_threshold().threshold, cut);
        let ComparisonTriggerPrediction::Linear {
            prediction,
            selected_penalty,
            tuning_hash,
            ..
        } = result.prediction()
        else {
            panic!("linear result required")
        };
        assert_eq!(selected_penalty.as_deref(), Some("0.001"));
        assert_eq!(tuning_hash, f.select().content_hash());
        assert_eq!(prediction.scores.len(), 3);
    }
}

#[test]
fn comparison_trigger_unselected_keeps_candidate_scores_but_never_uses_a_default() {
    let f = Fixture::new(dataset(0));
    let q = &f.cases[1];
    let result = linear(&f, q, &standard(q)).unwrap();
    assert_eq!(
        result.components()[0].state,
        ComparisonTriggerState::Unknown
    );
    assert_eq!(
        result.components()[0].unknown_reason,
        Some(ComparisonTriggerUnknown::ModelNotSelected)
    );
    assert_eq!(result.components()[0].score, None);
    let ComparisonTriggerPrediction::Linear {
        prediction,
        selected_penalty,
        tuning_exclusions,
        ..
    } = result.prediction()
    else {
        panic!()
    };
    assert!(prediction.scores.iter().all(|s| s.value.is_some()));
    assert_eq!(selected_penalty, &None);
    assert!(tuning_exclusions.contains(&ComparisonTuningExclusion::NoTuningData));
    assert_eq!(
        result.outcome().state,
        ComparisonOutcomeEventState::Positive
    );
    assert!(result.outcome().evaluation_eligible);
    assert!(result.cohort().in_sample);
}

#[test]
fn comparison_trigger_unknown_label_preserves_prediction_and_is_never_a_negative() {
    let f = Fixture::new(dataset(8));
    let mut q = f.cases[33].clone();
    let p = standard(&q);
    let before = linear(&f, &q, &p).unwrap();
    q.unknown();
    identify(&mut q, 33);
    let unknown = linear(&f, &q, &p).unwrap();
    assert_eq!(unknown.components(), before.components());
    assert_eq!(
        unknown.components()[0].state,
        ComparisonTriggerState::Triggered
    );
    assert_eq!(
        unknown.outcome().state,
        ComparisonOutcomeEventState::Unknown
    );
    assert!(!unknown.outcome().evaluation_eligible);
    assert!(!unknown.cohort().label_use_eligible);
    assert!(
        unknown
            .outcome()
            .exclusions
            .contains(&ComparisonOutcomeEventExclusion::UnknownLabel)
    );
    assert_eq!(unknown.original_label(), q.label.as_ref());
}

#[test]
fn comparison_trigger_missing_features_keep_known_positive_in_full_event_denominator() {
    let f = Fixture::new(dataset(8));
    let mut q = f.cases[33].clone();
    q.missing("price_momentum_5");
    let result = linear(&f, &q, &standard(&q)).unwrap();
    assert_eq!(
        result.components()[0].state,
        ComparisonTriggerState::Unknown
    );
    assert_eq!(
        result.components()[0].unknown_reason,
        Some(ComparisonTriggerUnknown::InputExcluded)
    );
    assert!(!result.cohort().features_available);
    assert!(!result.cohort().label_use_eligible);
    assert_eq!(
        result.outcome().state,
        ComparisonOutcomeEventState::Positive
    );
    assert!(result.outcome().evaluation_eligible);
    assert!(result.outcome().exclusions.is_empty());
}

#[test]
fn comparison_trigger_continuous_without_event_keeps_response_and_trigger_but_no_positives() {
    let f = Fixture::new(dataset(8));
    let mut q = f.cases[33].clone();
    let p = policy(&q, threshold(ResearchComparison::Ge, "2.5"), None);
    for unknown in [false, true] {
        if unknown {
            q.unknown();
            identify(&mut q, 33);
        }
        let result = linear(&f, &q, &p).unwrap();
        assert_eq!(
            result.components()[0].state,
            ComparisonTriggerState::Triggered
        );
        assert_eq!(
            result.outcome().state,
            ComparisonOutcomeEventState::NotApplicable
        );
        assert!(!result.outcome().evaluation_eligible);
        assert!(
            result
                .outcome()
                .exclusions
                .contains(&ComparisonOutcomeEventExclusion::EventNotDefined)
        );
        assert_eq!(result.original_label().unwrap().value.is_some(), !unknown);
    }
}

#[test]
fn comparison_trigger_event_threshold_is_independent_of_score_and_preserves_28_digits() {
    let f = Fixture::new(dataset(8));
    let mut q = f.cases[33].clone();
    let raw = "0.1234567890123456789012345678";
    label(&mut q, raw);
    for (direction, expected) in [
        (
            ResearchComparison::Gt,
            ComparisonOutcomeEventState::Negative,
        ),
        (
            ResearchComparison::Ge,
            ComparisonOutcomeEventState::Positive,
        ),
        (
            ResearchComparison::Lt,
            ComparisonOutcomeEventState::Negative,
        ),
        (
            ResearchComparison::Le,
            ComparisonOutcomeEventState::Positive,
        ),
    ] {
        let p = policy(
            &q,
            threshold(ResearchComparison::Ge, "2.5"),
            Some(threshold(direction, raw)),
        );
        let result = linear(&f, &q, &p).unwrap();
        assert_eq!(result.outcome().state, expected);
        assert!(result.outcome().evaluation_eligible);
        assert_eq!(
            result.components()[0].state,
            ComparisonTriggerState::Triggered
        );
        assert_eq!(
            result.original_label().unwrap().value,
            Some(ResearchLabelValue::Continuous { value: raw.into() })
        );
    }
}

#[test]
fn comparison_trigger_original_isolation_and_population_restrict_evaluation_not_known_fact() {
    let f = Fixture::new(dataset(8));
    let mut q = f.cases[33].clone();
    q.policy.embargo_sessions = 1;
    q.parts.train.start = q.context.trigger_at - Duration::days(1);
    q.parts.train.end = q.context.trigger_at;
    q.parts.train.label_read_as_of = q.context.trigger_at;
    q.parts.tune.start = q.context.trigger_at;
    q.isolate(true);
    identify(&mut q, 33);
    let embargo = linear(&f, &q, &standard(&q)).unwrap();
    assert_eq!(
        embargo.components()[0].state,
        ComparisonTriggerState::Triggered
    );
    assert_eq!(
        embargo.outcome().state,
        ComparisonOutcomeEventState::Positive
    );
    assert!(!embargo.outcome().evaluation_eligible);
    assert!(!embargo.cohort().label_use_eligible);
    assert_eq!(embargo.original_isolation(), &q.isolation);
    q.isolate(false);
    identify(&mut q, 33);
    let outside = linear(&f, &q, &standard(&q)).unwrap();
    assert_eq!(
        outside.components()[0].state,
        ComparisonTriggerState::Unknown
    );
    assert_eq!(
        outside.outcome().state,
        ComparisonOutcomeEventState::Positive
    );
    assert!(
        outside
            .outcome()
            .exclusions
            .contains(&ComparisonOutcomeEventExclusion::OutsidePopulation)
    );
}

#[test]
fn comparison_trigger_train_and_original_clock_provenance_remain_visible() {
    let f = Fixture::new(dataset(8));
    let q = &f.cases[1];
    let result = linear(&f, q, &standard(q)).unwrap();
    assert_eq!(result.sample_id(), q.isolation.interval.sample_id);
    assert_eq!(result.context(), &q.context);
    assert_eq!(
        result.original_isolation().stage,
        Some(ResearchStage::Train)
    );
    assert!(result.cohort().in_sample);
    assert!(result.cohort().label_use_eligible);
    assert_eq!(result.baseline(), ResearchBaseline::B1);
    assert_eq!(result.track(), ResearchTrack::Detector);
    assert_eq!(result, linear(&f, q, &standard(q)).unwrap());
}

#[test]
fn comparison_trigger_binary_raw_scores_are_unbounded_and_original_event_cannot_be_overridden() {
    let mut cases = dataset(8);
    binary(&mut cases, None, "0.5");
    let f = Fixture::new(cases);
    let mut q = f.cases[33].clone();
    value(&mut q, 0, "2");
    let p = policy(&q, threshold(ResearchComparison::Gt, "1.5"), None);
    let result = linear(&f, &q, &p).unwrap();
    assert!(number(result.components()[0].score.as_ref().unwrap()) > Decimal::ONE);
    assert_eq!(
        result.components()[0].state,
        ComparisonTriggerState::Triggered
    );
    assert_eq!(
        result.outcome().state,
        ComparisonOutcomeEventState::Positive
    );
    assert!(
        ComparisonTriggerPolicy::new(
            &q.label.as_ref().unwrap().target,
            p.score_threshold(),
            Some(&threshold(ResearchComparison::Ge, "0.5")),
            &ComparisonRules::baseline()
        )
        .is_err()
    );
    let label = q.label.as_mut().unwrap();
    label.value = Some(ResearchLabelValue::Binary {
        measurement: "0".into(),
        positive: true,
    });
    label.content_hash = label.fingerprint().unwrap();
    q.isolate(true);
    identify(&mut q, 33);
    assert!(linear(&f, &q, &p).is_err());
}

fn number(raw: &str) -> Decimal {
    Decimal::from_str_exact(raw).unwrap()
}

#[test]
fn comparison_trigger_numerical_prediction_failure_keeps_error_and_original_event() {
    let f = Fixture::new(dataset(8));
    let mut q = f.cases[33].clone();
    value(&mut q, 0, &Decimal::MAX.to_string());
    let result = linear(&f, &q, &standard(&q)).unwrap();
    assert_eq!(
        result.components()[0].state,
        ComparisonTriggerState::Unknown
    );
    assert_eq!(
        result.components()[0].unknown_reason,
        Some(ComparisonTriggerUnknown::NumericalFailure)
    );
    assert_eq!(
        result.components()[0].error.as_ref().unwrap().code,
        "numerical_failure"
    );
    assert_eq!(
        result.outcome().state,
        ComparisonOutcomeEventState::Positive
    );
    assert!(result.outcome().evaluation_eligible);
}

#[test]
fn comparison_trigger_b0_controls_remain_two_named_decisions_without_choosing_the_better() {
    let mut cases = continuous(&["1", "3", "8"]);
    let mut q = cases[0].clone();
    stage(&mut q, ResearchStage::Test);
    q.isolation.interval.sample_id = "0".repeat(64);
    cases.push(q.clone());
    let model = build(&cases, ResearchTrack::Detector, 2).unwrap();
    let p = policy(
        &q,
        threshold(ResearchComparison::Gt, "3.5"),
        Some(threshold(ResearchComparison::Ge, "2")),
    );
    let result = b0(&model, &q, &p).unwrap();
    assert_eq!(result.baseline(), ResearchBaseline::B0);
    assert_eq!(result.components().len(), 2);
    assert_eq!(
        result.components()[0].kind,
        ComparisonTriggerComponentKind::B0(ComparisonB0ControlKind::TrainingMean)
    );
    assert_eq!(result.components()[0].score.as_deref(), Some("4"));
    assert_eq!(
        result.components()[0].state,
        ComparisonTriggerState::Triggered
    );
    assert_eq!(
        result.components()[1].kind,
        ComparisonTriggerComponentKind::B0(ComparisonB0ControlKind::SeededTrainingResponse)
    );
    assert_eq!(result.components()[1].score.as_deref(), Some("3"));
    assert_eq!(
        result.components()[1].state,
        ComparisonTriggerState::NotTriggered
    );
    assert_eq!(
        result.outcome().state,
        ComparisonOutcomeEventState::Negative
    );
    assert_eq!(result, b0(&model, &q, &p).unwrap());
}

#[test]
fn comparison_trigger_b0_single_class_missing_training_and_failed_mean_remain_distinct() {
    let mut cases = dataset(0);
    binary(&mut cases, Some(true), "0.5");
    let model = build(&cases, ResearchTrack::Detector, 16).unwrap();
    let p = policy(&cases[0], threshold(ResearchComparison::Ge, "0.5"), None);
    let single = b0(&model, &cases[0], &p).unwrap();
    let ComparisonTriggerPrediction::B0 { prediction } = single.prediction() else {
        panic!()
    };
    assert_eq!(
        prediction.training_state,
        ComparisonB0TrainingState::SingleClass
    );
    assert_eq!(
        single.components()[0].kind,
        ComparisonTriggerComponentKind::B0(ComparisonB0ControlKind::TrainingRate)
    );
    assert_eq!(
        single.components()[1].kind,
        ComparisonTriggerComponentKind::B0(ComparisonB0ControlKind::SeededUniformScore)
    );
    assert_eq!(
        single.components()[0].state,
        ComparisonTriggerState::Triggered
    );
    let q = case(&[]);
    let empty = build(&[], ResearchTrack::Detector, 1).unwrap();
    let empty = b0(&empty, &q, &standard(&q)).unwrap();
    assert!(
        empty
            .components()
            .iter()
            .all(|c| c.state == ComparisonTriggerState::Unknown
                && c.unknown_reason == Some(ComparisonTriggerUnknown::NoTrainingData))
    );
    let max = Decimal::MAX.to_string();
    let cases = continuous(&[&max, &max]);
    let model = build(&cases, ResearchTrack::Detector, 2).unwrap();
    let result = b0(&model, &cases[0], &standard(&cases[0])).unwrap();
    assert_eq!(
        result.components()[0].unknown_reason,
        Some(ComparisonTriggerUnknown::NumericalFailure)
    );
    assert_eq!(
        result.components()[1].state,
        ComparisonTriggerState::Triggered
    );
    assert_eq!(result.components()[1].score.as_deref(), Some(max.as_str()));
}

#[test]
fn comparison_trigger_b0_raw_random_response_keeps_more_than_model_display_precision() {
    let raw = "0.1234567890123456789012345678";
    let cases = continuous(&[raw]);
    let model = build(&cases, ResearchTrack::Detector, 1).unwrap();
    let p = policy(
        &cases[0],
        threshold(ResearchComparison::Gt, "0.1234567890123456789012345677"),
        None,
    );
    let result = b0(&model, &cases[0], &p).unwrap();
    assert_eq!(
        result.components()[0].state,
        ComparisonTriggerState::NotTriggered
    );
    assert_eq!(
        result.components()[1].state,
        ComparisonTriggerState::Triggered
    );
    assert_eq!(result.components()[1].score.as_deref(), Some(raw));
}

#[test]
fn comparison_trigger_common_missing_fields_do_not_change_original_event_eligibility() {
    let cases = dataset(8);
    let deps = dependencies(&cases);
    let f = Fixture::with(cases, deps, ResearchBaseline::B6, ResearchTrack::Common);
    let mut q = f.cases[33].clone();
    let good = linear(&f, &q, &standard(&q)).unwrap();
    assert_eq!(good.baseline(), ResearchBaseline::B6);
    assert_eq!(
        good.components()[0].state,
        ComparisonTriggerState::Triggered
    );
    q.missing("concept_distinct_count"); // Common includes supported B3; B6 itself does not consume it.
    let missing = linear(&f, &q, &standard(&q)).unwrap();
    assert!(missing.cohort().features_available);
    assert!(!missing.cohort().prediction_input_eligible);
    assert_eq!(
        missing.components()[0].state,
        ComparisonTriggerState::Unknown
    );
    assert_eq!(missing.outcome(), good.outcome());
}

#[test]
fn comparison_trigger_policy_normalizes_only_exact_tail_zeros_and_rejects_invalid_thresholds() {
    let q = case(&[]);
    let p = standard(&q);
    let equivalent = policy(
        &q,
        threshold(ResearchComparison::Ge, "2.5000"),
        Some(threshold(ResearchComparison::Ge, "2.000")),
    );
    assert_eq!(p, equivalent);
    for invalid in ["1e-3", "NaN", "01", "0.00000000000000000000000000001"] {
        assert!(
            ComparisonTriggerPolicy::new(
                &q.label.as_ref().unwrap().target,
                &threshold(ResearchComparison::Ge, invalid),
                None,
                &ComparisonRules::baseline()
            )
            .is_err()
        );
    }
    for (left, right, matches) in [
        ("-2", "-1", false),
        ("9007199254740993", "9007199254740992", true),
        ("-0", "0", false),
    ] {
        assert_eq!(
            threshold(ResearchComparison::Gt, right)
                .matches(left)
                .unwrap(),
            matches
        );
    }
}

#[test]
fn comparison_trigger_foreign_selection_policy_and_future_source_rejected_without_rebinding() {
    let f = Fixture::new(dataset(8));
    let other = Fixture::new(dataset(0));
    let q = &f.cases[33];
    let p = standard(q);
    assert!(
        evaluate_trigger(
            &p,
            ComparisonTriggerModel::Linear {
                model: &f.model,
                selection: &other.select()
            },
            &q.schema,
            row(q),
            &q.sources,
            &ComparisonRules::baseline()
        )
        .is_err()
    );
    let mut target = p.target().clone();
    target.horizon = 3;
    let wrong = ComparisonTriggerPolicy::new(
        &target,
        p.score_threshold(),
        p.outcome_event(),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    assert!(linear(&f, q, &wrong).is_err());
    let mut future = q.clone();
    let old = future.cells[0].sources[0].clone();
    let mut source = future.sources[&old].clone();
    source.source_as_of += Duration::days(1);
    source.received_at = source.source_as_of;
    source.known_at = TimeEvidence::Trusted {
        at: source.source_as_of,
        evidence: "synthetic future".into(),
    };
    let new = source.fingerprint().unwrap();
    future.sources.insert(new.clone(), source);
    for cell in &mut future.cells {
        for id in &mut cell.sources {
            if *id == old {
                *id = new.clone();
            }
        }
    }
    assert!(linear(&f, &future, &p).is_err());
    let original = linear(&f, q, &p).unwrap();
    assert_eq!(original.original_label(), q.label.as_ref());
    assert_eq!(original.original_isolation(), &q.isolation);
}

#[test]
fn comparison_trigger_outside_partitions_has_no_label_but_still_binds_model_target() {
    let f = Fixture::new(dataset(8));
    let mut q = f.cases[0].clone();
    let p = standard(&q);
    q.parts.train.start = q.context.trigger_at + Duration::days(1);
    q.label = None;
    q.isolate(true);
    identify(&mut q, 0);
    let result = linear(&f, &q, &p).unwrap();
    assert_eq!(
        result.components()[0].state,
        ComparisonTriggerState::Unknown
    );
    assert_eq!(result.outcome().state, ComparisonOutcomeEventState::Unknown);
    assert!(!result.outcome().evaluation_eligible);
    assert!(
        result
            .outcome()
            .exclusions
            .contains(&ComparisonOutcomeEventExclusion::OutsidePartitions)
    );
    let mut target = p.target().clone();
    target.horizon = 3;
    let wrong = ComparisonTriggerPolicy::new(
        &target,
        p.score_threshold(),
        None,
        &ComparisonRules::baseline(),
    )
    .unwrap();
    assert!(linear(&f, &q, &wrong).is_err());
}

#[test]
fn comparison_trigger_unsupported_baseline_retains_known_population_result() {
    let mut cases = dataset(8);
    let unsupported = case(&[ResearchFeatureFamily::PriceHistory]);
    for c in &mut cases {
        c.capabilities = unsupported.capabilities.clone();
        c.schema = unsupported.schema.clone();
    }
    let f = Fixture::new(cases);
    let q = &f.cases[33];
    let result = linear(&f, q, &standard(q)).unwrap();
    assert_eq!(
        result.components()[0].state,
        ComparisonTriggerState::Unknown
    );
    assert_eq!(
        result.outcome().state,
        ComparisonOutcomeEventState::Positive
    );
    assert!(result.outcome().evaluation_eligible);
}

fn failed_model<'a>(
    c: &'a Case,
    p: &'a ComparisonTriggerPolicy,
    error: &'a ComparisonCandidateFailure,
) -> ComparisonTriggerFailure<'a> {
    ComparisonTriggerFailure {
        target: p.target(),
        baseline: ResearchBaseline::B1,
        track: ResearchTrack::Detector,
        registered_samples: 257,
        schema_hash: c.schema.content_hash(),
        model_hash: c.schema.content_hash(),
        tuning_hash: p.content_hash(),
        failure: error,
    }
}
#[test]
fn comparison_trigger_preparation_failure_keeps_each_stage_and_all_six_models() {
    let c = case(&[]);
    let p = standard(&c);
    for (stage, batch) in [
        (ComparisonCandidateFailureStage::Scaling, None),
        (ComparisonCandidateFailureStage::Statistics, Some(1)),
        (ComparisonCandidateFailureStage::Aggregation, Some(1)),
    ] {
        let failure = ComparisonCandidateFailure {
            stage,
            batch,
            error: DomainError::new(
                "numerical_failure",
                "synthetic_overflow",
                "original exact sum overflow",
            ),
        };
        for baseline in ResearchBaseline::ALL[1..].iter().copied() {
            let mut failed = failed_model(&c, &p, &failure);
            failed.baseline = baseline;
            let actual = evaluate_trigger(
                &p,
                ComparisonTriggerModel::PreparationFailure(failed),
                &c.schema,
                row(&c),
                &c.sources,
                &ComparisonRules::baseline(),
            )
            .unwrap();
            assert_eq!(actual.baseline(), baseline);
            assert_eq!(actual.original_isolation(), &c.isolation);
            assert_eq!(actual.original_label(), c.label.as_ref());
            assert_eq!(actual.outcome(), &outcome(&p, &row(&c)).unwrap());
            let component = &actual.components()[0];
            assert_eq!(component.state, ComparisonTriggerState::Unknown);
            assert_eq!(
                component.unknown_reason,
                Some(ComparisonTriggerUnknown::PreparationNumericalFailure)
            );
            assert_eq!(component.error.as_ref(), Some(&failure.error));
            assert_eq!(component.score, None);
            assert_eq!(
                actual.prediction(),
                &ComparisonTriggerPrediction::PreparationFailure {
                    model_hash: failed.model_hash.into(),
                    tuning_hash: failed.tuning_hash.into(),
                    failure: failure.clone()
                }
            );
            assert_eq!(
                actual,
                evaluate_trigger(
                    &p,
                    ComparisonTriggerModel::PreparationFailure(failed),
                    &c.schema,
                    row(&c),
                    &c.sources,
                    &ComparisonRules::baseline()
                )
                .unwrap()
            );
        }
    }
}
#[test]
fn comparison_trigger_preparation_failure_preserves_unknown_missing_and_excluded_cohorts() {
    let failure = ComparisonCandidateFailure {
        stage: ComparisonCandidateFailureStage::Scaling,
        batch: None,
        error: DomainError::new("numerical_failure", "synthetic_scale", "overflow"),
    };
    for track in [ResearchTrack::Common, ResearchTrack::Detector] {
        for variant in 0..4 {
            let mut c = case(&[]);
            let p = standard(&c);
            match variant {
                0 => c.unknown(),
                1 => c.missing("price_momentum_5"),
                2 => c.isolate(false),
                _ => {}
            }
            let mut failed = failed_model(&c, &p, &failure);
            failed.track = track;
            let actual = evaluate_trigger(
                &p,
                ComparisonTriggerModel::PreparationFailure(failed),
                &c.schema,
                row(&c),
                &c.sources,
                &ComparisonRules::baseline(),
            )
            .unwrap();
            let expected = select_comparison_sample(
                &c.schema,
                track,
                row(&c),
                &c.sources,
                &ComparisonRules::baseline(),
            )
            .unwrap();
            assert_eq!(actual.cohort(), &expected.models[&ResearchBaseline::B1]);
            assert_eq!(actual.outcome(), &outcome(&p, &row(&c)).unwrap());
            assert_eq!(actual.original_isolation(), &c.isolation);
            assert_eq!(actual.original_label(), c.label.as_ref());
            assert_eq!(
                actual.components()[0].unknown_reason,
                Some(ComparisonTriggerUnknown::PreparationNumericalFailure)
            );
        }
    }
}
#[test]
fn comparison_trigger_preparation_failure_rejects_non_numeric_wrong_stage_or_batch() {
    let c = case(&[]);
    let p = standard(&c);
    for (stage, batch, code) in [
        (
            ComparisonCandidateFailureStage::Scaling,
            Some(0),
            "numerical_failure",
        ),
        (
            ComparisonCandidateFailureStage::Statistics,
            None,
            "numerical_failure",
        ),
        (
            ComparisonCandidateFailureStage::Aggregation,
            None,
            "numerical_failure",
        ),
        (
            ComparisonCandidateFailureStage::Statistics,
            Some(2),
            "numerical_failure",
        ),
        (
            ComparisonCandidateFailureStage::Aggregation,
            Some(usize::MAX),
            "numerical_failure",
        ),
        (
            ComparisonCandidateFailureStage::Scaling,
            None,
            "capacity_exceeded",
        ),
        (
            ComparisonCandidateFailureStage::Scaling,
            None,
            "context_conflict",
        ),
    ] {
        let failure = ComparisonCandidateFailure {
            stage,
            batch,
            error: DomainError::new(code, "synthetic", "failure"),
        };
        assert_eq!(
            evaluate_trigger(
                &p,
                ComparisonTriggerModel::PreparationFailure(failed_model(&c, &p, &failure)),
                &c.schema,
                row(&c),
                &c.sources,
                &ComparisonRules::baseline()
            )
            .unwrap_err()
            .code,
            "context_conflict"
        );
    }
}
#[test]
fn comparison_trigger_preparation_failure_rejects_b0_schema_roots_count_and_target() {
    let c = case(&[]);
    let p = standard(&c);
    let failure = ComparisonCandidateFailure {
        stage: ComparisonCandidateFailureStage::Scaling,
        batch: None,
        error: DomainError::new("numerical_failure", "synthetic", "overflow"),
    };
    let mut target = p.target().clone();
    target.horizon = 3;
    for variant in 0..7 {
        let mut f = failed_model(&c, &p, &failure);
        match variant {
            0 => f.baseline = ResearchBaseline::B0,
            1 => f.schema_hash = p.content_hash(),
            2 => f.model_hash = "bad",
            3 => f.tuning_hash = "bad",
            4 => f.registered_samples = 0,
            5 => f.registered_samples = 65537,
            _ => f.target = &target,
        }
        assert!(
            evaluate_trigger(
                &p,
                ComparisonTriggerModel::PreparationFailure(f),
                &c.schema,
                row(&c),
                &c.sources,
                &ComparisonRules::baseline()
            )
            .is_err()
        );
    }
}
