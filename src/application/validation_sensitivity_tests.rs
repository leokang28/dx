//! Decision tables and exact parameter diagnostics; no fabricated source or second algorithm.
use super::super::error::AppError;
use super::*;
use crate::domain::{
    comparison_rules::ComparisonThreshold,
    research_request::{ResearchComparison, tests::fixture as research},
};
use chrono::Duration;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

fn kind(id: &str) -> ValidationScenarioKind {
    super::super::validation_manifest::tests::fixture()
        .scenarios
        .into_iter()
        .find(|s| s.scenario_id == id)
        .unwrap()
        .evaluation
}

#[test]
fn parameter_classification_keeps_main_threshold_and_real_window_separate_from_fitting() {
    for (id, expected) in [
        ("main-1", ValidationSensitivityAssessment::OriginalSource),
        (
            "cutoff",
            ValidationSensitivityAssessment::ThresholdReusesOriginal,
        ),
        (
            "window",
            ValidationSensitivityAssessment::TrainingWindowChanged,
        ),
    ] {
        let (actual, reasons) = assessment(&kind(id), false, false, false, 1);
        assert_eq!(actual, expected);
        assert!(reasons.is_empty());
    }
}

#[test]
fn every_actual_failure_and_unselected_gap_remains_visible() {
    use ValidationSensitivityReason as R;
    for id in ["main-1", "cutoff", "window"] {
        for (own, main, expected) in [
            (true, false, vec![R::OriginalSourceFailed]),
            (false, true, vec![R::MainSourceFailed]),
            (
                true,
                true,
                vec![R::OriginalSourceFailed, R::MainSourceFailed],
            ),
        ] {
            let (state, reasons) = assessment(&kind(id), own, main, false, 1);
            assert_eq!(
                state,
                ValidationSensitivityAssessment::FailedOriginalSources
            );
            assert_eq!(reasons, expected);
        }
    }
    let (state, reasons) = assessment(&kind("alternative"), false, true, false, 1);
    assert_eq!(
        state,
        ValidationSensitivityAssessment::NoAlternativeSelected
    );
    assert_eq!(
        reasons,
        [
            R::MainSourceFailed,
            R::ModelVersionSensitivityUnavailable,
            R::NoAlternativeSelected
        ]
    );
}

#[test]
fn model_difference_requires_both_an_actual_distinction_and_registered_support() {
    // This truth table is not a registry entry or a physical alternative-model fixture.
    let selected = ValidationScenarioKind::ModelVersion {
        main_scenario_id: "main-1".into(),
        alternative: ValidationModelAlternative::Selected {
            source: Box::new(super::super::validation_manifest::tests::original(3)),
        },
    };
    for versions in [1, 2] {
        for different in [false, true] {
            let (state, reasons) = assessment(&selected, false, false, different, versions);
            assert_eq!(
                state == ValidationSensitivityAssessment::RegisteredModelRulesChanged,
                different && versions >= 2
            );
            assert_eq!(
                reasons.contains(&ValidationSensitivityReason::SameRegisteredModelRules),
                !different
            );
            assert_eq!(
                reasons.contains(&ValidationSensitivityReason::ModelVersionSensitivityUnavailable),
                versions < 2
            );
        }
    }
    assert_eq!(registered_validation_model_rules().unwrap().len(), 1);
    assert_eq!(
        assessment(&selected, true, false, true, 2).0,
        ValidationSensitivityAssessment::FailedOriginalSources
    );
}

#[test]
fn full_partition_and_operational_changes_preserve_every_original_value() {
    let a = research();
    let mut b = a.clone();
    b.intent_key = "different-intent".into();
    b.random_seed = "0123456789abcdef".into();
    b.retry.total_timeout_seconds += 1;
    for p in [
        &mut b.partitions.train,
        &mut b.partitions.tune,
        &mut b.partitions.calibration,
        &mut b.partitions.test,
    ] {
        p.start += Duration::microseconds(1);
        p.end += Duration::microseconds(2);
        p.label_read_as_of += Duration::microseconds(3);
    }
    let before = serde_json::to_value(&a).unwrap();
    let after = serde_json::to_value(&b).unwrap();
    let mut visits = 7;
    let changes = parameters::changed_fields(
        "research",
        before.clone(),
        after.clone(),
        &mut visits,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        changes.iter().map(|c| c.field.as_str()).collect::<Vec<_>>(),
        [
            "research.intent_key",
            "research.partitions",
            "research.random_seed",
            "research.retry"
        ]
    );
    let partitions = &changes[1];
    assert_eq!(partitions.main.as_ref().unwrap(), &before["partitions"]);
    assert_eq!(
        partitions.alternative.as_ref().unwrap(),
        &after["partitions"]
    );
    for name in ["train", "tune", "calibration", "test"] {
        assert!(
            after["partitions"][name]["start"]
                .as_str()
                .unwrap()
                .contains(".000001")
        );
        assert!(
            after["partitions"][name]["end"]
                .as_str()
                .unwrap()
                .contains(".000002")
        );
        assert!(
            after["partitions"][name]["label_read_as_of"]
                .as_str()
                .unwrap()
                .contains(".000003")
        );
    }
    assert_eq!(before, serde_json::to_value(a).unwrap());
}

#[test]
fn changed_fields_distinguish_absent_null_zero_and_empty_and_keep_nested_failures() {
    let a = json!({"missing_later":null,"value":null,"rows":[],"error":{"code":"original","reason":"kept"}});
    let b = json!({"new":null,"value":0,"rows":[null],"error":{"code":"changed","reason":"kept"}});
    let changes =
        parameters::changed_fields("original", a.clone(), b.clone(), &mut 0, &|| Ok(())).unwrap();
    assert_eq!(changes.len(), 5);
    assert_eq!(changes[0].main, Some(a["error"].clone()));
    assert_eq!(changes[0].alternative, Some(b["error"].clone()));
    assert_eq!(changes[1].field, "original.missing_later");
    assert_eq!(changes[1].main, Some(json!(null)));
    assert_eq!(changes[1].alternative, None);
    assert_eq!(changes[2].field, "original.new");
    assert_eq!(changes[2].main, None);
    assert_eq!(changes[2].alternative, Some(json!(null)));
    assert_eq!(changes[4].main, Some(json!(null)));
    assert_eq!(changes[4].alternative, Some(json!(0)));
}

#[test]
fn exact_threshold_neighbor_keeps_28_places_and_all_four_directions() {
    for comparison in [
        ResearchComparison::Ge,
        ResearchComparison::Gt,
        ResearchComparison::Le,
        ResearchComparison::Lt,
    ] {
        let main = ComparisonThreshold {
            comparison,
            threshold: "0.5000000000000000000000000000".into(),
        };
        let mut alternative = main.clone();
        alternative.threshold = "0.5000000000000000000000000001".into();
        let change = parameters::threshold_change(&main, &alternative).unwrap();
        assert_eq!(change.main.unwrap()["threshold"], main.threshold);
        assert_eq!(
            change.alternative.unwrap()["threshold"],
            alternative.threshold
        );
        alternative.threshold = "0.5".into();
        assert!(parameters::threshold_change(&main, &alternative).is_err());
        alternative.threshold = "0.6".into();
        alternative.comparison = if comparison == ResearchComparison::Ge {
            ResearchComparison::Gt
        } else {
            ResearchComparison::Ge
        };
        assert!(parameters::threshold_change(&main, &alternative).is_err());
    }
}

#[test]
fn parameter_traversal_preserves_cumulative_limit_and_cancellation() {
    let a = json!({"first":0,"middle":0,"last":0});
    let b = json!({"first":1,"middle":1,"last":1});
    let maximum = ValidationRules::baseline().maximum_visits;
    let mut visits = maximum - 3;
    assert_eq!(
        parameters::changed_fields("x", a.clone(), b.clone(), &mut visits, &|| Ok(()))
            .unwrap()
            .len(),
        3
    );
    assert_eq!(visits, maximum);
    assert_eq!(
        parameters::changed_fields("x", a.clone(), b.clone(), &mut (maximum - 2), &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    for stop in 0..3 {
        let calls = AtomicUsize::new(0);
        assert_eq!(
            parameters::changed_fields("x", a.clone(), b.clone(), &mut 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
}
