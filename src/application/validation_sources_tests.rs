//! Synthetic request contracts only; actual source qualification belongs to repository tests.
use super::*;
use crate::domain::research_request::{ResearchComparison, ResearchResponse, tests::fixture};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

fn registered() -> ValidationSourceSelection {
    let research = fixture();
    let retry = research.retry.clone();
    ValidationSourceSelection::RegisteredRun {
        research: Box::new(research),
        research_build_fingerprint: "a".repeat(64),
        comparison: Box::new(ValidationComparisonTemplate {
            intent_key: "synthetic-validation-comparison".into(),
            score_threshold: ComparisonThreshold {
                comparison: ResearchComparison::Ge,
                threshold: "0.5000".into(),
            },
            outcome_event: None,
            rules: ComparisonRules::baseline(),
            retry,
        }),
        comparison_build_fingerprint: "b".repeat(64),
    }
}

fn retrospective() -> ValidationSourceSelection {
    let at: DateTime<Utc> = "2026-12-01T07:00:00Z".parse().unwrap();
    ValidationSourceSelection::RetrospectiveReview {
        comparison: ComparisonReadContext {
            job_id: Uuid::from_u128(1),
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

fn decode(value: Value) -> ValidationSourceSelection {
    serde_json::from_value(value).unwrap()
}

#[test]
fn source_modes_roundtrip_without_granting_qualification_or_changing_context() {
    for source in [registered(), retrospective()] {
        source.validate().unwrap();
        let encoded = serde_json::to_value(&source).unwrap();
        assert_eq!(decode(encoded), source);
        let normalized = source.normalized().unwrap();
        assert_eq!(normalized.normalized().unwrap(), normalized);
    }
    // These synthetic coordinates have no database publication. Validation only checks shape.
    let original = retrospective();
    assert_eq!(original.normalized().unwrap(), original);
    let mut equivalent_clock = serde_json::to_value(&original).unwrap();
    equivalent_clock["comparison"]["read_as_of"] = json!("2026-12-01T15:00:00.000000+08:00");
    assert_eq!(decode(equivalent_clock).normalized().unwrap(), original);
}

#[test]
fn normalization_preserves_exact_values_and_original_operational_selections() {
    let source = registered();
    let original = serde_json::to_value(&source).unwrap();
    let mut equivalent = original.clone();
    equivalent["research"]["target"]["response"]["threshold"] = json!("0.01");
    equivalent["comparison"]["score_threshold"]["threshold"] = json!("0.5");
    let normalized = source.normalized().unwrap();
    assert_eq!(decode(equivalent).normalized().unwrap(), normalized);
    assert_eq!(serde_json::to_value(&source).unwrap(), original);

    for (path, value) in [
        (
            "/comparison/score_threshold/threshold",
            json!("0.5000000000000000000000000001"),
        ),
        (
            "/research/target/response/threshold",
            json!("0.0100000000000000000000000001"),
        ),
        (
            "/comparison/intent_key",
            json!("another-reserved-comparison"),
        ),
        ("/research/intent_key", json!("another-reserved-research")),
        ("/comparison/retry/max_attempts", json!(4)),
        ("/research/retry/max_attempts", json!(4)),
        ("/research_build_fingerprint", json!("1".repeat(64))),
        ("/comparison_build_fingerprint", json!("2".repeat(64))),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert_ne!(decode(changed).normalized().unwrap(), normalized, "{path}");
    }
}

#[test]
fn source_declarations_reject_mode_mixing_missing_inputs_and_self_reported_eligibility() {
    for source in [registered(), retrospective()] {
        let original = serde_json::to_value(source).unwrap();
        for key in original.as_object().unwrap().keys() {
            let mut missing = original.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(
                serde_json::from_value::<ValidationSourceSelection>(missing).is_err(),
                "{key}"
            );
        }
        for path in ["", "/comparison"] {
            for field in [
                "supported",
                "verified",
                "research_valid",
                "test_unexposed",
                "registered_at",
            ] {
                // The existing context already has a registration clock; it is validated, not overridden.
                if original.pointer(path).unwrap().get(field).is_some() {
                    continue;
                }
                let mut changed = original.clone();
                changed
                    .pointer_mut(path)
                    .unwrap()
                    .as_object_mut()
                    .unwrap()
                    .insert(field.into(), json!(true));
                assert!(
                    serde_json::from_value::<ValidationSourceSelection>(changed).is_err(),
                    "{path}/{field}"
                );
            }
        }
        let mut invalid_mode = original;
        invalid_mode["mode"] = json!("verified_run");
        assert!(serde_json::from_value::<ValidationSourceSelection>(invalid_mode).is_err());
    }
    let original = serde_json::to_value(registered()).unwrap();
    for field in ["intent_key", "score_threshold", "rules", "retry"] {
        let mut missing = original.clone();
        missing["comparison"].as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<ValidationSourceSelection>(missing).is_err(),
            "{field}"
        );
    }
    let mut changed = original.clone();
    changed["mode"] = json!("retrospective_review");
    assert!(serde_json::from_value::<ValidationSourceSelection>(changed).is_err());
    let mut changed = serde_json::to_value(retrospective()).unwrap();
    changed["research"] = original["research"].clone();
    assert!(serde_json::from_value::<ValidationSourceSelection>(changed).is_err());
}

#[test]
fn registered_sources_reuse_original_target_rules_and_validate_child_reservations() {
    let original = serde_json::to_value(registered()).unwrap();
    for (path, value) in [
        ("/research/histories/0/parent_id", json!(Uuid::nil())),
        ("/research_build_fingerprint", json!("missing")),
        ("/comparison_build_fingerprint", json!("A".repeat(64))),
        (
            "/comparison/intent_key",
            original["research"]["intent_key"].clone(),
        ),
        ("/comparison/intent_key", json!(" ")),
        ("/comparison/intent_key", json!("x".repeat(129))),
        ("/comparison/retry/max_attempts", json!(11)),
        ("/comparison/rules/maximum_samples", json!(1)),
        (
            "/comparison/score_threshold/threshold",
            json!("0.00000000000000000000000000001"),
        ),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(decode(changed).normalized().is_err(), "{path}");
    }
    let mut source = registered();
    let ValidationSourceSelection::RegisteredRun {
        research,
        comparison,
        ..
    } = &mut source
    else {
        unreachable!()
    };
    comparison.outcome_event = Some(ComparisonThreshold {
        comparison: ResearchComparison::Lt,
        threshold: "-0.0200".into(),
    });
    assert!(comparison.validate(&research.target).is_err()); // Original binary event cannot be replaced.
    research.target.response = ResearchResponse::Continuous {};
    source.validate().unwrap();
    let normalized = serde_json::to_value(source.normalized().unwrap()).unwrap();
    assert_eq!(
        normalized["comparison"]["outcome_event"]["threshold"],
        "-0.02"
    );
    assert_eq!(
        normalized["comparison"]["outcome_event"]["comparison"],
        "lt"
    );
}

#[test]
fn retrospective_sources_require_nonempty_fixed_context_and_preserve_microseconds() {
    let original = serde_json::to_value(retrospective()).unwrap();
    for (path, value) in [
        ("/comparison/through_units", json!(0)),
        ("/comparison/through_units", json!(1025)),
        ("/comparison/job_id", json!(Uuid::nil())),
        ("/comparison/view_hash", json!("unsealed")),
        (
            "/comparison/registered_at",
            json!("2026-12-01T07:00:00.000001Z"),
        ),
        (
            "/comparison/read_as_of",
            json!("2026-12-01T07:00:00.000000001Z"),
        ),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(decode(changed).normalized().is_err(), "{path}");
    }
    let mut later = original.clone();
    later["comparison"]["read_as_of"] = json!("2026-12-01T07:00:00.000001Z");
    assert_ne!(decode(later).normalized().unwrap(), decode(original));
}

#[test]
fn oversized_source_is_rejected_before_normalization_or_nested_identity_allocation() {
    let mut source = registered();
    let ValidationSourceSelection::RegisteredRun { comparison, .. } = &mut source else {
        unreachable!()
    };
    comparison.score_threshold.threshold =
        "0".repeat(ValidationRules::baseline().maximum_request_bytes);
    let error = source.normalized().unwrap_err();
    assert_eq!(error.code(), "capacity_exceeded");
    assert!(error.to_string().contains("validation_source_bytes"));
}
