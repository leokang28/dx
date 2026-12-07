//! Synthetic complete declarations; no actual original publication or preregistration is implied.
use super::*;
use crate::application::{
    validation_manifest::tests::original as original_comparison,
    validation_release_binding::tests::fixture as declarations,
};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};

fn fixture() -> ValidationProtocolRequest {
    let (release, manifest, hypotheses) = declarations();
    ValidationProtocolRequest {
        intent_key: "synthetic-validation-protocol".into(),
        protocol_version: VALIDATION_PROTOCOL_VERSION.into(),
        manifest,
        hypotheses,
        release,
        random_seed: "fedcba9876543210".into(),
        rules: ValidationRules::baseline(),
        retry: RetryPolicy {
            unit_timeout_seconds: 300,
            progress_timeout_seconds: 360,
            total_timeout_seconds: 86400,
            ..Default::default()
        },
    }
}

fn decoded(value: Value) -> ValidationProtocolRequest {
    serde_json::from_value(value).unwrap()
}

fn field(error: super::super::error::AppError) -> String {
    match error {
        super::super::error::AppError::Domain(e) => e.field,
        other => panic!("unexpected error: {other}"),
    }
}

fn equivalent(request: &ValidationProtocolRequest) -> ValidationProtocolRequest {
    let mut result = request.clone();
    result.release.maximum_unknown_label_ratio = "0.1".into();
    result.release.stratification.market_return_5_boundaries[0] = "-0.02".into();
    result.release.required_hypothesis_ids.reverse();
    result.release.required_scenario_ids.reverse();
    result.release.required_strata.reverse();
    result.hypotheses.confidence_level = "0.95".into();
    result.hypotheses.families[0].alpha = "0.05".into();
    result.hypotheses.families[0].hypotheses.reverse();
    let mut encoded = serde_json::to_value(result).unwrap();
    let main = &mut encoded["manifest"]["scenarios"][0]["evaluation"]["source"];
    main["comparison"]["score_threshold"]["threshold"] = json!("0.5");
    let part = &mut main["research"]["partitions"]["test"];
    let time = part["start"]
        .as_str()
        .unwrap()
        .parse::<DateTime<Utc>>()
        .unwrap();
    part["start"] = json!(
        time.with_timezone(&chrono::FixedOffset::east_opt(28800).unwrap())
            .to_rfc3339()
    );
    decoded(encoded)
}

#[test]
fn complete_protocol_roundtrips_with_exact_equivalence_and_retains_every_declared_item() {
    let request = fixture();
    let before = serde_json::to_value(&request).unwrap();
    assert_eq!(decoded(before.clone()), request);
    let normalized = request.normalized().unwrap();
    assert_eq!(normalized.normalized().unwrap(), normalized);
    assert_eq!(equivalent(&request).normalized().unwrap(), normalized);
    assert_eq!(
        equivalent(&request).content_hash(&"a".repeat(64)).unwrap(),
        request.content_hash(&"a".repeat(64)).unwrap()
    );
    assert_eq!(normalized.manifest.scenarios.len(), 5);
    assert_eq!(normalized.manifest.components.len(), 8);
    assert_eq!(normalized.hypotheses.families[0].hypotheses.len(), 4);
    assert!(matches!(
        normalized.manifest.scenarios[3].evaluation,
        ValidationScenarioKind::ModelVersion {
            alternative: ValidationModelAlternative::NoAlternativeSelected {},
            ..
        }
    ));
    assert_eq!(serde_json::to_value(request).unwrap(), before);
}

#[test]
fn complete_protocol_requires_all_fields_and_refuses_self_reported_or_unregistered_identity() {
    let request = fixture();
    let value = serde_json::to_value(&request).unwrap();
    for name in value.as_object().unwrap().keys() {
        let mut missing = value.clone();
        missing.as_object_mut().unwrap().remove(name);
        assert!(
            serde_json::from_value::<ValidationProtocolRequest>(missing).is_err(),
            "{name}"
        );
    }
    for name in [
        "registered_at",
        "supported",
        "preregistered",
        "request_hash",
        "build_fingerprint",
    ] {
        let mut extra = value.clone();
        extra[name] = json!("caller assertion");
        assert!(
            serde_json::from_value::<ValidationProtocolRequest>(extra).is_err(),
            "{name}"
        );
    }
    for (path, replacement, expected) in [
        (
            "/protocol_version",
            json!("m4-validation-protocol-v2"),
            "validation_protocol_version",
        ),
        ("/intent_key", json!(" \t"), "validation_intent"),
        ("/intent_key", json!("x".repeat(129)), "validation_intent"),
        ("/retry/unit_timeout_seconds", json!(301), "retry"),
    ] {
        let mut invalid = value.clone();
        *invalid.pointer_mut(path).unwrap() = replacement;
        assert_eq!(field(decoded(invalid).validate().unwrap_err()), expected);
    }
    let mut invalid = request.clone();
    invalid.rules.maximum_samples += 1;
    assert!(invalid.normalized().is_err());
    invalid = request.clone();
    invalid.release.required_hypothesis_ids.pop();
    assert_eq!(
        field(invalid.normalized().unwrap_err()),
        "validation_required_contrasts"
    );
    for build in [
        "".to_string(),
        "a".repeat(63),
        "A".repeat(64),
        "g".repeat(64),
    ] {
        assert_eq!(
            field(request.content_hash(&build).unwrap_err()),
            "validation_build"
        );
    }
}

#[test]
fn complete_identity_binds_nested_sources_choices_thresholds_families_and_operational_budgets() {
    let request = fixture();
    let build = "a".repeat(64);
    let identity = request.content_hash(&build).unwrap();
    let value = serde_json::to_value(&request).unwrap();
    let mut changes = vec![
        ("/intent_key", json!("another-intent")),
        ("/random_seed", json!("fedcba9876543211")),
        ("/retry/max_attempts", json!(4)),
        (
            "/release/maximum_unknown_label_ratio",
            json!("0.1000000000000000000000000001"),
        ),
        ("/release/maximum_missing_prediction_ratio", json!("0.2")),
        ("/release/maximum_calibration_error", json!("0.04")),
        ("/release/maximum_single_group_share", json!("0.1")),
        ("/release/calibration/minimum_samples", json!(65)),
        ("/release/evaluation/minimum_groups", json!(21)),
        (
            "/release/stratification/market_return_5_boundaries/0",
            json!("-0.0200000000000000000000000001"),
        ),
        (
            "/release/stratification/member_mean_amount_cny_boundaries/1",
            json!("10000000.000000000000000000001"),
        ),
        (
            "/release/required_strata",
            json!(["market_low", "liquidity_low"]),
        ),
        (
            "/release/required_scenario_ids",
            json!(["main-1", "main-2"]),
        ),
        ("/hypotheses/confidence_level", json!("0.96")),
        ("/hypotheses/families/0/alpha", json!("0.04")),
        ("/hypotheses/families/0/family_id", json!("another-family")),
        (
            "/hypotheses/families/0/hypotheses/0/minimum_improvement",
            json!("0.0000000000000000000000000001"),
        ),
        (
            "/manifest/scenarios/1/evaluation/score_threshold/threshold",
            json!("0.7"),
        ),
    ];
    let main = "/manifest/scenarios/0/evaluation/source";
    let nested = [
        ("research/intent_key", json!("new-research-intent")),
        ("research/retry/max_attempts", json!(4)),
        ("research/random_seed", json!("0000000000000000")),
        ("research/histories/0/prefix_hash", json!("9".repeat(64))),
        ("research_build_fingerprint", json!("9".repeat(64))),
        ("comparison/intent_key", json!("new-comparison-intent")),
        ("comparison/retry/max_attempts", json!(4)),
        ("comparison/score_threshold/threshold", json!("0.51")),
        ("comparison_build_fingerprint", json!("9".repeat(64))),
    ];
    let nested_paths: Vec<_> = nested
        .iter()
        .map(|(suffix, _)| format!("{main}/{suffix}"))
        .collect();
    for (path, (_, replacement)) in nested_paths.iter().zip(nested) {
        changes.push((path.as_str(), replacement));
    }
    for (path, replacement) in changes {
        let mut changed = value.clone();
        *changed.pointer_mut(path).unwrap() = replacement;
        let changed = decoded(changed);
        assert_ne!(
            changed
                .content_hash(&build)
                .unwrap_or_else(|e| panic!("{path}: {e}")),
            identity,
            "{path}"
        );
        assert_eq!(
            changed
                .validate_same_intent(&build, &request, &build)
                .unwrap_err()
                .code(),
            "context_conflict",
            "{path}"
        );
    }
    assert_ne!(request.content_hash(&"b".repeat(64)).unwrap(), identity);
    let mut additional = request.clone();
    let mut hypothesis = additional.hypotheses.families[0].hypotheses[0].clone();
    hypothesis.hypothesis_id = "extra-preserved".into();
    additional.hypotheses.families[0]
        .hypotheses
        .push(hypothesis);
    assert_ne!(additional.content_hash(&build).unwrap(), identity);
}

#[test]
fn target_track_exact_fold_clocks_and_full_scenario_inventory_are_part_of_identity() {
    use crate::domain::research_request::{ResearchResponse, ResearchTrack};
    let request = fixture();
    let build = "a".repeat(64);
    let identity = request.content_hash(&build).unwrap();
    for change in 0..6 {
        let mut changed = request.clone();
        match change {
            0 => {
                if let ResearchResponse::Binary { threshold, .. } =
                    &mut changed.manifest.target.response
                {
                    *threshold = "0.1234567890123456789012345678".into();
                }
            }
            1 => changed.manifest.target.horizon = 10,
            2 => changed.manifest.track = ResearchTrack::Detector,
            3 => {
                changed.manifest.folds[1].partitions.test.start += Duration::microseconds(1);
                if let ValidationScenarioKind::Main { source } =
                    &mut changed.manifest.scenarios[4].evaluation
                    && let ValidationSourceSelection::RegisteredRun { research, .. } =
                        source.as_mut()
                {
                    research.partitions = changed.manifest.folds[1].partitions.clone();
                }
            }
            4 => changed.manifest.scenarios.swap(1, 2),
            5 => {
                changed.manifest.scenarios.remove(3);
                changed
                    .release
                    .required_scenario_ids
                    .retain(|id| id != "alternative");
            }
            _ => unreachable!(),
        }
        for scenario in &mut changed.manifest.scenarios {
            let source = match &mut scenario.evaluation {
                ValidationScenarioKind::Main { source }
                | ValidationScenarioKind::TrainingWindow { source, .. } => Some(source),
                _ => None,
            };
            if let Some(source) = source
                && let ValidationSourceSelection::RegisteredRun { research, .. } = source.as_mut()
            {
                research.target = changed.manifest.target.clone();
                research.track = changed.manifest.track;
            }
        }
        assert_ne!(
            changed
                .content_hash(&build)
                .unwrap_or_else(|e| panic!("change {change}: {e}")),
            identity,
            "change {change}"
        );
        assert_eq!(
            changed
                .validate_same_intent(&build, &request, &build)
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}

#[test]
fn seed_has_all_u64_bits_without_numeric_json_or_noncanonical_hex() {
    let mut request = fixture();
    assert_eq!(request.seed().unwrap(), 0xfedcba9876543210);
    for (seed, expected) in [("0000000000000000", 0), ("ffffffffffffffff", u64::MAX)] {
        request.random_seed = seed.into();
        request.validate().unwrap();
        assert_eq!(
            decoded(serde_json::to_value(&request).unwrap())
                .seed()
                .unwrap(),
            expected
        );
    }
    for seed in [
        "",
        "0",
        "fffffffffffffffff",
        "FFFFFFFFFFFFFFFF",
        "0xffffffffffffffff",
        "gggggggggggggggg",
        "000000000000000 ",
    ] {
        request.random_seed = seed.into();
        assert_eq!(field(request.validate().unwrap_err()), "validation_seed");
    }
    let mut numeric = serde_json::to_value(fixture()).unwrap();
    numeric["random_seed"] = json!(u64::MAX);
    assert!(serde_json::from_value::<ValidationProtocolRequest>(numeric).is_err());
}

#[test]
fn same_intent_checks_original_body_and_build_without_rewriting_the_registered_request() {
    let request = fixture();
    let before = serde_json::to_value(&request).unwrap();
    let build = "a".repeat(64);
    equivalent(&request)
        .validate_same_intent(&build, &request, &build)
        .unwrap();
    assert_eq!(
        request
            .validate_same_intent(&"b".repeat(64), &request, &build)
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        field(
            request
                .validate_same_intent(&build, &request, "invalid")
                .unwrap_err()
        ),
        "validation_build"
    );
    let mut invalid_original = request.clone();
    invalid_original.release.required_scenario_ids.clear();
    assert!(
        request
            .validate_same_intent(&build, &invalid_original, &build)
            .is_err()
    );
    assert_eq!(serde_json::to_value(request).unwrap(), before);
}

#[test]
fn parent_intent_cannot_alias_any_actual_research_or_comparison_child() {
    let request = fixture();
    let value = serde_json::to_value(&request).unwrap();
    for index in [0, 2, 4] {
        for kind in ["research", "comparison"] {
            let mut invalid = request.clone();
            invalid.intent_key = value["manifest"]["scenarios"][index]["evaluation"]["source"]
                [kind]["intent_key"]
                .as_str()
                .unwrap()
                .into();
            assert_eq!(
                field(invalid.validate().unwrap_err()),
                "validation_child_intents"
            );
        }
    }
    let mut boundary = request;
    boundary.intent_key = "x".repeat(128);
    boundary.validate().unwrap();
}

#[test]
fn actual_source_modes_and_microsecond_clocks_change_identity_but_never_grant_exposure_proof() {
    let request = fixture();
    let build = "a".repeat(64);
    let mut retro = request.clone();
    for (index, scenario) in retro.manifest.scenarios.iter_mut().enumerate() {
        match &mut scenario.evaluation {
            ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. } => {
                **source = original_comparison(index as u128 + 1)
            }
            _ => {}
        }
    }
    let identity = retro.content_hash(&build).unwrap();
    assert_ne!(identity, request.content_hash(&build).unwrap());
    let mut changed = retro.clone();
    if let ValidationScenarioKind::Main { source } = &mut changed.manifest.scenarios[0].evaluation
        && let ValidationSourceSelection::RetrospectiveReview { comparison } = source.as_mut()
    {
        comparison.read_as_of += Duration::microseconds(1);
    }
    assert_ne!(changed.content_hash(&build).unwrap(), identity);
    // All retained context fields belong to the original publication; shape is not physical proof.
    let mut value = serde_json::to_value(&retro).unwrap();
    value["manifest"]["scenarios"][0]["evaluation"]["source"]["comparison"]["view_hash"] =
        json!("1".repeat(64));
    assert_ne!(decoded(value).content_hash(&build).unwrap(), identity);
    let serialized = serde_json::to_value(retro.normalized().unwrap()).unwrap();
    assert!(serialized.get("preregistered").is_none());
    assert!(serialized.get("probability_release_status").is_none());
}

#[test]
fn full_byte_budget_includes_protocol_metadata_before_normalization_or_identity_copies() {
    let mut request = fixture();
    validate_release_binding(
        &request.release,
        &request.manifest,
        &request.hypotheses,
        &request.rules,
    )
    .unwrap();
    request.random_seed = "f".repeat(request.rules.maximum_request_bytes);
    assert_eq!(
        field(request.validate().unwrap_err()),
        "validation_protocol_bytes"
    );
    assert_eq!(
        request.normalized().unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        request.content_hash(&"a".repeat(64)).unwrap_err().code(),
        "capacity_exceeded"
    );
}
