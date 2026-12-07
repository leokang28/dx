//! M4-D Conservative Daily Execution Simulator PostgreSQL & HTTP Integration Tests.
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use chrono::NaiveDate;
use dx::{
    domain::m4_execution::{
        CapabilityStatus, DailyBar, ExecutionConfig, ExecutionSignal, ExecutionSourceKind,
        OrderSide, SimulationRequest,
    },
    infrastructure::{facts::PgStore, m4_execution::M4ExecutionRepository},
};
use rust_decimal::Decimal;
use sqlx::PgPool;
use std::str::FromStr;
use tower::ServiceExt;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

#[sqlx::test]
async fn m4d_simulation_persists_enforces_immutability_and_serves_http(pool: PgPool) {
    let store = PgStore::new(pool.clone());

    let req = SimulationRequest {
        intent_key: "m4d-pg-sim-1".into(),
        experiment_id: None,
        config: ExecutionConfig {
            source_kind: ExecutionSourceKind::RealSource,
            initial_cash: dec("100000"),
            lot_size: 100,
            commission_bps: Some(dec("3")),
            min_commission: Some(dec("5")),
            stamp_duty_bps: Some(dec("5")),
            slippage_bps: Some(dec("15")),
            max_participation_bps: Some(dec("500")),
            complete_corporate_actions: false,
        },
        bars: vec![
            DailyBar {
                security_id: "000001.SZ".into(),
                session_date: d("2026-10-08"),
                open: dec("10.00"),
                high: dec("10.20"),
                low: dec("9.80"),
                close: dec("10.10"),
                prev_close: Some(dec("10.00")),
                volume_shares: 1_000_000,
                suspended: false,
                limit_up: None,
                limit_down: None,
                limit_ratio: Some(dec("0.10")),
            },
            DailyBar {
                security_id: "000001.SZ".into(),
                session_date: d("2026-10-09"),
                open: dec("10.00"),
                high: dec("10.50"),
                low: dec("9.90"),
                close: dec("10.40"),
                prev_close: Some(dec("10.10")),
                volume_shares: 1_000_000,
                suspended: false,
                limit_up: None,
                limit_down: None,
                limit_ratio: Some(dec("0.10")),
            },
            DailyBar {
                security_id: "000001.SZ".into(),
                session_date: d("2026-10-12"),
                open: dec("11.00"),
                high: dec("11.20"),
                low: dec("10.90"),
                close: dec("11.10"),
                prev_close: Some(dec("10.40")),
                volume_shares: 1_000_000,
                suspended: false,
                limit_up: None,
                limit_down: None,
                limit_ratio: Some(dec("0.10")),
            },
        ],
        signals: vec![
            ExecutionSignal {
                signal_date: d("2026-10-08"),
                security_id: "000001.SZ".into(),
                side: OrderSide::Buy,
                target_fraction: dec("0.50"),
            },
            ExecutionSignal {
                signal_date: d("2026-10-09"),
                security_id: "000001.SZ".into(),
                side: OrderSide::Sell,
                target_fraction: dec("1.0"),
            },
        ],
    };

    let sim = store.run_simulation(&req).await.unwrap();
    assert_eq!(sim.capability_status, CapabilityStatus::LimitedRealSource);
    assert!(
        sim.capability_gaps
            .contains(&"daily_ohlcv_only_no_intraday_orderbook".to_string())
    );
    assert!(sim.summary.final_equity > dec("100000"));
    assert_eq!(sim.summary.filled_orders, 2);

    // Direct read verifies content_hash & immutability trigger blocks DELETE/UPDATE.
    let loaded = store.get_simulation(sim.id).await.unwrap();
    assert_eq!(loaded.content_hash, sim.content_hash);
    assert!(
        sqlx::query("DELETE FROM execution_simulation WHERE id=$1")
            .bind(sim.id)
            .execute(&pool)
            .await
            .is_err()
    );

    // Blocked simulation via HTTP POST /api/v2/simulations.
    let app = dx::api::router(store.clone());
    let blocked_body = serde_json::json!({
        "intent_key": "m4d-pg-blocked-http",
        "config": {
            "source_kind": "synthetic",
            "initial_cash": "50000",
            "lot_size": 100,
            "commission_bps": null,
            "stamp_duty_bps": null,
            "slippage_bps": "10",
            "max_participation_bps": "500"
        },
        "bars": [],
        "signals": []
    });
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v2/simulations")
                .header("content-type", "application/json")
                .body(Body::from(blocked_body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let created: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(resp.into_body(), 1024 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(created["capability_status"], "blocked_missing_rules");

    let list_resp = app
        .oneshot(
            Request::builder()
                .uri("/api/v2/simulations")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_resp.status(), StatusCode::OK);
    let list_json: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(list_resp.into_body(), 1024 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(list_json["items"].as_array().unwrap().len(), 2);
}
