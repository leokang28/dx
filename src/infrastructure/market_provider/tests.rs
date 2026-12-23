use super::*;
use crate::infrastructure::http_client::OutboundAuth;
use axum::{
    Json, Router,
    routing::{get, post},
};
use chrono::NaiveDate;

#[test]
fn sql_profile_switches_cleanly_between_ifind_legacy_and_dx_contract_v1() {
    assert!(
        MarketSqlProfile::IfindLegacy
            .stock_daily_window_sql()
            .contains("public.stock_daily")
    );
    assert!(
        MarketSqlProfile::DxContractV1
            .stock_daily_window_sql()
            .contains("v_dx_stock_daily")
    );
    assert!(
        MarketSqlProfile::DxContractV1
            .trading_days_range_sql()
            .contains("v_dx_trading_days")
    );
    assert!(
        MarketSqlProfile::DxContractV1
            .stock_info_all_sql()
            .contains("v_dx_stock_info")
    );
    assert!(
        MarketSqlProfile::DxContractV1
            .scorecard_daily_batch_sql()
            .contains("v_dx_stock_daily")
    );
    assert!(
        MarketSqlProfile::DxContractV1
            .stock_minute_day_sql()
            .contains("v_dx_stock_minute")
    );
    assert!(
        MarketSqlProfile::DxContractV1
            .verify_trading_days_probe_sql()
            .contains("v_dx_trading_days")
    );
}

#[test]
fn no_hardcoded_legacy_market_tables_outside_market_provider() {
    let forbidden = [
        "public.stock_daily",
        "public.stock_info",
        "public.tradingdays",
        "public.index_daily",
        "public.stock_minute",
    ];
    fn walk_rs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for ent in entries.flatten() {
            let p = ent.path();
            if p.is_dir() {
                walk_rs(&p, out);
            } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    walk_rs(std::path::Path::new("src"), &mut files);
    let mut violations = Vec::new();
    for f in files {
        let norm = f.to_string_lossy().replace('\\', "/");
        if norm.contains("src/infrastructure/market_provider/") {
            continue;
        }
        let raw = std::fs::read_to_string(&f).unwrap_or_default();
        for (idx, line) in raw.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            for pat in forbidden {
                if trimmed.contains(pat) {
                    violations.push(format!("{}:{}: {}", f.display(), idx + 1, trimmed));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "All upstream market SQL queries MUST go through MarketSqlProfile; found hardcoded legacy table references:\n{}",
        violations.join("\n")
    );
}

#[tokio::test]
async fn market_read_v1_validates_raw_price_basis_and_normalizes_decimal_turnover() {
    let app = Router::new()
        .route(
            "/v1/market/trading-days",
            get(|| async {
                Json(serde_json::json!({"trading_days": ["2026-12-22", "2026-12-23"]}))
            }),
        )
        .route(
            "/v1/market/daily-bars",
            post(|| async {
                Json(serde_json::json!({
                    "price_basis": "raw",
                    "turnover_unit": "decimal",
                    "items": [{
                        "security_id": "000001.SZ",
                        "trade_date": "2026-12-23",
                        "open": 10.0, "high": 11.0, "low": 9.9, "close": 11.0,
                        "adj_factor": 1.25, "volume": 5000000, "amount": 54000000.0,
                        "turnover": 0.052, "float_cap_cny": 12000000000.0
                    }]
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let h = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client =
        MarketReadHttpClient::from_url(&format!("http://{addr}"), OutboundAuth::None).unwrap();
    let d1 = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
    let days = client.fetch_trading_days(d1, d2).await.unwrap();
    assert_eq!(days, vec![d1, d2]);

    let bars = client
        .fetch_daily_bars(&["000001.SZ".into()], d1, d2)
        .await
        .unwrap();
    let bar = bars["000001.SZ"][&d2];
    assert!(
        (bar.turnover.unwrap() - 5.2).abs() < 1e-9,
        "decimal 0.052 must normalize to 5.2%"
    );
    h.abort();

    // Non-raw adjusted prices must be rejected.
    let bad_app = Router::new().route(
        "/v1/market/daily-bars",
        post(|| async { Json(serde_json::json!({"price_basis": "qfq", "items": []})) }),
    );
    let l2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a2 = l2.local_addr().unwrap();
    let h2 = tokio::spawn(async move {
        let _ = axum::serve(l2, bad_app).await;
    });
    let c2 = MarketReadHttpClient::from_url(&format!("http://{a2}"), OutboundAuth::None).unwrap();
    assert!(
        c2.fetch_daily_bars(&["000001.SZ".into()], d1, d2)
            .await
            .is_err()
    );
    h2.abort();
}
