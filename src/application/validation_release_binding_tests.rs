//! Synthetic explicit conditions; passing declarations is never evidence of research validity.
use super::*;
use crate::{
    application::{
        comparison_queries::ComparisonReadContext,
        validation_manifest::tests::fixture as manifest_fixture,
    },
    domain::{
        comparison_rules::{ComparisonRules, ComparisonThreshold},
        research_request::{ResearchComparison, ResearchResponse, ResearchTrack},
        validation_hypotheses::{ValidationPrimaryLoss, tests::fixture as hypothesis_fixture},
        validation_release::{
            ValidationRequiredStratum as S, ValidationStratification, ValidationSupportThresholds,
        },
    },
};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

pub(crate) fn fixture() -> (
    ValidationReleaseConditions,
    ValidationManifest,
    ValidationHypothesisPlan,
) {
    let manifest = manifest_fixture();
    let mut hypotheses = hypothesis_fixture(4);
    for h in &mut hypotheses.families[0].hypotheses {
        h.loss = ValidationPrimaryLoss::Brier;
    }
    let minimum = ValidationSupportThresholds {
        minimum_samples: 64,
        minimum_groups: 20,
        minimum_positive_samples: 16,
        minimum_negative_samples: 16,
    };
    let conditions = ValidationReleaseConditions {
        calibration: minimum.clone(),
        evaluation: minimum,
        maximum_unknown_label_ratio: "0.1000".into(),
        maximum_missing_prediction_ratio: "0.1000".into(),
        maximum_calibration_error: "0.0500".into(),
        maximum_single_group_share: "0.2000".into(),
        event: ValidationEventDefinition::BinaryResponse {},
        primary_loss: ValidationPrimaryLoss::Brier,
        required_hypothesis_ids: hypotheses.families[0]
            .hypotheses
            .iter()
            .map(|h| h.hypothesis_id.clone())
            .collect(),
        required_scenario_ids: manifest
            .scenarios
            .iter()
            .map(|s| s.scenario_id.clone())
            .collect(),
        stratification: ValidationStratification {
            market_return_5_boundaries: ["-0.0200".into(), "0.0200".into()],
            member_mean_amount_cny_boundaries: ["1000000.00".into(), "10000000.00".into()],
        },
        required_strata: vec![
            S::MarketLow,
            S::MarketMiddle,
            S::MarketHigh,
            S::LiquidityLow,
            S::LiquidityMiddle,
            S::LiquidityHigh,
        ],
    };
    (conditions, manifest, hypotheses)
}

fn decoded(v: Value) -> ValidationReleaseConditions {
    serde_json::from_value(v).unwrap()
}

fn continuous(manifest: &mut ValidationManifest, event: Option<ComparisonThreshold>) {
    manifest.target.response = ResearchResponse::Continuous {};
    for scenario in &mut manifest.scenarios {
        let source = match &mut scenario.evaluation {
            ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. } => Some(source),
            ValidationScenarioKind::ModelVersion {
                alternative: ValidationModelAlternative::Selected { source },
                ..
            } => Some(source),
            _ => None,
        };
        if let Some(source) = source
            && let ValidationSourceSelection::RegisteredRun {
                research,
                comparison,
                ..
            } = source.as_mut()
        {
            research.target = manifest.target.clone();
            comparison.outcome_event = event.clone();
        }
    }
}

#[test]
fn explicit_release_conditions_roundtrip_and_normalize_without_changing_precision_or_scope() {
    let rules = ValidationRules::baseline();
    let (conditions, manifest, hypotheses) = fixture();
    validate_release_binding(&conditions, &manifest, &hypotheses, &rules).unwrap();
    let before = serde_json::to_value(&conditions).unwrap();
    assert_eq!(decoded(before.clone()), conditions);
    let canonical = conditions.normalized(&rules).unwrap();
    assert_eq!(canonical.normalized(&rules).unwrap(), canonical);
    let mut equivalent = conditions.clone();
    equivalent.maximum_unknown_label_ratio = "0.1".into();
    equivalent.required_hypothesis_ids.reverse();
    equivalent.required_scenario_ids.reverse();
    equivalent.required_strata.reverse();
    equivalent.stratification.market_return_5_boundaries = ["-0.02".into(), "0.02".into()];
    assert_eq!(equivalent.normalized(&rules).unwrap(), canonical);
    assert_eq!(serde_json::to_value(&conditions).unwrap(), before);
    let mut changed = conditions.clone();
    changed.maximum_unknown_label_ratio = "0.1000000000000000000000000001".into();
    assert_ne!(changed.normalized(&rules).unwrap(), canonical);
    changed = conditions;
    changed.stratification.member_mean_amount_cny_boundaries[0] =
        "1000000.0000000000000000000001".into();
    assert_ne!(changed.normalized(&rules).unwrap(), canonical);
}

#[test]
fn all_release_fields_are_required_and_inputs_cannot_self_report_support_or_validity() {
    let original = serde_json::to_value(fixture().0).unwrap();
    for path in ["", "/calibration", "/evaluation", "/stratification"] {
        for field in original.pointer(path).unwrap().as_object().unwrap().keys() {
            let mut changed = original.clone();
            changed
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(
                serde_json::from_value::<ValidationReleaseConditions>(changed).is_err(),
                "{path}/{field}"
            );
        }
    }
    for path in [
        "",
        "/calibration",
        "/evaluation",
        "/event",
        "/stratification",
    ] {
        for field in [
            "supported",
            "verified",
            "release_eligible",
            "current_industry",
        ] {
            let mut changed = original.clone();
            changed
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(field.into(), json!(true));
            assert!(
                serde_json::from_value::<ValidationReleaseConditions>(changed).is_err(),
                "{path}/{field}"
            );
        }
    }
    for field in [
        "maximum_unknown_label_ratio",
        "maximum_missing_prediction_ratio",
        "maximum_calibration_error",
        "maximum_single_group_share",
    ] {
        for value in [Value::Null, json!(0), json!([])] {
            let mut changed = original.clone();
            changed[field] = value;
            assert!(
                serde_json::from_value::<ValidationReleaseConditions>(changed).is_err(),
                "{field}"
            );
        }
    }
}

#[test]
fn support_minima_are_independent_lower_bounds_but_must_fit_registered_capacities() {
    let rules = ValidationRules::baseline();
    let original = serde_json::to_value(fixture().0).unwrap();
    for scope in ["calibration", "evaluation"] {
        for (field, below) in [
            ("minimum_samples", 63),
            ("minimum_groups", 19),
            ("minimum_positive_samples", 15),
            ("minimum_negative_samples", 15),
        ] {
            let mut changed = original.clone();
            changed[scope][field] = json!(below);
            assert!(
                decoded(changed).validate(&rules).is_err(),
                "{scope}/{field}"
            );
        }
    }
    let mut conditions = fixture().0;
    conditions.calibration.minimum_groups = 100;
    conditions.calibration.minimum_positive_samples = 40;
    conditions.calibration.minimum_negative_samples = 40;
    conditions.validate(&rules).unwrap(); // Minimum samples64 is compatible with groups100/classes80.
    conditions.calibration.minimum_samples = rules.maximum_samples;
    conditions.evaluation.minimum_samples = rules.maximum_total_samples;
    conditions.validate(&rules).unwrap();
    conditions.calibration.minimum_samples += 1;
    assert_eq!(
        conditions.validate(&rules).unwrap_err().code,
        "capacity_exceeded"
    );
    conditions = fixture().0;
    conditions.evaluation.minimum_samples = rules.maximum_total_samples + 1;
    assert!(conditions.validate(&rules).is_err());
    conditions = fixture().0;
    conditions.calibration.minimum_positive_samples = rules.maximum_samples;
    assert!(conditions.validate(&rules).is_err());
    conditions = fixture().0;
    conditions.calibration.minimum_positive_samples = usize::MAX;
    assert_eq!(
        conditions.validate(&rules).unwrap_err().code,
        "capacity_exceeded"
    );
}

#[test]
fn exact_ratios_and_original_unit_strata_boundaries_reject_invalid_or_rounded_values() {
    let rules = ValidationRules::baseline();
    let original = serde_json::to_value(fixture().0).unwrap();
    for field in [
        "maximum_unknown_label_ratio",
        "maximum_missing_prediction_ratio",
        "maximum_calibration_error",
        "maximum_single_group_share",
    ] {
        for bad in [
            "-0.0000000000000000000000000001",
            "1.0000000000000000000000000001",
            "0.00000000000000000000000000001",
            "NaN",
            "1e-2",
        ] {
            let mut changed = original.clone();
            changed[field] = json!(bad);
            assert!(
                decoded(changed).normalized(&rules).is_err(),
                "{field}/{bad}"
            );
        }
        let mut one = original.clone();
        one[field] = json!("1");
        decoded(one).validate(&rules).unwrap();
        let mut zero = original.clone();
        zero[field] = json!("0");
        assert_eq!(
            decoded(zero).validate(&rules).is_ok(),
            field != "maximum_single_group_share"
        );
    }
    for (field, bounds) in [
        ("market_return_5_boundaries", ["0.02", "0.0200"]),
        ("market_return_5_boundaries", ["0.02", "-0.02"]),
        ("member_mean_amount_cny_boundaries", ["-1", "100"]),
        ("member_mean_amount_cny_boundaries", ["100", "100"]),
    ] {
        let mut changed = original.clone();
        changed["stratification"][field] = json!(bounds);
        assert!(decoded(changed).validate(&rules).is_err());
    }
    let mut exact = fixture().0;
    exact.stratification.market_return_5_boundaries =
        ["0".into(), "0.0000000000000000000000000001".into()];
    exact.stratification.member_mean_amount_cny_boundaries =
        ["0".into(), "79228162514264337593543950335".into()];
    exact.validate(&rules).unwrap();
}

#[test]
fn required_lists_cannot_be_empty_repeated_unknown_or_select_only_one_dimension() {
    let rules = ValidationRules::baseline();
    let original = serde_json::to_value(fixture().0).unwrap();
    for field in [
        "required_hypothesis_ids",
        "required_scenario_ids",
        "required_strata",
    ] {
        let mut empty = original.clone();
        empty[field] = json!([]);
        assert!(decoded(empty).validate(&rules).is_err());
        let mut duplicate = original.clone();
        let first = duplicate[field][0].clone();
        duplicate[field].as_array_mut().unwrap().push(first);
        assert!(decoded(duplicate).validate(&rules).is_err());
    }
    let mut conditions = fixture().0;
    conditions.required_strata = vec![S::HistoricalIndustry, S::HistoricalRegime, S::MarketLow];
    assert!(conditions.validate(&rules).is_err());
    conditions.required_strata = vec![S::HistoricalIndustry, S::HistoricalRegime, S::LiquidityHigh];
    assert!(conditions.validate(&rules).is_err());
    conditions.required_strata.extend([S::MarketLow]);
    conditions.validate(&rules).unwrap(); // Unknown actual classifications remain unverified.
    let mut invalid = original;
    invalid["required_strata"][0] = json!("current_hot_industry");
    assert!(serde_json::from_value::<ValidationReleaseConditions>(invalid).is_err());
    conditions.required_hypothesis_ids[0] = "../escape".into();
    assert!(conditions.validate(&rules).is_err());
}

#[test]
fn all_four_primary_b6_contrasts_must_be_required_in_the_actual_main_test_scope() {
    let rules = ValidationRules::baseline();
    for index in 0..4 {
        let (mut conditions, manifest, hypotheses) = fixture();
        conditions.required_hypothesis_ids.remove(index);
        assert!(validate_release_binding(&conditions, &manifest, &hypotheses, &rules).is_err());
    }
    for edit in 0..4 {
        let (conditions, mut manifest, mut hypotheses) = fixture();
        match edit {
            0 => hypotheses.families[0].hypotheses[0].candidate = ValidationComponent::B2,
            1 => {
                hypotheses.families[0].hypotheses[0].scope =
                    ValidationHypothesisScope::ScenarioTest {
                        scenario_id: "main-1".into(),
                    }
            }
            2 => hypotheses.families[0].hypotheses[0].baseline = ValidationComponent::B3,
            _ => {
                continuous(
                    &mut manifest,
                    Some(ComparisonThreshold {
                        comparison: ResearchComparison::Ge,
                        threshold: "0".into(),
                    }),
                );
            }
        }
        assert!(
            validate_release_binding(&conditions, &manifest, &hypotheses, &rules).is_err(),
            "{edit}"
        );
    }
    let (mut conditions, manifest, hypotheses) = fixture();
    conditions.required_hypothesis_ids[0] = "missing".into();
    assert!(validate_release_binding(&conditions, &manifest, &hypotheses, &rules).is_err());
    let (conditions, manifest, mut hypotheses) = fixture();
    hypotheses.families[0].hypotheses[0].loss = ValidationPrimaryLoss::LogLoss;
    assert!(validate_release_binding(&conditions, &manifest, &hypotheses, &rules).is_err());
}

#[test]
fn all_main_scenarios_and_even_nonrequired_hypothesis_references_must_exist() {
    let rules = ValidationRules::baseline();
    let (mut conditions, manifest, hypotheses) = fixture();
    conditions.required_scenario_ids.retain(|id| id != "main-2");
    assert!(validate_release_binding(&conditions, &manifest, &hypotheses, &rules).is_err());
    let (mut conditions, manifest, hypotheses) = fixture();
    conditions.required_scenario_ids.push("missing".into());
    assert!(validate_release_binding(&conditions, &manifest, &hypotheses, &rules).is_err());
    let (conditions, manifest, mut hypotheses) = fixture();
    let mut extra = hypotheses.families[0].hypotheses[0].clone();
    extra.hypothesis_id = "extra".into();
    extra.scope = ValidationHypothesisScope::ScenarioTest {
        scenario_id: "missing".into(),
    };
    hypotheses.families[0].hypotheses.push(extra);
    assert!(validate_release_binding(&conditions, &manifest, &hypotheses, &rules).is_err());
    hypotheses.families[0].hypotheses.last_mut().unwrap().scope =
        ValidationHypothesisScope::ScenarioTest {
            scenario_id: "alternative".into(),
        };
    validate_release_binding(&conditions, &manifest, &hypotheses, &rules).unwrap(); // A declared unavailable model remains in the criteria, not silently removed.
}

#[test]
fn continuous_events_bind_every_actual_source_and_no_event_cannot_support_probability_loss() {
    let rules = ValidationRules::baseline();
    let (mut conditions, mut manifest, mut hypotheses) = fixture();
    continuous(&mut manifest, None);
    conditions.event = ValidationEventDefinition::NotApplicable {};
    assert!(validate_release_binding(&conditions, &manifest, &hypotheses, &rules).is_err());
    conditions.primary_loss = ValidationPrimaryLoss::MeanSquaredError;
    for h in &mut hypotheses.families[0].hypotheses {
        h.loss = conditions.primary_loss;
    }
    validate_release_binding(&conditions, &manifest, &hypotheses, &rules).unwrap(); // Continuous diagnostics; probability remains not applicable.
    let event = ComparisonThreshold {
        comparison: ResearchComparison::Le,
        threshold: "-0.0200".into(),
    };
    continuous(&mut manifest, Some(event.clone()));
    conditions.event = ValidationEventDefinition::ContinuousEvent {
        threshold: event.normalized().unwrap(),
    };
    conditions.primary_loss = ValidationPrimaryLoss::LogLoss;
    for h in &mut hypotheses.families[0].hypotheses {
        h.loss = conditions.primary_loss;
    }
    validate_release_binding(&conditions, &manifest, &hypotheses, &rules).unwrap();
    let ValidationScenarioKind::TrainingWindow { source, .. } =
        &mut manifest.scenarios[2].evaluation
    else {
        unreachable!()
    };
    let ValidationSourceSelection::RegisteredRun { comparison, .. } = source.as_mut() else {
        unreachable!()
    };
    comparison.outcome_event = Some(ComparisonThreshold {
        comparison: ResearchComparison::Le,
        threshold: "-0.0200000000000000000000000001".into(),
    });
    assert!(
        validate_release_binding(&conditions, &manifest, &hypotheses, &rules)
            .unwrap_err()
            .to_string()
            .contains("validation_original_event")
    );
}

#[test]
fn detector_and_retrospective_shapes_do_not_grant_paired_or_probability_qualification() {
    let rules = ValidationRules::baseline();
    let (conditions, mut manifest, hypotheses) = fixture();
    manifest.track = ResearchTrack::Detector;
    for scenario in &mut manifest.scenarios {
        if let ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } = &mut scenario.evaluation
            && let ValidationSourceSelection::RegisteredRun { research, .. } = source.as_mut()
        {
            research.track = ResearchTrack::Detector;
        }
    }
    validate_release_binding(&conditions, &manifest, &hypotheses, &rules).unwrap();
    let at: DateTime<Utc> = "2026-12-01T07:00:00Z".parse().unwrap();
    for (index, scenario) in manifest.scenarios.iter_mut().enumerate() {
        if let ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } = &mut scenario.evaluation
        {
            **source = ValidationSourceSelection::RetrospectiveReview {
                comparison: ComparisonReadContext {
                    job_id: Uuid::from_u128(index as u128 + 1),
                    read_as_of: at,
                    registered_at: at - Duration::seconds(1),
                    build_fingerprint: "a".repeat(64),
                    business_hash: "b".repeat(64),
                    header_hash: "c".repeat(64),
                    rule_hash: ComparisonRules::baseline().content_hash().unwrap(),
                    through_units: 28,
                    view_hash: "d".repeat(64),
                },
            };
        }
    }
    validate_release_binding(&conditions, &manifest, &hypotheses, &rules).unwrap();
    // These are nonexistent synthetic coordinates. The API returns only contract validity, no eligibility object.
    assert!(
        serde_json::to_value(&conditions)
            .unwrap()
            .get("release_eligible")
            .is_none()
    );
}

#[test]
fn joint_request_budget_applies_before_cloning_and_cannot_be_reset_per_declaration() {
    let rules = ValidationRules::baseline();
    let (mut conditions, mut manifest, hypotheses) = fixture();
    conditions.required_hypothesis_ids[0] = "x".repeat(rules.maximum_request_bytes);
    assert_eq!(
        conditions.normalized(&rules).unwrap_err().field,
        "validation_release_bytes"
    );
    conditions = fixture().0;
    // The combined limit is checked first, even when each individual declaration fits8MiB.
    conditions.required_hypothesis_ids[0] = "x".repeat(rules.maximum_request_bytes / 2);
    manifest.scenarios[0].scenario_id = "y".repeat(rules.maximum_request_bytes / 2);
    assert!(
        validate_release_binding(&conditions, &manifest, &hypotheses, &rules)
            .unwrap_err()
            .to_string()
            .contains("validation_release_binding_bytes")
    );
}
