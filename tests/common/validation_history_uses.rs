//! Reuse the already-read actual history; no additional upstream registrations or SQLx test.
use chrono::{DateTime, Utc};
use dx::{
    application::{
        validation_comparison_uses::prepare_validation_comparison_uses,
        validation_history_uses::prepare_validation_history_uses,
        validation_research_uses::prepare_validation_research_uses,
        validation_source_history::ValidationSourceHistory,
    },
    domain::{validation_holdout::ValidationHoldoutUseKind, validation_rules::ValidationRules},
};
use sqlx::PgPool;

pub(super) async fn assert_projection(pool: &PgPool, original: &ValidationSourceHistory) {
    crate::validation_history_children::assert_projection(pool, original, None).await;
    let before = serde_json::to_value(original).unwrap();
    let result =
        prepare_validation_history_uses(original, 0, original.reference_visits(), &|| Ok(()))
            .unwrap();
    crate::validation_history_gaps::assert_projection(&result);
    assert!(std::ptr::eq(result.original(), original));
    assert!(std::ptr::eq(
        result.research().original(),
        original.research()
    ));
    assert!(std::ptr::eq(
        result.comparisons().original(),
        original.comparisons()
    ));
    let independent_research = prepare_validation_research_uses(
        original.research(),
        0,
        original.reference_visits(),
        &|| Ok(()),
    )
    .unwrap();
    let independent_comparison = prepare_validation_comparison_uses(
        original.comparisons(),
        0,
        original.reference_visits(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(result.research().uses()).unwrap(),
        serde_json::to_value(independent_research.uses()).unwrap()
    );
    assert_eq!(
        serde_json::to_value(result.comparisons().uses()).unwrap(),
        serde_json::to_value(independent_comparison.uses()).unwrap()
    );
    assert_eq!(
        result.source_counts(),
        &[
            original.research().sources().len(),
            original.comparisons().sources().len(),
            original.reservations().reservations().len()
        ]
    );
    assert_eq!(
        result.use_counts(),
        &[
            independent_research.uses().len(),
            independent_comparison.uses().len(),
            original.reservations().reservations().len()
        ]
    );
    for (index, (usage, old)) in result
        .reservations()
        .iter()
        .zip(original.reservations().reservations())
        .enumerate()
    {
        assert!(std::ptr::eq(usage.original(), old));
        assert!(std::ptr::eq(usage.overlap(), old.overlap()));
        assert_eq!(usage.source_index(), index);
        assert_eq!(usage.job_id(), old.job_id());
        let (at, protocol, scope, ledger): (DateTime<Utc>, String, String, serde_json::Value) = sqlx::query_as("SELECT reserved_at,protocol_hash,scope_hash,content FROM validation_holdout_start WHERE job_id=$1")
            .bind(old.job_id()).fetch_one(pool).await.unwrap();
        let facts = usage.facts();
        assert_eq!(facts.used_at, Some(at));
        assert_eq!(facts.kind, ValidationHoldoutUseKind::EvaluationReservation);
        assert_eq!(facts.shared_observations, old.overlap().shared.len());
        assert_eq!(facts.original_stage, None);
        let owner = facts.owner.as_ref().unwrap();
        assert_eq!(owner.identity.protocol_id, old.job_id());
        assert_eq!(owner.identity.protocol_hash, protocol);
        assert_eq!(owner.identity.scope_hash, scope);
        assert_eq!(owner.child_job_id, None);
        // The old full claims and unknown reasons are kept, not copied into current confirmed uses.
        assert_eq!(usage.original().recorded_ledger().content(), &ledger);
        assert!(!ledger["incomplete_reasons"].as_array().unwrap().is_empty());
    }
    assert_eq!(result.source_bytes_used(), original.source_bytes_used());
    assert!(result.retained_bytes() > original.retained_bytes());
    let increment = result.reference_visits() - original.reference_visits();
    assert!(increment > 0);
    let rules = ValidationRules::baseline();
    let exact =
        prepare_validation_history_uses(original, 0, rules.maximum_visits - increment, &|| Ok(()))
            .unwrap();
    assert_eq!(exact.reference_visits(), rules.maximum_visits);
    assert_eq!(
        serde_json::to_value(&exact).unwrap(),
        serde_json::to_value(&result).unwrap()
    );
    assert_eq!(
        prepare_validation_history_uses(original, 0, rules.maximum_visits - increment + 1, &|| Ok(
            ()
        ))
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        prepare_validation_history_uses(
            original,
            rules.maximum_frozen_bytes - original.retained_bytes(),
            original.reference_visits(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(serde_json::to_value(original).unwrap(), before);
    println!(
        "unified actual uses: {:?} research/comparison/reservation sources, {:?} complete use records; original bodies/old claims and exact cumulative budgets preserved",
        result.source_counts(),
        result.use_counts()
    );
}
