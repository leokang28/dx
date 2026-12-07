//! Source-qualified continuous measurements can exist while the original state is insufficient.
use super::*;
use dx::{
    application::{
        research_inputs::ResearchSourceRepository, research_state_evidence::derive_state_evidence,
    },
    domain::{research_capabilities::ResearchCapabilityEvidence, state_rules::StateMetric},
};

#[sqlx::test(migrations = "./migrations")]
async fn research_state_evidence_retains_partial_quantitative_sources_without_promoting_state(
    pool: PgPool,
) {
    let (store, req) = super::research_state_market::with_prior(&pool, false).await;
    let original = store.research_state_member_inputs(&req, 0).await.unwrap();
    let evidence = store.research_state_evidence(&req, 0).await.unwrap();
    assert_eq!(evidence.state_input_hash, original.content_hash);
    assert!(matches!(
        evidence.capability,
        ResearchCapabilityEvidence::Available { .. }
    ));
    assert!(evidence.counts.runs_with_qualified_fixed_metrics > 0);
    assert_eq!(evidence.counts.frozen_member_records, 1);
    assert_eq!(evidence.counts.qualified_state_labels, 0);
    let proof = evidence
        .runs
        .iter()
        .find(|r| r.frozen_denominator == 1)
        .unwrap();
    assert!(proof.fixed_pool_qualified);
    assert!(!proof.qualified_metrics.is_empty());
    assert!(
        !proof
            .qualified_metrics
            .contains(&StateMetric::IndependentEvidence)
    );
    assert!(!proof.qualified_metrics.contains(&StateMetric::Candidate));
    assert!(
        proof
            .limitations
            .iter()
            .any(|s| s == "registered_minimum_state_pool_not_met")
    );
    let mut allowance = req.rules.maximum_frozen_bytes;
    let cancelled = derive_state_evidence(
        &original,
        evidence.receipts.clone(),
        proof.as_of,
        &req.rules,
        &mut allowance,
        || true,
    )
    .unwrap_err();
    assert_eq!(cancelled.code, "cancelled");
    let mut exhausted_allowance = 0;
    let exhausted = derive_state_evidence(
        &original,
        evidence.receipts.clone(),
        proof.as_of,
        &req.rules,
        &mut exhausted_allowance,
        || false,
    )
    .unwrap_err();
    assert_eq!(exhausted.code, "capacity_exceeded");
    assert!(
        proof
            .limitations
            .iter()
            .any(|s| s == "original_state_evidence_insufficient")
    );
    assert_eq!(
        evidence.content_hash,
        store
            .research_state_evidence(&req, 0)
            .await
            .unwrap()
            .content_hash
    );
    assert_eq!(
        original.content_hash,
        store
            .research_state_member_inputs(&req, 0)
            .await
            .unwrap()
            .content_hash
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_evidence_checks_independence_during_the_full_window_not_only_at_freeze(
    pool: PgPool,
) {
    let (store, req) = tokio::spawn(async move {
        super::research_member_response::state_response_window_fixture(&pool, true, true).await
    })
    .await
    .unwrap();
    let first = store.research_state_evidence(&req, 0).await.unwrap();
    assert!(matches!(
        first.capability,
        ResearchCapabilityEvidence::Available { .. }
    ));
    let original = store.research_state_member_inputs(&req, 1).await.unwrap();
    let window = original
        .windows
        .iter()
        .find(|w| w.frozen.members.len() == 4 && w.days.len() == 2)
        .unwrap_or_else(|| {
            panic!(
                "expected original two-day window: {:?}",
                original
                    .windows
                    .iter()
                    .map(|w| (
                        w.state_run_id,
                        w.frozen.as_of,
                        w.frozen.members.len(),
                        w.frozen
                            .members
                            .iter()
                            .filter(|m| m.independence_proven)
                            .count(),
                        w.days.len()
                    ))
                    .collect::<Vec<_>>()
            )
        });
    assert!(window.frozen.members.iter().all(|m| m.independence_proven));
    assert_eq!(window.days.len(), 2);
    let final_day = store.research_state_evidence(&req, 1).await.unwrap();
    assert_eq!(final_day.state_input_hash, original.content_hash);
    assert!(matches!(
        final_day.capability,
        ResearchCapabilityEvidence::Missing { .. }
    ));
    let proof = final_day
        .runs
        .iter()
        .find(|r| r.run_id == window.state_run_id)
        .unwrap();
    assert_eq!(proof.frozen_denominator, 4);
    assert_eq!(proof.independent_members_at_freeze, 4);
    assert!(!proof.fixed_pool_qualified);
    assert!(!proof.state_label_qualified);
    assert!(proof.qualified_metrics.is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_evidence_qualifies_a_complete_independent_pool_without_claiming_prediction(
    pool: PgPool,
) {
    use dx::domain::{state_rules::ThemeState, state_tracking::StateStatus};
    let (store, req) = tokio::spawn(async move {
        super::research_member_response::state_independent_label_fixture(&pool).await
    })
    .await
    .unwrap();
    let original = store.research_state_member_inputs(&req, 0).await.unwrap();
    let evidence = store.research_state_evidence(&req, 0).await.unwrap();
    assert_eq!(evidence.state_input_hash, original.content_hash);
    let proof = evidence
        .runs
        .iter()
        .find(|r| r.frozen_denominator == 4)
        .unwrap();
    assert!(proof.fixed_pool_qualified, "{proof:?}");
    assert_eq!(proof.independent_members_at_freeze, 4);
    assert_eq!(proof.original_state, ThemeState::Emerging, "{proof:?}");
    assert_eq!(proof.original_status, StateStatus::Supported);
    assert!(proof.state_label_qualified, "{proof:?}");
    assert_eq!(evidence.counts.qualified_state_labels, 1);
    assert!(matches!(
        evidence.capability,
        ResearchCapabilityEvidence::Available { .. }
    ));
    assert!(proof.qualified_metrics.contains(&StateMetric::Breadth));
    // The actual source intentionally includes a rejected news article. Complete Core
    // confirmations do not turn incomplete discovery coverage into a known zero count.
    assert_eq!(
        proof.unavailable_metrics.get(&StateMetric::NewConfirmed),
        Some(&dx::domain::state_features::MetricStatus::Unknown)
    );
    assert!(!proof.qualified_metrics.contains(&StateMetric::NewConfirmed));
    assert!(
        evidence
            .limitations
            .iter()
            .any(|l| l == "registered_state_rules_have_no_predictive_validation")
    );
    let recorded = original
        .inventory
        .runs
        .iter()
        .find(|r| r.id == proof.run_id)
        .unwrap();
    assert_eq!(proof.result_hash, recorded.result.content_hash);
    assert_eq!(
        proof.snapshot_hash,
        recorded.result.snapshots.last().unwrap().content_hash
    );
    assert_eq!(
        evidence.content_hash,
        store
            .research_state_evidence(&req, 0)
            .await
            .unwrap()
            .content_hash
    );
}
