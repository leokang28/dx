//! Synthetic source products in owned PostgreSQL; all state/window selection is real.
use super::{
    research_sources::{domain, drive_to, request, setup, view},
    *,
};
use dx::{
    application::research_inputs::ResearchSourceRepository, domain::state_tracking::StateStatus,
};

#[sqlx::test(migrations = "./migrations")]
async fn research_states_complete_windows_repeat_on_one_readonly_connection(pool: PgPool) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let first = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let options = (*pool.connect_options())
        .clone()
        .options([("default_transaction_read_only", "on")]);
    let single_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(options)
        .await
        .unwrap();
    let single = PgStore::new(single_pool.clone());
    let before = single.research_state_inventory(&first, 0).await.unwrap();
    assert!(!before.selected.is_empty());
    assert_eq!(before.runs.len(), before.selected.len());
    assert_eq!(before.selected_pool_rows, 0);
    assert_eq!(before.selected_snapshots, before.selected.len());
    assert!(before.runs.iter().all(|r| {
        r.result
            .snapshots
            .iter()
            .all(|s| s.state_status != StateStatus::Supported)
    }));
    assert!(
        serde_json::to_value(&before)
            .unwrap()
            .get("capability")
            .is_none()
    );
    drive_to(&store, parent, 2).await;
    assert_eq!(
        before.content_hash,
        single
            .research_state_inventory(&first, 0)
            .await
            .unwrap()
            .content_hash
    );
    let full = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let after = single.research_state_inventory(&full, 1).await.unwrap();
    assert!(after.selected_snapshots > after.selected.len());
    assert_eq!(after.closure_snapshots, after.selected_snapshots);
    for run in &after.runs {
        let original = store.state_result(run.id).await.unwrap();
        assert_eq!(
            serde_json::to_value(&run.result).unwrap(),
            serde_json::to_value(original).unwrap()
        );
    }
    // A later calendar union changes archival hashes, but never replaces the earlier selection.
    let (old, new) = before
        .runs
        .iter()
        .find_map(|old| {
            after
                .runs
                .iter()
                .find(|new| {
                    new.request.episode_id == old.request.episode_id
                        && new.result.snapshots.len() == 2
                })
                .map(|new| (old, new))
        })
        .unwrap();
    assert_ne!(
        old.result.snapshots[0].content_hash,
        new.result.snapshots[0].content_hash
    );
    assert_eq!(
        before
            .selected
            .iter()
            .find(|r| r.receipt.child_id == old.id)
            .unwrap()
            .receipt
            .snapshot_hash
            .as_ref(),
        Some(&old.result.snapshots[0].content_hash)
    );
    assert_eq!(
        after.content_hash,
        single
            .research_state_inventory(&full, 1)
            .await
            .unwrap()
            .content_hash
    );
    single_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_states_reject_physical_snapshot_changes_before_last_row(pool: PgPool) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let original = store.research_state_inventory(&req, 1).await.unwrap();
    let run = original
        .runs
        .iter()
        .find(|r| r.result.snapshots.len() == 2)
        .unwrap();
    sqlx::query("ALTER TABLE theme_state_snapshot DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE theme_state_snapshot SET state_status='supported' WHERE run_id=$1 AND ordinal=0",
    )
    .bind(run.id)
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store.research_state_inventory(&req, 1).await.unwrap_err(),
        "context_conflict",
        "research_state_snapshot_rows",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_states_reject_frozen_input_changes_and_source_row_loss(pool: PgPool) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let original = store.research_state_inventory(&req, 0).await.unwrap();
    let run = &original.runs[0];
    sqlx::query("ALTER TABLE theme_state_intent DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_state_intent SET frozen_input=jsonb_set(frozen_input,'{input,days,0,independent_evidence}','null') WHERE job_id=$1")
        .bind(run.id).execute(&pool).await.unwrap();
    domain(
        store.research_state_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "state_result",
    );
    sqlx::query("UPDATE theme_state_intent SET frozen_input=$2 WHERE job_id=$1")
        .bind(run.id)
        .bind(serde_json::to_value(&run.input).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    // Drop only an owned fixture's dependent physical rows; the immutable result still lists them.
    sqlx::query("ALTER TABLE theme_state_snapshot DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM theme_state_snapshot WHERE run_id=$1")
        .bind(run.id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_state_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_state_snapshot_rows",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_states_reject_rule_and_header_mismatch(pool: PgPool) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let original = store.research_state_inventory(&req, 0).await.unwrap();
    let id = original.runs[0].id;
    sqlx::query("ALTER TABLE theme_state_run DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_state_run SET rule_version='m3-state-v1' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_state_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_state_source_binding",
    );
    sqlx::query(
        "UPDATE theme_state_run SET rule_version='m3-state-v2',build_fingerprint=$2 WHERE id=$1",
    )
    .bind(id)
    .bind("e".repeat(64))
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store.research_state_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_state_source_binding",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_states_actual_twenty_one_session_window_rollover_preserves_predecessor(
    pool: PgPool,
) {
    use dx::{
        application::history_runs::HistoryRepository, domain::history_request::HistoryRunRequest,
    };
    // All 22 source days and their state work are produced normally. The fixture's
    // artificial all-days calendar is synthetic, never evidence of an exchange schedule.
    let fixture_pool = pool.clone();
    let (store, _, evidence_id) =
        tokio::spawn(async move { super::research_lineage::business_fixture(&fixture_pool).await })
            .await
            .unwrap();
    let root = store.theme_request(evidence_id).await.unwrap();
    let base = store.report_request(root.report_id).await.unwrap();
    let sources = DirectSources {
        market: pool.clone(),
        news: pool.clone(),
    };
    let mut selected =
        vec![serde_json::json!({"evidence_run_id":evidence_id,"as_of":root.context.as_of})];
    let mut calendar = base.calendar.clone();
    for offset in 1..22 {
        let next = next_day(&pool, &store, &sources, &base, offset, false).await;
        let report = store
            .theme_run(next.evidence_run_id)
            .await
            .unwrap()
            .report_id;
        calendar = store.report_request(report).await.unwrap().calendar;
        let mut theme = root.clone();
        theme.intent_key = format!("synthetic-persistent-business-{offset}");
        theme.report_id = report;
        theme.context = next.context.clone();
        theme.business_context.as_mut().unwrap().as_of = next.context.as_of;
        let job = store.create_theme_job(&theme).await.unwrap();
        finish(&store, &FrozenEvidenceOnly, job.id).await;
        selected.push(serde_json::json!({"evidence_run_id":job.id,"as_of":next.context.as_of}));
    }
    let history: HistoryRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-research-state-rollover", "sources":selected,"calendar":calendar,
    }))
    .unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    for day in 1..=22 {
        drive_to(&store, parent, day).await;
    }
    let req = request(&[view(&store, parent, 21, history.sources[21].as_of).await]);
    let inventory = store.research_state_inventory(&req, 21).await.unwrap();
    let successor = inventory
        .runs
        .iter()
        .find(|r| r.request.previous.is_some())
        .expect("the persistent business target survives the full window");
    assert_eq!(successor.result.snapshots.len(), 1);
    let prior = successor.request.previous.as_ref().unwrap();
    let predecessor = inventory
        .runs
        .iter()
        .find(|r| r.id == prior.run_id)
        .unwrap();
    assert_eq!(predecessor.result.snapshots.len(), 21);
    assert_eq!(
        predecessor.result.snapshots.last().unwrap().content_hash,
        successor.input.previous.as_ref().unwrap().content_hash
    );
    assert!(inventory.closure_snapshots > inventory.selected_snapshots);
    assert_eq!(
        inventory.content_hash,
        store
            .research_state_inventory(&req, 21)
            .await
            .unwrap()
            .content_hash
    );
    // The market proof must follow the actual prior window too, not only the
    // one-day successor. Repeated references share one verified report body.
    let market = store.research_state_market_inputs(&req, 21).await.unwrap();
    assert_eq!(market.inventory.content_hash, inventory.content_hash);
    assert_eq!(market.reports.len(), 22);
    let report_ids: std::collections::BTreeSet<_> =
        market.reports.iter().map(|r| r.report.id).collect();
    let original_ids: std::collections::BTreeSet<_> = inventory
        .runs
        .iter()
        .flat_map(|r| r.input.input.days.iter().map(|d| d.report_id))
        .collect();
    assert_eq!(report_ids, original_ids);
    assert!(market.reports.iter().all(|r| !r.feature_hashes.is_empty()));
    let evidence = store.research_state_evidence(&req, 21).await.unwrap();
    assert_eq!(evidence.runs.len(), inventory.runs.len());
    assert_eq!(evidence.receipts.len(), 22);
    assert_eq!(evidence.counts.selected_runs, inventory.selected.len());
    assert!(
        evidence
            .runs
            .iter()
            .any(|r| r.run_id == prior.run_id && r.result_hash == predecessor.result.content_hash)
    );
    assert!(matches!(
        evidence.capability,
        dx::domain::research_capabilities::ResearchCapabilityEvidence::Missing { .. }
    ));
    super::comparison_price_sources::assert_long_window(&store, &req).await;
    // A physically different predecessor is rejected even when the selected last snapshot still exists.
    sqlx::query("ALTER TABLE theme_state_snapshot DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE theme_state_snapshot SET state_status='supported' WHERE run_id=$1 AND ordinal=0",
    )
    .bind(prior.run_id)
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store.research_state_inventory(&req, 21).await.unwrap_err(),
        "context_conflict",
        "research_state_snapshot_rows",
    );
    domain(
        store.research_state_evidence(&req, 21).await.unwrap_err(),
        "context_conflict",
        "research_state_snapshot_rows",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_states_keep_nonempty_frozen_pool_separate_from_current_confirmation(
    pool: PgPool,
) {
    use super::research_members::{Selection, fixture};
    use dx::application::{history_runs::HistoryRepository, member_runs::MemberRepository};
    let fixture_pool = pool.clone();
    let (store, existing) =
        tokio::spawn(
            async move { fixture(&fixture_pool, Selection::CorePredecessor, false).await },
        )
        .await
        .unwrap();
    let mut history = store
        .history_request(existing.histories[0].parent_id)
        .await
        .unwrap();
    let member = store
        .member_request(history.sources[0].member_run_ids[0])
        .await
        .unwrap();
    history.intent_key = "synthetic-state-independent-frozen-pool".into();
    history.prior_member_run_ids = vec![member.previous_member_run_id.unwrap()];
    history.sources[0].member_run_ids.clear();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let inventory = store.research_state_inventory(&req, 0).await.unwrap();
    assert!(inventory.selected_pool_rows > 0);
    let populated = inventory
        .runs
        .iter()
        .find(|r| !r.input.input.pool.is_empty())
        .unwrap();
    assert_eq!(populated.input.input.pool.len(), 1);
    assert!(populated.input.input.days[0].confirmed.is_empty());
    assert!(!populated.input.input.days[0].confirmation_complete);
    let frame = &populated.result.snapshots[0].frame;
    assert_eq!(frame.diffusion.frozen_denominator, 1);
    assert_eq!(frame.diffusion.confirmed_count, 0);
    assert!(!frame.diffusion.confirmation_complete);
    assert_eq!(frame.portfolio_value.denominator, 1);
    assert_eq!(
        populated.request.prior_member_run_id,
        member.previous_member_run_id
    );
}
