//! Disposable synthetic M0–M3 source graphs, verified through the actual PostgreSQL adapter.
use super::{
    research_members::{Selection, fixture},
    *,
};
use dx::{
    application::research_inputs::ResearchSourceRepository,
    domain::research_capabilities::ResearchCapabilityEvidence,
};
use std::time::Duration;

#[sqlx::test(migrations = "./migrations")]
async fn research_member_evidence_proves_original_core_and_parent_in_one_readonly_connection(
    pool: PgPool,
) {
    let (store, request) = fixture(&pool, Selection::CorePredecessor, false).await;
    let original = store.research_member_inventory(&request, 0).await.unwrap();
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(single.clone());
    let result = reader.research_member_evidence(&request, 0).await.unwrap();
    assert_eq!(result.inventory_hash, original.content_hash);
    assert_eq!(result.proofs.len(), 2);
    assert_eq!(result.counts.selected_runs, 1);
    assert_eq!(result.counts.selected_pool_rows, 1);
    assert_eq!(result.counts.confirmed_members, 1);
    assert_eq!(result.counts.complete_confirmed_members, Some(1));
    assert_eq!(result.counts.complete_response_trials, 0);
    assert!(matches!(
        result.capability,
        ResearchCapabilityEvidence::Available { .. }
    ));
    let child = result
        .proofs
        .iter()
        .find(|p| result.selected_runs.contains(&p.run_id))
        .unwrap();
    let parent = result
        .proofs
        .iter()
        .find(|p| p.run_id != child.run_id)
        .unwrap();
    assert_eq!(
        child.previous_proof_hash.as_ref(),
        Some(&parent.content_hash)
    );
    assert!(
        child.members[0]
            .confirmations
            .iter()
            .any(|p| p.origin_run_id == parent.run_id && p.independent)
    );
    sqlx::query("DROP TABLE stock_daily")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        result.content_hash,
        reader
            .research_member_evidence(&request, 0)
            .await
            .unwrap()
            .content_hash
    );
    assert_eq!(
        original.content_hash,
        store
            .research_member_inventory(&request, 0)
            .await
            .unwrap()
            .content_hash
    );
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_evidence_no_selection_has_no_zero_pass_claim(pool: PgPool) {
    let (store, request) = fixture(&pool, Selection::None, false).await;
    let result = store.research_member_evidence(&request, 0).await.unwrap();
    assert!(result.proofs.is_empty());
    assert_eq!(result.counts.selected_runs, 0);
    assert_eq!(result.counts.complete_confirmed_members, None);
    assert_eq!(result.latest_received_at, None);
    assert!(
        matches!(result.capability,ResearchCapabilityEvidence::Missing{ref reason} if reason=="no_selected_member_validation_runs")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_evidence_explicit_empty_pool_is_distinct_from_no_selection(pool: PgPool) {
    let (store, request) = fixture(&pool, Selection::Unmapped, false).await;
    let result = store.research_member_evidence(&request, 0).await.unwrap();
    assert_eq!(result.proofs.len(), 1);
    assert_eq!(result.counts.selected_runs, 1);
    assert_eq!(result.counts.selected_pool_rows, 0);
    assert_eq!(result.counts.complete_confirmed_members, None);
    assert!(result.latest_received_at.is_some());
    assert!(
        matches!(result.capability,ResearchCapabilityEvidence::Missing{ref reason} if reason=="selected_member_runs_have_no_candidate_securities")
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_evidence_group_discovery_keeps_complete_unknown_denominator(pool: PgPool) {
    let (store, request) = fixture(&pool, Selection::Group, true).await;
    let result = store.research_member_evidence(&request, 0).await.unwrap();
    assert!(result.counts.selected_pool_rows > 128);
    assert_eq!(
        result.counts.unknown_members,
        result.counts.selected_pool_rows
    );
    assert_eq!(result.counts.complete_response_trials, 0);
    assert_eq!(result.counts.complete_confirmed_members, None);
    assert!(matches!(
        result.capability,
        ResearchCapabilityEvidence::Missing { .. }
    ));
    assert!(
        result.proofs[0]
            .members
            .iter()
            .all(|r| r.independently_confirmed.is_none())
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_evidence_keeps_original_build_in_rule_and_ancestry_verification(
    pool: PgPool,
) {
    let (store, request) = fixture(&pool, Selection::OlderBuild, false).await;
    let inventory = store.research_member_inventory(&request, 0).await.unwrap();
    assert_ne!(inventory.runs[0].build_fingerprint, dx::BUILD_FINGERPRINT);
    let result = store.research_member_evidence(&request, 0).await.unwrap();
    assert_eq!(
        result.proofs[0].original_run_hash,
        inventory.runs[0].run.prepared_hash
    );
    assert!(matches!(
        result.capability,
        ResearchCapabilityEvidence::Missing { .. }
    ));
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_evidence_missing_market_does_not_invent_a_response_trial(pool: PgPool) {
    let (store, request) = fixture(&pool, Selection::MissingSecurity, false).await;
    let market = store
        .research_member_market_inputs(&request, 0)
        .await
        .unwrap();
    assert!(
        market
            .reports
            .iter()
            .all(|r| r.missing_securities == vec!["000999.SZ"])
    );
    let result = store.research_member_evidence(&request, 0).await.unwrap();
    assert_eq!(result.counts.selected_pool_rows, 1);
    assert_eq!(result.counts.complete_response_trials, 0);
    assert!(
        result.proofs[0].members[0]
            .independent_response_passed
            .is_none()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_evidence_partial_facts_preserve_unknown_members_in_the_denominator(
    pool: PgPool,
) {
    let (store, request) = fixture(&pool, Selection::PartialCore, false).await;
    let result = store.research_member_evidence(&request, 0).await.unwrap();
    assert_eq!(result.counts.selected_pool_rows, 2);
    assert_eq!(result.counts.confirmed_members, 1);
    assert_eq!(result.counts.unknown_members, 1);
    assert_eq!(result.counts.complete_confirmed_members, None);
    assert_eq!(result.counts.complete_response_trials, 0);
    assert!(
        result
            .limitations
            .iter()
            .any(|l| l.contains("unknown=1;denominator=2"))
    );
    assert!(matches!(
        result.capability,
        ResearchCapabilityEvidence::Available { .. }
    ));
}
