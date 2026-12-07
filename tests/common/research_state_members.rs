//! Complete state membership from actual SQL products of explicitly synthetic fixtures.
use super::{
    research_sources::{domain, drive_to, request, setup, view},
    *,
};
use dx::{
    application::{
        research_inputs::ResearchSourceRepository,
        research_state_episodes::verify_episode_projection,
        research_state_members::verify_state_membership,
    },
    domain::{
        member_reference::ReferenceKind, research_capabilities::ResearchCapabilityEvidence,
        research_state_calculation::verify_recorded_state,
    },
};
use std::collections::BTreeMap;

fn verify_calculations(value: &dx::application::research_state_members::ResearchStateMemberInputs) {
    for run in &value.inventory.runs {
        verify_recorded_state(
            &run.input.input,
            &run.request.rules,
            run.input.previous.as_ref(),
            &run.result,
            || false,
        )
        .unwrap();
    }
}

fn no_state_capability(value: &dx::application::research_state_evidence::ResearchStateEvidence) {
    assert!(matches!(
        value.capability,
        ResearchCapabilityEvidence::Missing { .. }
    ));
    assert_eq!(value.counts.runs_with_qualified_fixed_metrics, 0);
    assert_eq!(value.counts.qualified_state_labels, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_members_empty_selection_preserves_sources_and_repeats_readonly(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let market = store.research_state_market_inputs(&req, 1).await.unwrap();
    let episodes = store.research_state_episode_inputs(&req, 1).await.unwrap();
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(single.clone());
    let result = reader.research_state_member_inputs(&req, 1).await.unwrap();
    verify_calculations(&result);
    let evidence = reader.research_state_evidence(&req, 1).await.unwrap();
    no_state_capability(&evidence);
    assert_eq!(evidence.state_input_hash, result.content_hash);
    assert_eq!(
        evidence.counts.selected_runs,
        result.inventory.selected.len()
    );
    assert!(evidence.counts.unknown_metric_cells > 0);
    assert!(evidence.latest_received_at.unwrap() > history.sources[1].as_of);
    assert_eq!(result.inventory.content_hash, market.inventory.content_hash);
    assert_eq!(
        result.inventory.content_hash,
        episodes.inventory.content_hash
    );
    assert_eq!(
        result.state_market_material_hash,
        content_hash(&market.reports).unwrap()
    );
    assert_eq!(
        result.episode_material_hash,
        content_hash(&episodes.episodes).unwrap()
    );
    assert!(result.selected_member_runs.is_empty() && result.proofs.is_empty());
    assert_eq!(result.latest_member_received_at, None);
    assert_eq!(result.windows.len(), result.inventory.runs.len());
    assert!(!result.windows.is_empty());
    assert!(
        result
            .windows
            .iter()
            .all(|w| w.frozen.members.is_empty() && w.days.iter().all(|d| d.members.is_empty()))
    );
    assert!(
        result
            .inventory
            .runs
            .iter()
            .flat_map(|r| &r.input.input.days)
            .any(|d| !d.discovery.is_empty())
    );
    assert!(
        serde_json::to_value(&result)
            .unwrap()
            .get("capability")
            .is_none()
    );
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&reader.research_state_member_inputs(&req, 1).await.unwrap()).unwrap()
    );
    assert_eq!(
        serde_json::to_vec(&evidence).unwrap(),
        serde_json::to_vec(&reader.research_state_evidence(&req, 1).await.unwrap()).unwrap()
    );
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_members_current_core_never_backfills_frozen_pool(pool: PgPool) {
    let (store, req) = tokio::spawn(async move {
        super::research_members::fixture(
            &pool,
            super::research_members::Selection::MissingSecurity,
            false,
        )
        .await
    })
    .await
    .unwrap();
    let value = store.research_state_member_inputs(&req, 0).await.unwrap();
    verify_calculations(&value);
    no_state_capability(&store.research_state_evidence(&req, 0).await.unwrap());
    let window = value
        .windows
        .iter()
        .find(|w| !w.days[0].members.is_empty())
        .unwrap();
    assert!(window.frozen.members.is_empty());
    assert_eq!(window.days[0].members.len(), 1);
    let member = &window.days[0].members[0];
    assert_eq!(member.security_id, "000999.SZ");
    assert!(member.independence_proven);
    assert_eq!(
        member.active_confirmation_hashes,
        member.independent_confirmation_hashes
    );
    assert!(value.latest_member_received_at.unwrap() > window.days[0].as_of);
    let run = value
        .inventory
        .runs
        .iter()
        .find(|r| r.id == window.state_run_id)
        .unwrap();
    assert_eq!(
        run.result.snapshots[0].frame.diffusion.frozen_denominator,
        0
    );
    let reports: BTreeMap<_, _> = store
        .research_state_market_inputs(&req, 0)
        .await
        .unwrap()
        .reports
        .into_iter()
        .map(|r| (r.report.id, r))
        .collect();
    let episodes: BTreeMap<_, _> = store
        .research_state_episode_inputs(&req, 0)
        .await
        .unwrap()
        .episodes
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let members: BTreeMap<_, _> = store
        .research_member_inventory(&req, 0)
        .await
        .unwrap()
        .runs
        .into_iter()
        .map(|r| (r.run.id, r))
        .collect();
    let proofs = value
        .proofs
        .iter()
        .cloned()
        .map(|p| (p.run_id, p))
        .collect();
    let origins = verify_episode_projection(run, &episodes).unwrap();
    verify_state_membership(run, &origins, &reports, &members, &proofs).unwrap();
    for kind in 0..3 {
        let mut changed = run.clone();
        match kind {
            0 => changed.input.input.pool = changed.input.input.days[0].confirmed.clone(),
            1 => changed.input.input.days[0].confirmed.clear(),
            _ => changed.input.input.days[0].independent_evidence = Some(false),
        }
        assert!(verify_state_membership(&changed, &origins, &reports, &members, &proofs).is_err());
    }
    assert!(verify_state_membership(run, &origins, &reports, &BTreeMap::new(), &proofs).is_err());
    assert!(verify_state_membership(run, &origins, &reports, &members, &BTreeMap::new()).is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_members_prior_outside_history_preserves_missing_market_and_rejects_damage(
    pool: PgPool,
) {
    let (store, req) = super::research_state_market::with_prior(&pool, true).await;
    let value = store.research_state_member_inputs(&req, 0).await.unwrap();
    verify_calculations(&value);
    let evidence = store.research_state_evidence(&req, 0).await.unwrap();
    no_state_capability(&evidence);
    assert_eq!(evidence.counts.frozen_member_records, 1);
    assert_eq!(evidence.receipts.len(), 2);
    let manifests: Vec<_> = evidence.receipts.iter().map(|r| r.manifest_id).collect();
    let actual:chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT max((metadata->>'first_read_at')::timestamptz) FROM direct_input_unit WHERE manifest_id=ANY($1)").bind(&manifests).fetch_one(&pool).await.unwrap();
    assert_eq!(
        evidence.latest_received_at,
        Some(actual.max(value.latest_member_received_at.unwrap()))
    );
    let window = value
        .windows
        .iter()
        .find(|w| !w.frozen.members.is_empty())
        .unwrap();
    assert_eq!(window.frozen.members.len(), 1);
    assert_eq!(window.frozen.members[0].security_id, "000999.SZ");
    assert!(window.frozen.members[0].independence_proven);
    assert!(
        window
            .days
            .iter()
            .all(|d| d.source_run_id.is_none() && d.members.is_empty())
    );
    let original = value
        .inventory
        .runs
        .iter()
        .find(|r| r.id == window.state_run_id)
        .unwrap();
    assert!(original.input.input.days[0].observations.is_empty());
    assert_eq!(
        original.result.snapshots[0]
            .frame
            .diffusion
            .frozen_denominator,
        1
    );
    assert_eq!(
        original.result.snapshots[0].frame.diffusion.missing_count,
        1
    );
    let id = window.frozen.source_run_id.unwrap();
    assert!(value.proofs.iter().find(|p| p.run_id == id).unwrap().as_of < window.frozen.as_of);
    // Remove an actual result row; the original frozen pool and source links still exist.
    sqlx::query("ALTER TABLE theme_member_result DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM theme_member_result WHERE run_id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let error = store
        .research_state_member_inputs(&req, 0)
        .await
        .unwrap_err();
    domain(error, "context_conflict", "research_member_rows");
    domain(
        store.research_state_evidence(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_member_rows",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_members_bootstrap_stays_in_original_pool_without_independent_qualification(
    pool: PgPool,
) {
    let (store, req) = tokio::spawn(async move {
        super::research_member_response::state_bootstrap_fixture(&pool, false).await
    })
    .await
    .unwrap();
    let result = store.research_state_member_inputs(&req, 0).await.unwrap();
    verify_calculations(&result);
    no_state_capability(&store.research_state_evidence(&req, 0).await.unwrap());
    let window = result
        .windows
        .iter()
        .find(|w| !w.frozen.members.is_empty())
        .expect("actual original bootstrap pool");
    assert_eq!(window.frozen.members.len(), 4);
    assert!(
        window
            .frozen
            .members
            .iter()
            .all(|m| !m.active_confirmation_hashes.is_empty()
                && !m.independence_proven
                && m.independent_confirmation_hashes.is_empty())
    );
    let proof = result
        .proofs
        .iter()
        .find(|p| Some(p.run_id) == window.frozen.source_run_id)
        .unwrap();
    assert_eq!(proof.reference_kind, ReferenceKind::Bootstrap);
    assert!(
        proof
            .members
            .iter()
            .all(|m| !m.confirmations.is_empty() && m.independently_confirmed.is_none())
    );
    let run = result
        .inventory
        .runs
        .iter()
        .find(|r| r.id == window.state_run_id)
        .unwrap();
    assert_eq!(run.input.input.pool.len(), 4);
    assert_eq!(
        run.result.snapshots[0].frame.diffusion.frozen_denominator,
        4
    );
    assert_eq!(run.input.input.days[0].independent_evidence, Some(true));
    assert_eq!(
        result.content_hash,
        store
            .research_state_member_inputs(&req, 0)
            .await
            .unwrap()
            .content_hash
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_members_actual_expired_core_does_not_upgrade_remaining_bootstrap(
    pool: PgPool,
) {
    let (store, req) = tokio::spawn(async move {
        super::research_member_response::state_bootstrap_fixture(&pool, true).await
    })
    .await
    .unwrap();
    let result = store.research_state_member_inputs(&req, 0).await.unwrap();
    verify_calculations(&result);
    no_state_capability(&store.research_state_evidence(&req, 0).await.unwrap());
    let window = result
        .windows
        .iter()
        .find(|w| !w.frozen.members.is_empty())
        .unwrap();
    let proof = result
        .proofs
        .iter()
        .find(|p| Some(p.run_id) == window.frozen.source_run_id)
        .unwrap();
    assert_eq!(proof.members.len(), 4);
    assert!(
        proof
            .members
            .iter()
            .all(|m| m.independently_confirmed == Some(true))
    );
    assert_eq!(window.frozen.members.len(), 4);
    for member in &window.frozen.members {
        let original = proof
            .members
            .iter()
            .find(|m| m.security_id == member.security_id)
            .unwrap();
        assert!(original.confirmations.iter().any(|c| c.independent));
        assert!(original.confirmations.iter().any(|c| !c.independent));
        assert_eq!(member.active_confirmation_hashes.len(), 1);
        assert!(!member.independence_proven);
        assert!(member.independent_confirmation_hashes.is_empty());
    }
    let run = result
        .inventory
        .runs
        .iter()
        .find(|r| r.id == window.state_run_id)
        .unwrap();
    assert!(run.input.input.pool.iter().all(|m| !m.core));
    assert_eq!(
        run.result.snapshots[0].frame.diffusion.frozen_denominator,
        4
    );
    assert_eq!(run.input.input.days[0].independent_evidence, Some(true));
}
