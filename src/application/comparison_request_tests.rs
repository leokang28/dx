//! Synthetic shape contracts only. Actual sealed-source qualification has PostgreSQL tests.
use super::*;
use crate::domain::{research_request::ResearchComparison, research_rules::ResearchRules};
use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

fn fixture() -> ComparisonRequest {
    let at: DateTime<Utc> = "2026-11-26T00:00:00Z".parse().unwrap();
    ComparisonRequest {
        intent_key: "synthetic-comparison".into(),
        original: ResearchReadContext {
            job_id: Uuid::from_u128(1),
            read_as_of: at,
            registered_at: at - Duration::seconds(5),
            build_fingerprint: "a".repeat(64),
            business_hash: "b".repeat(64),
            preparation_hash: "c".repeat(64),
            source_index_hash: "d".repeat(64),
            rule_version: ResearchRules::baseline().version,
            rule_hash: ResearchRules::baseline().content_hash().unwrap(),
            target_hash: "e".repeat(64),
            partitions_hash: "f".repeat(64),
            through_batches: 1,
            result_hash: Some("1".repeat(64)),
            view_hash: "2".repeat(64),
        },
        score_threshold: ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: "0.5000".into(),
        },
        outcome_event: None,
        rules: ComparisonRules::baseline(),
        retry: retry(),
    }
}

#[test]
fn comparison_request_cannot_override_original_target_track_seed_or_partitions() {
    let mut request = fixture();
    request.outcome_event = Some(request.score_threshold.clone());
    let original = serde_json::to_value(request).unwrap();
    for field in ["original", "score_threshold", "intent_key"] {
        let mut missing = original.clone();
        missing.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<ComparisonRequest>(missing).is_err());
    }
    for path in [
        "",
        "/original",
        "/score_threshold",
        "/outcome_event",
        "/rules",
        "/retry",
    ] {
        let mut changed = original.clone();
        changed
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("override".into(), serde_json::json!(true));
        assert!(
            serde_json::from_value::<ComparisonRequest>(changed).is_err(),
            "{path}"
        );
    }
    for field in [
        "track",
        "target",
        "partitions",
        "random_seed",
        "selected_models",
    ] {
        let mut changed = original.clone();
        changed[field] = serde_json::json!("override");
        assert!(
            serde_json::from_value::<ComparisonRequest>(changed).is_err(),
            "{field}"
        );
    }
    let mut defaults = original;
    for field in ["rules", "retry", "outcome_event"] {
        defaults.as_object_mut().unwrap().remove(field);
    }
    let restored: ComparisonRequest = serde_json::from_value(defaults).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored.rules, ComparisonRules::baseline());
    assert_eq!(restored.retry, retry());
    assert!(restored.outcome_event.is_none());
}

#[test]
fn comparison_request_requires_result_identity_but_accepts_zero_batch_shape() {
    let mut request = fixture();
    request.validate().unwrap();
    request.original.through_batches = 0;
    request.validate().unwrap(); // Empty complete results are checked against the actual view later.
    request.original.result_hash = None;
    assert_eq!(request.validate().unwrap_err().code(), "context_conflict");
    for change in 0..6 {
        let mut request = fixture();
        match change {
            0 => request.original.through_batches = 513,
            1 => request.original.job_id = Uuid::nil(),
            2 => {
                request.original.registered_at =
                    request.original.read_as_of + Duration::microseconds(1)
            }
            3 => request.original.read_as_of += Duration::nanoseconds(1),
            4 => request.original.result_hash = Some("unsealed".into()),
            _ => request.original.preparation_hash.clear(),
        }
        assert!(request.validate().is_err(), "{change}");
    }
}

#[test]
fn comparison_request_checks_bytes_before_cloning_and_never_normalizes_overflow_away() {
    let mut request = fixture();
    request.intent_key = "x".repeat(request.rules.maximum_request_bytes);
    assert_eq!(
        request.business_hash(&"3".repeat(64)).unwrap_err().code(),
        "capacity_exceeded"
    );
    for intent in ["".to_string(), " ".into(), "x".repeat(129)] {
        let mut request = fixture();
        request.intent_key = intent;
        assert!(request.validate().is_err());
    }
    let mut request = fixture();
    request.score_threshold.threshold = "0.00000000000000000000000000001".into();
    assert!(request.normalized().is_err());
    request = fixture();
    request.retry.max_attempts = 11;
    assert!(request.validate().is_err());
}

#[test]
fn comparison_identity_excludes_transport_retry_and_preserves_exact_threshold_meaning() {
    let request = fixture();
    let build = "3".repeat(64);
    let original = request.business_hash(&build).unwrap();
    let mut same = request.clone();
    same.intent_key = "a-retry".into();
    same.retry.max_attempts = 4;
    same.score_threshold.threshold = "0.5".into();
    assert_eq!(same.business_hash(&build).unwrap(), original);
    assert_eq!(same.normalized().unwrap().original, request.original);
    assert_eq!(request.score_threshold.threshold, "0.5000");
    for change in 0..7 {
        let mut changed = request.clone();
        match change {
            0 => changed.score_threshold.threshold = "0.5000000000000000000000000001".into(),
            1 => changed.score_threshold.comparison = ResearchComparison::Gt,
            2 => changed.outcome_event = Some(changed.score_threshold.clone()),
            3 => changed.original.read_as_of += Duration::microseconds(1),
            4 => changed.original.result_hash = Some("4".repeat(64)),
            5 => changed.original.target_hash = "4".repeat(64),
            _ => changed.original.build_fingerprint = "4".repeat(64),
        }
        assert_ne!(changed.business_hash(&build).unwrap(), original, "{change}");
    }
    assert_ne!(request.business_hash(&"4".repeat(64)).unwrap(), original);
    assert!(request.business_hash("unknown-build").is_err());
}

#[test]
fn comparison_v2_shared_budget_keeps_explicit_old_requests_out_of_new_execution() {
    let current = fixture();
    let mut legacy = serde_json::to_value(&current).unwrap();
    legacy["rules"]["version"] = serde_json::json!("m4-baseline-comparison-v1");
    legacy["rules"]
        .as_object_mut()
        .unwrap()
        .remove("maximum_feature_columns");
    let original_json = legacy.clone();
    let decoded: ComparisonRequest = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(decoded.rules.version, "m4-baseline-comparison-v1");
    assert_eq!(decoded.rules.maximum_features, 48);
    assert_eq!(decoded.rules.maximum_feature_columns, 48);
    assert_eq!(decoded.original, current.original);
    assert_eq!(decoded.validate().unwrap_err().code(), "version_mismatch");
    assert_eq!(decoded.normalized().unwrap_err().code(), "version_mismatch");
    assert_eq!(
        decoded.business_hash(&"3".repeat(64)).unwrap_err().code(),
        "version_mismatch"
    );
    assert_eq!(
        legacy, original_json,
        "parsing cannot overwrite the original v1 document"
    );
    legacy["rules"]["maximum_feature_columns"] = serde_json::json!(64);
    let still_legacy: ComparisonRequest = serde_json::from_value(legacy).unwrap();
    assert_eq!(
        still_legacy.validate().unwrap_err().code(),
        "version_mismatch"
    );
    current.validate().unwrap();
    assert_eq!(current.rules.version, "m4-baseline-comparison-v2");
    let new_hash = current.business_hash(&"3".repeat(64)).unwrap();
    // Reconstruct the old raw business identity without calling today's execution validator.
    let old_hash = content_hash(&(
        "comparison-request-v1",
        &decoded.original,
        decoded.score_threshold.normalized().unwrap(),
        &decoded.outcome_event,
        &original_json["rules"],
        "3".repeat(64),
    ))
    .unwrap();
    assert_ne!(new_hash, old_hash);
}

#[test]
fn comparison_v2_missing_explicit_policy_cannot_silently_get_the_new_allowance() {
    let mut json = serde_json::to_value(fixture()).unwrap();
    json["rules"]
        .as_object_mut()
        .unwrap()
        .remove("maximum_feature_columns");
    let incomplete: ComparisonRequest = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(incomplete.rules.maximum_feature_columns, 48);
    assert!(incomplete.validate().is_err());
    assert!(incomplete.business_hash(&"3".repeat(64)).is_err());
    json.as_object_mut().unwrap().remove("rules");
    let current: ComparisonRequest = serde_json::from_value(json).unwrap();
    assert_eq!(current.rules.maximum_feature_columns, 64);
    current.validate().unwrap();
}
