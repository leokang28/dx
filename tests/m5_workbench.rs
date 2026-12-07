//! End-to-end M5 post-close snapshot, hypothesis tri-state evaluation, change alerts, and replay parity tests.
#[path = "common/m1.rs"]
mod m1;

use dx::{
    application::{
        daily_report::ReportRepository,
        episode_runs::EpisodeRepository,
        m1_worker::{M1JobRepository, run_m1_owned},
        m5_pipeline::M5Repository,
        theme_runs::{FrozenEvidenceOnly, ThemeRepository},
    },
    domain::{
        daily_report::ReportReadContext,
        episode_request::EpisodeRunRequest,
        m5_changes::ChangeKind,
        m5_hypothesis::{
            ConditionNode, CreateHypothesisRequest, EvalStatus, HypothesisStatus, MetricCmp,
            PriceRiskBoundary, TargetKind, UpdateHypothesisRequest,
        },
        m5_snapshot::{DataQuality, ParityStatus, PublishSnapshotRequest, SnapshotStatus},
        theme_result::ThemeRunRequest,
        time::Mode,
    },
    infrastructure::facts::PgStore,
};
use rust_decimal::Decimal;
use sqlx::PgPool;
use std::str::FromStr;
use tokio::sync::watch;

async fn run_job(
    store: &PgStore,
    sources: &impl dx::application::direct_inputs::DirectSource,
    id: uuid::Uuid,
) {
    let lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    let (_tx, stop) = watch::channel(false);
    let done = run_m1_owned(store, sources, lease, stop).await.unwrap();
    assert_eq!(done.state, "succeeded", "{done:?}");
}

#[sqlx::test]
async fn m5_post_close_snapshot_hypotheses_changes_and_replay_parity(pool: PgPool) {
    let (store, sources, base) = m1::fixture(&pool).await;
    let trade_date = base.session_date;
    let as_of = base.as_of;

    // 1. Run real sealed M1 -> M2 -> M3.1 pipeline for trade_date.
    let report_job = store.create_report_job(&base).await.unwrap();
    run_job(&store, &sources, report_job.id).await;
    let report = store.sealed_report(report_job.id).await.unwrap();
    let ctx = ReportReadContext {
        as_of: report.as_of,
        mode: report.mode,
        input_manifest_id: report.input_manifest_id,
    };
    let theme_req: ThemeRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key": "m5-e2e-theme",
        "report_id": report.id,
        "context": ctx,
    }))
    .unwrap();
    let theme_job = store.create_theme_job(&theme_req).await.unwrap();
    run_job(&store, &FrozenEvidenceOnly, theme_job.id).await;

    let ep_req: EpisodeRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key": "m5-e2e-episode",
        "evidence_run_id": theme_job.id,
        "context": ctx,
        "previous_run_id": null,
    }))
    .unwrap();
    let ep_job = store.create_episode_job(&ep_req).await.unwrap();
    run_job(&store, &FrozenEvidenceOnly, ep_job.id).await;

    // 2. Create two structured hypotheses BEFORE snapshot publication:
    //    (a) Market hypothesis satisfied by active_theme_count >= 1, with price risk boundary on 000001.SZ.
    //    (b) Theme hypothesis referencing missing metric ("breadth") -> MUST be Unresolved, never 0/Weakened.
    let h_market = store
        .create_hypothesis(&CreateHypothesisRequest {
            title: "Market has active themes and 000001.SZ stays above 20.00".into(),
            target_kind: TargetKind::Market,
            target_id: "CN_A".into(),
            created_as_of: as_of - chrono::Duration::hours(1),
            evidence_ids: vec![report.id.to_string()],
            condition_tree: ConditionNode::Metric {
                field: "active_theme_count".into(),
                cmp: MetricCmp::Gte,
                value: serde_json::json!(1),
            },
            invalidation_rule: ConditionNode::Metric {
                field: "data_quality".into(),
                cmp: MetricCmp::Eq,
                value: serde_json::json!("unavailable"),
            },
            price_risk_boundary: Some(PriceRiskBoundary {
                security_id: "000001.SZ".into(),
                min_close: Some(Decimal::from_str("20.00").unwrap()),
                max_close: None,
                min_daily_change: None,
                note: "000001.SZ fixture close is 10.80 -> triggers independent price risk".into(),
            }),
            expires_at: as_of + chrono::Duration::days(10),
            notes: "test hypothesis".into(),
        })
        .await
        .unwrap();

    let h_missing = store
        .create_hypothesis(&CreateHypothesisRequest {
            title: "Unresolved missing breadth metric stays unresolved".into(),
            target_kind: TargetKind::Market,
            target_id: "CN_A".into(),
            created_as_of: as_of - chrono::Duration::hours(1),
            evidence_ids: vec![],
            condition_tree: ConditionNode::Metric {
                field: "nonexistent_metric".into(),
                cmp: MetricCmp::Gte,
                value: serde_json::json!("0.5"),
            },
            invalidation_rule: ConditionNode::Metric {
                field: "data_quality".into(),
                cmp: MetricCmp::Eq,
                value: serde_json::json!("unavailable"),
            },
            price_risk_boundary: None,
            expires_at: as_of + chrono::Duration::days(10),
            notes: String::new(),
        })
        .await
        .unwrap();

    // 3. Publish daily snapshot v1 via catch_up_snapshots.
    let caught_up = store
        .catch_up_snapshots(trade_date, trade_date, Mode::Exploratory)
        .await
        .unwrap();
    assert_eq!(caught_up.len(), 1);
    let pub1 = &caught_up[0];
    assert_eq!(pub1.snapshot.status, SnapshotStatus::Published);
    assert_eq!(pub1.snapshot.data_quality, DataQuality::Complete);
    assert_eq!(pub1.snapshot.snapshot_version, 1);
    assert!(pub1.snapshot.market_summary.active_theme_count >= 1);
    pub1.snapshot.verify_hash().unwrap();

    // Catch-up a second time must be a no-op since trade_date already has a snapshot.
    assert!(
        store
            .catch_up_snapshots(trade_date, trade_date, Mode::Exploratory)
            .await
            .unwrap()
            .is_empty()
    );

    // Check hypothesis evaluations & independent price risk alert.
    let eval_market = pub1
        .evaluations
        .iter()
        .find(|e| e.hypothesis_id == h_market.id)
        .unwrap();
    assert_eq!(eval_market.status, EvalStatus::Supported);
    assert!(eval_market.price_risk_triggered);

    let eval_missing = pub1
        .evaluations
        .iter()
        .find(|e| e.hypothesis_id == h_missing.id)
        .unwrap();
    assert_eq!(eval_missing.status, EvalStatus::Unresolved);
    assert!(
        eval_missing
            .missing_fields
            .contains(&"nonexistent_metric".to_string())
    );

    assert!(
        pub1.changes
            .iter()
            .any(|c| c.change_kind == ChangeKind::PriceRiskBoundary)
    );
    assert!(
        pub1.changes
            .iter()
            .any(|c| c.change_kind == ChangeKind::HypothesisStatusChange)
    );

    // 4. Direct read + immutability check + security attribution + theme timeline.
    let loaded = store
        .get_snapshot(Some(trade_date), Mode::Exploratory, None)
        .await
        .unwrap();
    assert_eq!(loaded.content_hash, pub1.snapshot.content_hash);
    assert!(
        sqlx::query("DELETE FROM daily_snapshot WHERE id=$1")
            .bind(loaded.id)
            .execute(&pool)
            .await
            .is_err()
    );
    let attr = store
        .security_attribution("000001.SZ", Some(trade_date), Mode::Exploratory)
        .await
        .unwrap();
    assert!(attr.attribution.is_some());
    assert_eq!(
        attr.attribution
            .as_ref()
            .unwrap()
            .price
            .as_ref()
            .unwrap()
            .raw_close
            .as_deref(),
        Some("10.8")
    );
    let first_theme = &loaded.themes_summary[0];
    let timeline = store
        .theme_timeline(&first_theme.theme_id, Mode::Exploratory, 10)
        .await
        .unwrap();
    assert_eq!(timeline.len(), 1);

    // 5. Publish v2 replay snapshot for same day & verify exact parity (ignoring snapshot_version).
    let pub2 = store
        .publish_daily_snapshot(&PublishSnapshotRequest {
            trade_date,
            mode: Mode::Exploratory,
            as_of: None,
            report_id: None,
            evidence_run_id: None,
            episode_run_id: None,
            state_run_ids: None,
            outcome_run_ids: None,
            pipeline_job_id: None,
        })
        .await
        .unwrap();
    assert_eq!(pub2.snapshot.snapshot_version, 2);
    let shadow = store
        .verify_replay_parity(pub1.snapshot.id, Some(pub2.snapshot.id), "e2e parity check")
        .await
        .unwrap();
    assert_eq!(shadow.parity_status, ParityStatus::ExactMatch);

    // 6. Update hypothesis status to archived and verify list filtering.
    let archived = store
        .update_hypothesis(
            h_missing.id,
            &UpdateHypothesisRequest {
                title: None,
                status: Some(HypothesisStatus::Archived),
                notes: Some("closed after review".into()),
                expires_at: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(archived.status, HypothesisStatus::Archived);
    let eval_history = store
        .list_hypothesis_evaluations(h_market.id, 10)
        .await
        .unwrap();
    assert_eq!(eval_history.len(), 2);

    // 7. Verify HTTP /api/v2/* routes and embedded Web UI assets directly through Axum router.
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    let app = dx::api::router(store.clone());

    let html_resp = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(html_resp.status(), StatusCode::OK);
    let html_bytes = axum::body::to_bytes(html_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let html = String::from_utf8(html_bytes.to_vec()).unwrap();
    assert!(html.contains("DX v2"));
    assert!(html.contains("/assets/app.js"));

    for asset in ["/assets/styles.css", "/assets/app.js"] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(asset).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{asset}");
    }

    for uri in [
        "/api/v2/dates?mode=exploratory".to_string(),
        format!("/api/v2/market/snapshot?date={trade_date}&mode=exploratory"),
        format!("/api/v2/themes?date={trade_date}&mode=exploratory"),
        format!(
            "/api/v2/themes/{}/timeline?mode=exploratory",
            first_theme.theme_id
        ),
        format!("/api/v2/securities/000001.SZ/attribution?date={trade_date}&mode=exploratory"),
        "/api/v2/hypotheses".to_string(),
        format!("/api/v2/hypotheses/{}/evaluations", h_market.id),
        format!("/api/v2/changes?date={trade_date}"),
        "/api/v2/shadow".to_string(),
    ] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "GET {uri}");
        let body = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        let _: serde_json::Value = serde_json::from_slice(&body).unwrap();
    }
}
