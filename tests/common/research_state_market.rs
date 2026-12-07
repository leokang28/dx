//! Actual PostgreSQL state inputs from explicitly synthetic M1-M3 fixtures.
use super::{
    research_sources::{domain, drive_to, request, setup, view},
    *,
};
use dx::{
    application::{
        history_runs::HistoryRepository, member_runs::MemberRepository,
        research_inputs::ResearchSourceRepository, research_state_market::verify_market_projection,
    },
    domain::{market_features::SecurityFeature, research_request::ResearchRunRequest},
};
use std::collections::BTreeMap;

pub(super) async fn with_prior(pool: &PgPool, missing: bool) -> (PgStore, ResearchRunRequest) {
    use super::research_members::{Selection, fixture};
    let fixture_pool = pool.clone();
    let (store, existing) = tokio::spawn(async move {
        fixture(
            &fixture_pool,
            if missing {
                Selection::MissingSecurity
            } else {
                Selection::CorePredecessor
            },
            false,
        )
        .await
    })
    .await
    .unwrap();
    let mut history = store
        .history_request(existing.histories[0].parent_id)
        .await
        .unwrap();
    let current = history.sources[0].member_run_ids[0];
    let member = store.member_request(current).await.unwrap();
    history.intent_key = format!("synthetic-state-market-prior-{missing}");
    if missing {
        let old = store
            .history_day_plan(existing.histories[0].parent_id, 0)
            .await
            .unwrap();
        let base = store
            .report_request(member.evaluation_report_id)
            .await
            .unwrap();
        let sources = DirectSources {
            market: pool.clone(),
            news: pool.clone(),
        };
        let next = next_day(pool, &store, &sources, &base, 1, false).await;
        let report = store
            .theme_run(next.evidence_run_id)
            .await
            .unwrap()
            .report_id;
        history.sources=vec![serde_json::from_value(serde_json::json!({"evidence_run_id":next.evidence_run_id,"as_of":next.context.as_of})).unwrap()];
        history.calendar = store.report_request(report).await.unwrap().calendar;
        history.prior_member_run_ids = vec![current];
        history.previous_episode_run_id = Some(old.episode_run_id);
    } else {
        history.prior_member_run_ids = vec![member.previous_member_run_id.unwrap()];
        history.sources[0].member_run_ids.clear();
    }
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    (store, req)
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_market_reads_complete_empty_pool_windows_on_one_readonly_connection(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let original = store.research_state_inventory(&req, 1).await.unwrap();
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
    let result = single.research_state_market_inputs(&req, 1).await.unwrap();
    assert_eq!(result.inventory.content_hash, original.content_hash);
    assert_eq!(result.inventory.selected_pool_rows, 0);
    assert_eq!(result.reports.len(), 2);
    for report in &result.reports {
        assert!(!report.feature_hashes.is_empty());
        assert!(report.selected_securities.is_empty() && report.features.is_empty());
        assert!(report.missing_securities.is_empty());
        assert!(report.latest_received_at > report.report.as_of);
    }
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        result.content_hash,
        single
            .research_state_market_inputs(&req, 1)
            .await
            .unwrap()
            .content_hash
    );
    single_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_market_reuses_exact_projection_and_original_calendar(pool: PgPool) {
    let (store, req) = with_prior(&pool, false).await;
    let result = store.research_state_market_inputs(&req, 0).await.unwrap();
    let reports: BTreeMap<_, _> = result
        .reports
        .into_iter()
        .map(|r| (r.report.id, r))
        .collect();
    let run = result
        .inventory
        .runs
        .iter()
        .find(|r| !r.input.input.pool.is_empty())
        .unwrap();
    assert_eq!(run.input.input.pool.len(), 1);
    assert_eq!(run.input.input.days[0].observations.len(), 1);
    let report = &reports[&run.input.input.days[0].report_id];
    assert_eq!(report.selected_securities, vec!["000001.SZ"]);
    assert!(report.missing_securities.is_empty());
    let observed = &run.input.input.days[0].observations[0];
    assert_eq!(
        observed.raw_close,
        report.features[0]
            .price_context
            .current
            .as_ref()
            .map(|p| p.raw_close.clone())
    );
    assert_eq!(observed.available_at, report.report.as_of);
    assert!(report.latest_received_at > observed.available_at);
    verify_market_projection(run, &reports).unwrap();
    for kind in 0..3 {
        let mut changed = run.clone();
        match kind {
            0 => changed.input.input.days[0].observations[0].raw_close = Some("999".into()),
            1 => changed.input.input.days[0].observations.clear(),
            _ => changed
                .input
                .input
                .calendar
                .version
                .push_str("-different-original"),
        }
        let error = verify_market_projection(&changed, &reports).unwrap_err();
        assert_eq!(
            error.field,
            if kind == 2 {
                "research_state_market_calendar"
            } else {
                "research_state_market_projection"
            }
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_market_keeps_missing_security_in_frozen_denominator(pool: PgPool) {
    let (store, req) = with_prior(&pool, true).await;
    let result = store.research_state_market_inputs(&req, 0).await.unwrap();
    let run = result
        .inventory
        .runs
        .iter()
        .find(|r| {
            r.input
                .input
                .pool
                .iter()
                .any(|m| m.security_id == "000999.SZ")
        })
        .expect("original prior member retained despite missing market row");
    assert!(run.input.input.days[0].observations.is_empty());
    assert_eq!(
        run.result.snapshots[0].frame.diffusion.frozen_denominator,
        1
    );
    assert_eq!(run.result.snapshots[0].frame.diffusion.missing_count, 1);
    let report = result
        .reports
        .iter()
        .find(|r| r.report.id == run.input.input.days[0].report_id)
        .unwrap();
    assert_eq!(report.selected_securities, vec!["000999.SZ"]);
    assert_eq!(report.missing_securities, vec!["000999.SZ"]);
    assert!(report.features.is_empty());
    assert!(!report.feature_hashes.is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_state_market_rejects_outside_pool_local_rehash_and_receipt_damage(pool: PgPool) {
    let (store, req) = with_prior(&pool, false).await;
    let value = store.research_state_market_inputs(&req, 0).await.unwrap();
    let report = &value.reports[0];
    let (code, hash) = report
        .feature_hashes
        .iter()
        .find(|(code, _)| !report.selected_securities.contains(code))
        .unwrap();
    let body: serde_json::Value = sqlx::query_scalar(
        "SELECT content FROM daily_security_feature WHERE run_id=$1 AND security_id=$2",
    )
    .bind(report.report.market_run_id)
    .bind(code)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut changed: SecurityFeature = serde_json::from_value(body.clone()).unwrap();
    changed.graph_qualified = !changed.graph_qualified;
    sqlx::query("ALTER TABLE daily_security_feature DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(report.report.market_run_id).bind(code).bind(serde_json::to_value(&changed).unwrap()).bind(content_hash(&changed).unwrap()).execute(&pool).await.unwrap();
    domain(
        store
            .research_state_market_inputs(&req, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_market_output_manifest",
    );
    sqlx::query("UPDATE daily_security_feature SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(report.report.market_run_id).bind(code).bind(body).bind(hash).execute(&pool).await.unwrap();
    let unit: Uuid = sqlx::query_scalar(
        "SELECT id FROM direct_input_unit WHERE manifest_id=$1 ORDER BY ordinal LIMIT 1",
    )
    .bind(report.report.input_manifest_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("ALTER TABLE direct_input_page DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE direct_input_page SET content_hash=repeat('f',64) WHERE unit_id=$1 AND page_index=0").bind(unit).execute(&pool).await.unwrap();
    domain(
        store
            .research_state_market_inputs(&req, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_receipt_unit_hash",
    );
}
