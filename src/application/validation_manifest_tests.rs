//! Synthetic declaration contracts; no database, fitted model or holdout eligibility is implied.
use super::*;
use crate::{
    application::{
        comparison_queries::ComparisonReadContext, validation_sources::ValidationComparisonTemplate,
    },
    domain::{
        comparison_b0::ComparisonB0ControlKind as B0,
        comparison_rules::ComparisonRules,
        comparison_trigger::ComparisonTriggerComponentKind as Kind,
        research_capabilities::ResearchBaseline,
        research_request::{
            ResearchComparison, ResearchResponse, tests::fixture as research_fixture,
        },
    },
};
use chrono::{Duration, Utc};
use serde_json::{Value, json};

fn source(partitions: &ResearchPartitions, id: &str) -> ValidationSourceSelection {
    let mut research = research_fixture();
    research.partitions = partitions.clone();
    research.intent_key = format!("synthetic-{id}-research");
    let retry = research.retry.clone();
    ValidationSourceSelection::RegisteredRun {
        research: Box::new(research),
        research_build_fingerprint: "a".repeat(64),
        comparison: Box::new(ValidationComparisonTemplate {
            intent_key: format!("synthetic-{id}-comparison"),
            score_threshold: threshold("0.5000"),
            outcome_event: None,
            rules: ComparisonRules::baseline(),
            retry,
        }),
        comparison_build_fingerprint: "b".repeat(64),
    }
}

fn threshold(value: &str) -> ComparisonThreshold {
    ComparisonThreshold {
        comparison: ResearchComparison::Ge,
        threshold: value.into(),
    }
}

fn shifted(parts: &ResearchPartitions, by: Duration) -> ResearchPartitions {
    let mut result = parts.clone();
    for part in [
        &mut result.train,
        &mut result.tune,
        &mut result.calibration,
        &mut result.test,
    ] {
        part.start += by;
        part.end += by;
        part.label_read_as_of += by;
    }
    result
}

fn base(count: usize) -> ValidationManifest {
    let request = research_fixture();
    let mut result = ValidationManifest {
        target: request.target,
        track: request.track,
        components: ValidationComponent::ALL,
        folds: Vec::new(),
        final_holdout_fold_id: format!("fold-{count}"),
        scenarios: Vec::new(),
    };
    for index in 0..count {
        let partitions = shifted(&request.partitions, Duration::days(90 * index as i64));
        let fold_id = format!("fold-{}", index + 1);
        let scenario_id = format!("main-{}", index + 1);
        result.scenarios.push(ValidationScenario {
            scenario_id: scenario_id.clone(),
            fold_id: fold_id.clone(),
            evaluation: ValidationScenarioKind::Main {
                source: Box::new(source(&partitions, &scenario_id)),
            },
        });
        result.folds.push(ValidationFold {
            fold_id,
            partitions,
        });
    }
    result
}

pub(crate) fn fixture() -> ValidationManifest {
    let mut result = base(2);
    let mut window = result.folds[0].partitions.clone();
    window.train.start -= Duration::days(1);
    // This sensitivity intentionally overlaps its main Test, and is never a new main fold.
    window.test.end += Duration::days(15);
    window.test.label_read_as_of = window.test.end;
    let child = |id: &str, evaluation| ValidationScenario {
        scenario_id: id.into(),
        fold_id: "fold-1".into(),
        evaluation,
    };
    result.scenarios.splice(
        1..1,
        [
            child(
                "cutoff",
                ValidationScenarioKind::Threshold {
                    main_scenario_id: "main-1".into(),
                    score_threshold: threshold("0.6000"),
                },
            ),
            child(
                "window",
                ValidationScenarioKind::TrainingWindow {
                    main_scenario_id: "main-1".into(),
                    source: Box::new(source(&window, "window")),
                    partitions: window,
                },
            ),
            child(
                "alternative",
                ValidationScenarioKind::ModelVersion {
                    main_scenario_id: "main-1".into(),
                    alternative: ValidationModelAlternative::NoAlternativeSelected {},
                },
            ),
        ],
    );
    result
}

fn decoded(value: Value) -> ValidationManifest {
    serde_json::from_value(value).unwrap()
}

pub(crate) fn original(id: u128) -> ValidationSourceSelection {
    let at = "2026-12-01T07:00:00Z"
        .parse::<chrono::DateTime<Utc>>()
        .unwrap();
    ValidationSourceSelection::RetrospectiveReview {
        comparison: ComparisonReadContext {
            job_id: Uuid::from_u128(id),
            read_as_of: at,
            registered_at: at - Duration::seconds(1),
            build_fingerprint: "c".repeat(64),
            business_hash: "d".repeat(64),
            header_hash: "e".repeat(64),
            rule_hash: ComparisonRules::baseline().content_hash().unwrap(),
            through_units: 28,
            view_hash: "f".repeat(64),
        },
    }
}

#[test]
fn fixed_components_preserve_both_original_controls_and_all_six_linear_baselines() {
    assert_eq!(
        ValidationComponent::ALL.map(ValidationComponent::baseline),
        [
            ResearchBaseline::B0,
            ResearchBaseline::B0,
            ResearchBaseline::B1,
            ResearchBaseline::B2,
            ResearchBaseline::B3,
            ResearchBaseline::B4,
            ResearchBaseline::B5,
            ResearchBaseline::B6,
        ]
    );
    for (response, first, second) in [
        (
            ResearchResponse::Continuous {},
            B0::TrainingMean,
            B0::SeededTrainingResponse,
        ),
        (
            research_fixture().target.response,
            B0::TrainingRate,
            B0::SeededUniformScore,
        ),
    ] {
        assert_eq!(
            ValidationComponent::ALL.map(|c| c.original_kind(&response)),
            [
                Kind::B0(first),
                Kind::B0(second),
                Kind::SelectedLinear,
                Kind::SelectedLinear,
                Kind::SelectedLinear,
                Kind::SelectedLinear,
                Kind::SelectedLinear,
                Kind::SelectedLinear,
            ]
        );
    }
    assert_eq!(
        serde_json::to_value(ValidationComponent::ALL).unwrap(),
        json!([
            "b0_historical",
            "b0_random",
            "b1",
            "b2",
            "b3",
            "b4",
            "b5",
            "b6"
        ])
    );
}

#[test]
fn complete_manifest_normalizes_exactly_without_reordering_or_dropping_sensitivity_gaps() {
    let request = fixture();
    let before = serde_json::to_value(&request).unwrap();
    let normalized = request.normalized().unwrap();
    assert_eq!(decoded(before.clone()), request);
    assert_eq!(normalized.normalized().unwrap(), normalized);
    assert_eq!(serde_json::to_value(&request).unwrap(), before);
    assert_eq!(
        normalized
            .scenarios
            .iter()
            .map(|s| s.scenario_id.as_str())
            .collect::<Vec<_>>(),
        ["main-1", "cutoff", "window", "alternative", "main-2"]
    );
    let normalized_json = serde_json::to_value(&normalized).unwrap();
    assert_eq!(
        normalized_json["scenarios"][3]["evaluation"]["alternative"],
        json!({"kind":"no_alternative_selected"})
    );
    let mut equivalent = before.clone();
    equivalent["target"]["response"]["threshold"] = json!("0.01");
    equivalent["scenarios"][1]["evaluation"]["score_threshold"]["threshold"] = json!("0.6");
    assert_eq!(decoded(equivalent).normalized().unwrap(), normalized);
    let mut different = before;
    different["scenarios"][1]["evaluation"]["score_threshold"]["threshold"] =
        json!("0.6000000000000000000000000001");
    assert_ne!(decoded(different).normalized().unwrap(), normalized);
}

#[test]
fn chronological_folds_accept_adjacent_half_open_tests_and_reject_one_microsecond_overlap() {
    let mut request = base(2);
    request.folds[1].partitions = shifted(&request.folds[1].partitions, Duration::days(-60));
    request.scenarios[1].evaluation = ValidationScenarioKind::Main {
        source: Box::new(source(&request.folds[1].partitions, "main-2")),
    };
    assert_eq!(
        request.folds[0].partitions.test.end,
        request.folds[1].partitions.test.start
    );
    request.validate().unwrap();
    request.folds[1].partitions = shifted(&request.folds[1].partitions, Duration::microseconds(-1));
    request.scenarios[1].evaluation = ValidationScenarioKind::Main {
        source: Box::new(source(&request.folds[1].partitions, "main-2")),
    };
    assert!(request.validate().is_err());
    for edit in 0..6 {
        let mut request = base(2);
        match edit {
            0 => {
                request.folds.swap(0, 1);
                request.scenarios.swap(0, 1);
                request.final_holdout_fold_id = "fold-1".into();
            }
            1 => request.final_holdout_fold_id = "fold-1".into(),
            2 => request.folds[0].fold_id = "fold-2".into(),
            3 => request.folds[0].partitions.test.end = request.folds[0].partitions.test.start,
            4 => {
                request.folds[0].partitions.train.label_read_as_of =
                    request.folds[0].partitions.tune.start + Duration::microseconds(1)
            }
            _ => request.folds.clear(),
        }
        assert!(request.normalized().is_err(), "{edit}");
    }
}

#[test]
fn manifest_rejects_missing_fields_unknown_qualifications_and_incomplete_component_lists() {
    let original = serde_json::to_value(fixture()).unwrap();
    for field in original.as_object().unwrap().keys() {
        let mut changed = original.clone();
        changed.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<ValidationManifest>(changed).is_err(),
            "{field}"
        );
    }
    for path in [
        "",
        "/folds/0",
        "/scenarios/0",
        "/scenarios/1/evaluation",
        "/scenarios/3/evaluation/alternative",
    ] {
        let mut changed = original.clone();
        changed
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("supported".into(), json!(true));
        assert!(
            serde_json::from_value::<ValidationManifest>(changed).is_err(),
            "{path}"
        );
    }
    for kind in [
        "empty",
        "missing",
        "extra",
        "duplicate",
        "reordered",
        "unregistered",
    ] {
        let mut changed = original.clone();
        match kind {
            "empty" => changed["components"] = json!([]),
            "missing" => {
                changed["components"].as_array_mut().unwrap().remove(1);
            }
            "extra" => changed["components"]
                .as_array_mut()
                .unwrap()
                .push(json!("b6")),
            "duplicate" => changed["components"][1] = json!("b0_historical"),
            "reordered" => changed["components"].as_array_mut().unwrap().swap(0, 1),
            _ => changed["components"][0] = json!("b0_best"),
        }
        assert!(
            !serde_json::from_value::<ValidationManifest>(changed)
                .is_ok_and(|m| m.validate().is_ok()),
            "{kind}"
        );
    }
    let mut changed = original.clone();
    changed["scenarios"][1]["evaluation"]["source"] =
        original["scenarios"][0]["evaluation"]["source"].clone();
    assert!(serde_json::from_value::<ValidationManifest>(changed).is_err());
    let mut changed = original;
    changed["scenarios"][3]["evaluation"]
        .as_object_mut()
        .unwrap()
        .remove("alternative");
    assert!(serde_json::from_value::<ValidationManifest>(changed).is_err());
}

#[test]
fn scenario_identities_groups_and_references_cannot_hide_or_replace_main_results() {
    let original = serde_json::to_value(fixture()).unwrap();
    for (path, value) in [
        ("/scenarios/1/scenario_id", json!("main-1")),
        ("/scenarios/4/scenario_id", json!("main-1")),
        ("/scenarios/1/evaluation/main_scenario_id", json!("main-2")),
        ("/scenarios/1/evaluation/main_scenario_id", json!("window")),
        ("/scenarios/1/evaluation/main_scenario_id", json!("missing")),
        ("/scenarios/1/fold_id", json!("missing")),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(decoded(changed).validate().is_err(), "{path}");
    }
    for id in ["", "UPPER", "../path", "空", "-prefix", &"a".repeat(65)] {
        for path in ["/scenarios/1/scenario_id", "/folds/0/fold_id"] {
            let mut changed = original.clone();
            *changed.pointer_mut(path).unwrap() = json!(id);
            assert!(decoded(changed).validate().is_err(), "{path}: {id}");
        }
    }
    let mut max_id = fixture();
    max_id.scenarios[1].scenario_id = "a".repeat(64);
    max_id.validate().unwrap();
    for edit in 0..4 {
        let mut request = fixture();
        match edit {
            0 => {
                request.scenarios.pop();
            }
            1 => request.scenarios.swap(0, 1),
            2 => request.scenarios.insert(1, request.scenarios[0].clone()),
            _ => request.scenarios.swap(1, 4),
        }
        assert!(request.normalized().is_err(), "{edit}");
    }
}

#[test]
fn registered_scope_threshold_and_training_window_contracts_are_exact() {
    let original = serde_json::to_value(fixture()).unwrap();
    for (path, value) in [
        (
            "/scenarios/1/evaluation/score_threshold/threshold",
            json!("0.50000"),
        ),
        (
            "/scenarios/1/evaluation/score_threshold/comparison",
            json!("le"),
        ),
        (
            "/scenarios/1/evaluation/score_threshold/threshold",
            json!("0.00000000000000000000000000001"),
        ),
        (
            "/scenarios/0/evaluation/source/research/track",
            json!("detector"),
        ),
        (
            "/scenarios/0/evaluation/source/research/target/horizon",
            json!(10),
        ),
        (
            "/scenarios/0/evaluation/source/research/partitions/test/end",
            json!("2026-04-30T00:00:00Z"),
        ),
        (
            "/scenarios/2/evaluation/source/research/intent_key",
            original["scenarios"][0]["evaluation"]["source"]["comparison"]["intent_key"].clone(),
        ),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(decoded(changed).normalized().is_err(), "{path}");
    }
    let mut unchanged_window = fixture();
    let main_parts = unchanged_window.folds[0].partitions.clone();
    unchanged_window.scenarios[2].evaluation = ValidationScenarioKind::TrainingWindow {
        main_scenario_id: "main-1".into(),
        source: Box::new(source(&main_parts, "window")),
        partitions: main_parts,
    };
    assert!(unchanged_window.validate().is_err());
    // A valid later four-stage split must still not fit on the explicitly reserved final Test.
    let mut intrusion = fixture();
    let parts = shifted(&intrusion.folds[0].partitions, Duration::days(91));
    parts.validate().unwrap();
    intrusion.scenarios[2].evaluation = ValidationScenarioKind::TrainingWindow {
        main_scenario_id: "main-1".into(),
        source: Box::new(source(&parts, "window")),
        partitions: parts,
    };
    assert!(intrusion.validate().is_err());

    // End <= final Test is insufficient if a later label-read clock leaks its information.
    let mut cutoff = fixture();
    let mut parts = shifted(&cutoff.folds[0].partitions, Duration::days(90));
    parts.test.start += Duration::microseconds(1);
    parts.validate().unwrap();
    cutoff.scenarios[2].evaluation = ValidationScenarioKind::TrainingWindow {
        main_scenario_id: "main-1".into(),
        source: Box::new(source(&parts, "window")),
        partitions: parts.clone(),
    };
    cutoff.validate().unwrap(); // Reading exactly at the final boundary is permitted.
    parts.calibration.label_read_as_of += Duration::microseconds(1);
    parts.validate().unwrap(); // Still a valid original four-stage split.
    cutoff.scenarios[2].evaluation = ValidationScenarioKind::TrainingWindow {
        main_scenario_id: "main-1".into(),
        source: Box::new(source(&parts, "window")),
        partitions: parts,
    };
    assert!(
        cutoff
            .validate()
            .unwrap_err()
            .to_string()
            .contains("validation_final_holdout")
    );
}

#[test]
fn model_version_sensitivity_preserves_unselected_gap_and_rejects_build_only_substitution() {
    let mut request = fixture();
    request.validate().unwrap();
    let mut alternate = source(&request.folds[0].partitions, "new-build");
    let ValidationSourceSelection::RegisteredRun {
        research_build_fingerprint,
        comparison_build_fingerprint,
        ..
    } = &mut alternate
    else {
        unreachable!()
    };
    *research_build_fingerprint = "3".repeat(64);
    *comparison_build_fingerprint = "4".repeat(64);
    request.scenarios[3].evaluation = ValidationScenarioKind::ModelVersion {
        main_scenario_id: "main-1".into(),
        alternative: ValidationModelAlternative::Selected {
            source: Box::new(alternate),
        },
    };
    let error = request.validate().unwrap_err();
    assert!(error.to_string().contains("validation_model_version"));
}

#[test]
fn retrospective_inventory_defers_actual_body_qualification_but_rejects_reuse_and_mode_mixing() {
    let mut request = fixture();
    for (index, scenario) in request.scenarios.iter_mut().enumerate() {
        if let ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } = &mut scenario.evaluation
        {
            **source = original(index as u128 + 1);
        }
    }
    request.scenarios[3].evaluation = ValidationScenarioKind::ModelVersion {
        main_scenario_id: "main-1".into(),
        alternative: ValidationModelAlternative::Selected {
            source: Box::new(original(8)),
        },
    };
    // Synthetic contexts pass shape only. Different roots do not prove alternative algorithms.
    assert_eq!(request.normalized().unwrap().scenarios.len(), 5);
    let before = request.clone();
    let ValidationScenarioKind::TrainingWindow {
        source: window_source,
        ..
    } = &mut request.scenarios[2].evaluation
    else {
        unreachable!()
    };
    **window_source = original(1);
    let ValidationSourceSelection::RetrospectiveReview { comparison } = window_source.as_mut()
    else {
        unreachable!()
    };
    comparison.view_hash = "9".repeat(64); // Changing a prefix cannot turn one job into two sources.
    assert!(request.validate().is_err());
    request = before;
    request.scenarios[0].evaluation = ValidationScenarioKind::Main {
        source: Box::new(source(&request.folds[0].partitions, "new-mode")),
    };
    assert!(request.validate().is_err());
}

#[test]
fn manifest_capacity_keeps_joint_limits_and_rejects_oversize_before_normalization() {
    let mut request = base(8);
    for index in (0..8).rev() {
        request.scenarios.insert(
            index + 1,
            ValidationScenario {
                scenario_id: format!("version-{}", index + 1),
                fold_id: format!("fold-{}", index + 1),
                evaluation: ValidationScenarioKind::ModelVersion {
                    main_scenario_id: format!("main-{}", index + 1),
                    alternative: ValidationModelAlternative::NoAlternativeSelected {},
                },
            },
        );
    }
    assert_eq!(request.scenarios.len(), 16);
    request.validate().unwrap();
    let last = request.scenarios.last().unwrap().clone();
    request.scenarios.push(last);
    assert_eq!(request.validate().unwrap_err().code(), "capacity_exceeded");
    assert_eq!(base(9).validate().unwrap_err().code(), "capacity_exceeded");
    let mut empty = base(1);
    empty.scenarios.clear();
    assert!(empty.validate().is_err());
    let mut huge = fixture();
    huge.scenarios[0].scenario_id = "x".repeat(ValidationRules::baseline().maximum_request_bytes);
    assert_eq!(huge.normalized().unwrap_err().code(), "capacity_exceeded");
}
