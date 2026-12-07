use super::*;
use crate::domain::{
    comparison_cohorts::tests::case,
    comparison_detection::tests::Data,
    comparison_linear::tests::binary,
    comparison_trigger::{ComparisonTriggerComponentKind, ComparisonTriggerUnknown},
    comparison_tuning::tests::dataset,
    error::DomainError,
    research_request::{ResearchComparison as Direction, ResearchTrack},
};
use ComparisonTriggerState::{NotTriggered, Triggered, Unknown};

fn threshold(comparison: Direction, value: &str) -> ComparisonThreshold {
    ComparisonThreshold {
        comparison,
        threshold: value.into(),
    }
}
fn policy(direction: Direction, value: &str) -> ComparisonTriggerPolicy {
    ComparisonTriggerPolicy::new(
        &case(&[]).label.unwrap().target,
        &threshold(direction, value),
        Some(&threshold(Direction::Ge, "2")),
        &ComparisonRules::baseline(),
    )
    .unwrap()
}
fn component(score: &str, state: ComparisonTriggerState) -> ComparisonTriggerComponent {
    ComparisonTriggerComponent {
        kind: ComparisonTriggerComponentKind::SelectedLinear,
        score: Some(score.into()),
        state,
        unknown_reason: None,
        error: None,
    }
}

#[test]
fn four_directions_keep_exact_28_digit_boundaries_and_unbounded_original_scores() {
    for (direction, expected_equal, expected_above, expected_below) in [
        (Direction::Gt, NotTriggered, Triggered, NotTriggered),
        (Direction::Ge, Triggered, Triggered, NotTriggered),
        (Direction::Lt, NotTriggered, NotTriggered, Triggered),
        (Direction::Le, Triggered, NotTriggered, Triggered),
    ] {
        let original = policy(direction, "-2");
        let rule = ValidationThresholdRule::new(
            &original,
            &threshold(direction, "0.1234567890123456789012345678"),
            &ComparisonRules::baseline(),
        )
        .unwrap();
        let old_state = if matches!(direction, Direction::Gt | Direction::Ge) {
            Triggered
        } else {
            NotTriggered
        };
        for (value, expected) in [
            ("0.1234567890123456789012345678", expected_equal),
            ("0.1234567890123456789012345679", expected_above),
            ("0.1234567890123456789012345677", expected_below),
            ("79228162514264337593543950335", expected_above),
            ("-1", expected_below),
        ] {
            let c = component(value, old_state);
            let before = serde_json::to_vec(&c).unwrap();
            assert_eq!(rule.component(&c).unwrap(), expected);
            assert_eq!(serde_json::to_vec(&c).unwrap(), before);
        }
        assert_eq!(rule.policy().target(), original.target());
        assert_eq!(rule.policy().outcome_event(), original.outcome_event());
    }
}

#[test]
fn every_unknown_and_large_original_error_remain_unknown_and_malformed_components_reject() {
    let original = policy(Direction::Ge, "0");
    let rule = ValidationThresholdRule::new(
        &original,
        &threshold(Direction::Ge, "-100"),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    for reason in [
        ComparisonTriggerUnknown::ModelNotSelected,
        ComparisonTriggerUnknown::InputExcluded,
        ComparisonTriggerUnknown::NoTrainingData,
        ComparisonTriggerUnknown::TrainingUnavailable,
        ComparisonTriggerUnknown::FitNumericalFailure,
        ComparisonTriggerUnknown::PreparationNumericalFailure,
        ComparisonTriggerUnknown::NumericalFailure,
    ] {
        let c = ComparisonTriggerComponent {
            kind: ComparisonTriggerComponentKind::SelectedLinear,
            score: None,
            state: Unknown,
            unknown_reason: Some(reason),
            error: Some(DomainError::new(
                "numeric_overflow",
                "synthetic",
                &"x".repeat(256 * 1024),
            )),
        };
        let before = serde_json::to_vec(&c).unwrap();
        assert_eq!(rule.component(&c).unwrap(), Unknown);
        assert_eq!(serde_json::to_vec(&c).unwrap(), before);
    }
    let known = component("1", Triggered);
    for variant in 0..5 {
        let mut c = known.clone();
        match variant {
            0 => c.state = Unknown,
            1 => c.score = None,
            2 => c.unknown_reason = Some(ComparisonTriggerUnknown::ModelNotSelected),
            3 => c.error = Some(DomainError::new("numeric_overflow", "synthetic", "failed")),
            _ => c.state = NotTriggered,
        }
        assert!(rule.component(&c).is_err());
    }
}

#[test]
fn normalized_threshold_identity_preserves_event_and_rejects_same_or_changed_direction() {
    let original = policy(Direction::Ge, "0.5");
    let a = ValidationThresholdRule::new(
        &original,
        &threshold(Direction::Ge, "0.6000"),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    let b = ValidationThresholdRule::new(
        &original,
        &threshold(Direction::Ge, "0.6"),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&a).unwrap(),
        serde_json::to_vec(&b).unwrap()
    );
    for other in [
        threshold(Direction::Ge, "0.50000"),
        threshold(Direction::Gt, "0.6"),
        threshold(Direction::Ge, "NaN"),
    ] {
        assert!(
            ValidationThresholdRule::new(&original, &other, &ComparisonRules::baseline()).is_err()
        );
    }
    let different = ValidationThresholdRule::new(
        &original,
        &threshold(Direction::Ge, "0.6000000000000000000000000001"),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    assert_ne!(a.content_hash(), different.content_hash());
    assert_eq!(a.original_policy(), &original);
    assert_eq!(a.policy().outcome_event(), original.outcome_event());
}

#[test]
fn seven_models_and_both_controls_match_existing_frozen_model_evaluation() {
    for is_binary in [false, true] {
        let mut cases = dataset(3);
        if is_binary {
            binary(&mut cases, None, "0.5");
        }
        let target = &cases[0].label.as_ref().unwrap().target;
        let original = ComparisonTriggerPolicy::new(
            target,
            &threshold(Direction::Ge, "2.5"),
            None,
            &ComparisonRules::baseline(),
        )
        .unwrap();
        let data = Data::with_policy(cases.clone(), ResearchTrack::Detector, original.clone());
        let rows = data.render();
        let before = serde_json::to_vec(&rows).unwrap();
        let rule = ValidationThresholdRule::new(
            &original,
            &threshold(Direction::Ge, "0.5"),
            &ComparisonRules::baseline(),
        )
        .unwrap();
        let reference = data.render_cases(&cases, rule.policy());
        for (old, recomputed) in rows.iter().flatten().zip(reference.iter().flatten()) {
            assert_eq!(
                rule.evaluate(old).unwrap(),
                recomputed
                    .components()
                    .iter()
                    .map(|c| c.state)
                    .collect::<Vec<_>>()
            );
            assert_eq!(old.prediction(), recomputed.prediction());
            assert_eq!(old.cohort(), recomputed.cohort());
            assert_eq!(old.original_label(), recomputed.original_label());
            assert_eq!(old.outcome(), recomputed.outcome());
            assert!(rule.evaluate(recomputed).is_err());
        }
        assert_eq!(serde_json::to_vec(&rows).unwrap(), before);
    }
}
