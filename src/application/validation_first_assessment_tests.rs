use super::*;
use serde_json::json;

fn fact(kind: &str, stage: Option<&str>, overlap: usize, owner: bool) -> Value {
    json!({
        "evidence_hash":"a".repeat(64), "shared_observations":overlap,
        "original_stage":stage, "kind":kind,
        "used_at":if kind=="unknown_use" { Value::Null } else { json!("2026-01-01T00:00:00.000001Z") },
        "owner":if owner { json!({"identity":{"protocol_id":Uuid::from_u128(9),"protocol_hash":"b".repeat(64),"scope_hash":"c".repeat(64)},"child_job_id":Uuid::from_u128(10)}) } else { Value::Null },
    })
}

#[test]
fn original_scan_use_projection_preserves_kinds_stages_overlap_owner_and_microseconds() {
    for kind in [
        "visible_label",
        "model_fit",
        "parameter_selection",
        "published_result",
        "evaluation_reservation",
        "unknown_use",
    ] {
        for stage in [
            None,
            Some("train"),
            Some("tune"),
            Some("calibration"),
            Some("test"),
        ] {
            for overlap in [0, 1, 132] {
                let original = fact(kind, stage, overlap, kind != "unknown_use");
                let saved = original.clone();
                let projected = usage(&original, true).unwrap();
                assert_eq!(serde_json::to_value(projected).unwrap(), original);
                assert_eq!(saved, original);
            }
        }
    }
    for field in ["kind", "original_stage", "used_at", "shared_observations"] {
        let mut malformed = fact("model_fit", Some("train"), 1, true);
        malformed[field] = json!("invalid");
        assert!(usage(&malformed, true).is_err());
    }
}

#[test]
fn legacy_claims_preserve_original_coordinates_without_becoming_certified_uses() {
    for kind in [
        "visible_label",
        "model_fit",
        "parameter_selection",
        "published_result",
        "evaluation_reservation",
        "unknown_use",
    ] {
        let original = fact(kind, Some("calibration"), 17, true);
        let before = original.clone();
        let projected = usage(&original, false).unwrap();
        assert_eq!(projected.evidence_hash, "a".repeat(64));
        assert_eq!(projected.shared_observations, 17);
        assert_eq!(projected.original_stage, Some(ResearchStage::Calibration));
        assert_eq!(projected.kind, ValidationHoldoutUseKind::UnknownUse);
        assert!(projected.used_at.is_none());
        assert!(projected.owner.is_none());
        assert_eq!(original, before);
    }
}

#[test]
fn child_projection_preserves_original_absence_and_first_receipt_clock() {
    let mut relation = json!({"intent_key":"original-child","job_id":null,"registered_at":null,"first_result_at":null});
    assert!(
        child_registration(&relation, "original-child")
            .unwrap()
            .is_none()
    );
    relation["job_id"] = json!(Uuid::from_u128(20));
    relation["registered_at"] = json!("2026-01-01T00:00:00.000001Z");
    let absent = child_registration(&relation, "original-child")
        .unwrap()
        .unwrap();
    assert_eq!(absent.job_id, Uuid::from_u128(20));
    assert_eq!(
        absent.registered_at,
        time(&relation["registered_at"]).unwrap()
    );
    assert!(absent.first_result_at.is_none());
    relation["first_result_at"] = json!("2026-01-01T00:00:00.000002Z");
    let published = child_registration(&relation, "original-child")
        .unwrap()
        .unwrap();
    assert_eq!(
        published.first_result_at.unwrap() - published.registered_at,
        chrono::Duration::microseconds(1)
    );
    assert!(child_registration(&relation, "different-intent").is_err());
    relation["registered_at"] = Value::Null;
    assert!(child_registration(&relation, "original-child").is_err());
}

#[test]
fn original_child_diagnostics_preserve_all_issues_without_granting_execution_ownership() {
    for issue in [
        "not_registered",
        "build_mismatch",
        "request_mismatch",
        "source_mismatch",
        "original_research_mismatch",
        "before_child_reservation",
        "before_holdout_reservation",
        "holdout_not_reserved",
        "first_result_unavailable",
    ] {
        let original = json!({"protocol_id":Uuid::from_u128(1),"source_index":0,"kind":"research_comparison",
            "intent_key":"original","original_reserved_at":"2026-01-01T00:00:00Z","holdout_reserved_at":null,
            "job_id":Uuid::from_u128(2),"registered_at":"2026-01-01T00:00:01Z","first_result_at":null,
            "issues":[issue],"execution_ownership_attested":false});
        let out = child_diagnostic(&original).unwrap();
        assert_eq!(serde_json::to_value(&out).unwrap(), original);
        assert_eq!(
            out.conflicts_with_original(),
            matches!(
                issue,
                "build_mismatch"
                    | "request_mismatch"
                    | "source_mismatch"
                    | "original_research_mismatch"
            )
        );
    }
}
