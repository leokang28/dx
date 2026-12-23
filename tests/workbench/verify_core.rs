use crate::body_json;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use chrono::NaiveDate;
use dx::infrastructure::store::PgStore;
use serde_json::Value;
use tower::ServiceExt;

pub(crate) async fn verify_core_routes(
    app: &Router,
    store: &PgStore,
    day1: NaiveDate,
    day2: NaiveDate,
    weekend_date: NaiveDate,
) {
    // Embedded Web UI assets (3-tab clean terminal, zero 2025 archive clutter)
    let html_resp = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(html_resp.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(html_resp.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("今日复盘"));
    assert!(html.contains("情绪·异动"));
    assert!(html.contains("主线轮动"));
    assert!(html.contains("个股透视"));
    assert!(html.contains("信号后验"));
    assert!(html.contains("交割体检"));
    assert!(!html.contains("2025实证"));
    assert!(!html.contains("tab-archive"));

    for asset in ["/assets/styles.css", "/assets/app.js"] {
        let r = app
            .clone()
            .oneshot(Request::builder().uri(asset).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }

    // Daily brief list (pure scalar scan) — MUST exclude non-trading weekend/placeholder briefs!
    let list_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/daily-brief/list?limit=10")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let items = list_json["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["report_date"], day2.to_string());
    assert_eq!(items[0]["is_trading_day"], true);
    assert_eq!(items[0]["top_concept"], "华为昇腾");
    assert_eq!(items[1]["report_date"], day1.to_string());
    assert_eq!(items[1]["is_trading_day"], true);

    // Default latest brief (no ?date=) MUST return `day2`, NOT the newer non-trading `weekend_date`!
    let default_latest_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/daily-brief/latest")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(default_latest_json["report_date"], day2.to_string());
    assert_eq!(default_latest_json["is_trading_day"], true);

    // Explicitly querying a non-trading weekend brief date returns 404 NotFound.
    let weekend_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v2/daily-brief/latest?date={weekend_date}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(weekend_resp.status(), StatusCode::NOT_FOUND);

    // Latest daily brief (hash verified on read)
    let latest_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v2/daily-brief/latest?date={day2}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(latest_json["report_date"], day2.to_string());
    assert_eq!(latest_json["top_hot_concepts"][0]["board_name"], "华为昇腾");
    assert!(latest_json["sentiment"]["sentiment_stage"].is_string());
    assert_eq!(latest_json["sentiment"]["max_limit_up_streak"], 2);
    assert!(latest_json["sentiment"]["style_split"]["style_regime"].is_string());
    assert!(
        !latest_json["sentiment"]["top30_clusters"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        !latest_json["mainline_families"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(latest_json["top_hot_concepts"][0]["trap"]["verdict"].is_string());
    assert!(latest_json["top_hot_concepts"][0]["top_stocks"][0]["float_cap_yi"].is_number());
    assert!(latest_json["top_hot_concepts"][0]["top_stocks"][0]["turnover_pct"].is_number());

    // Markdown export
    let md_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v2/daily-brief/markdown?date={day2}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(md_resp.status(), StatusCode::OK);
    let md = String::from_utf8(
        to_bytes(md_resp.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(md.contains("华为昇腾"));

    // Multi-day mainline rotation (reads inline rotation_summary, zero TOAST!)
    let rot_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/daily-brief/rotation?days=25")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(rot_json["dates"].as_array().unwrap().len(), 2);
    assert_eq!(rot_json["dates"][1]["max_limit_up_streak"], 2);
    let rot_boards = rot_json["boards"].as_array().unwrap();
    assert_eq!(rot_boards[0]["board_code"], "cls82534");
    assert_eq!(rot_boards[0]["active_days"], 2);
    assert_eq!(rot_boards[0]["one_day_trip_count"], 0);

    // P1-5 Rolling PIT signal post-hoc scorecard (excludes weekend non-trading brief!)
    let sc_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/daily-brief/scorecard?days=25")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(sc_json["evaluated_sessions"], 1);
    let m_buckets = sc_json["mainline_buckets"].as_array().unwrap();
    let m_all = m_buckets
        .iter()
        .find(|b| b["key"] == "mainline_all")
        .unwrap();
    assert_eq!(m_all["sample_count"], 2);
    assert_eq!(m_all["upgrade_or_retain_rate_1d"], 1.0);
    assert!(!sc_json["recent_cases"].as_array().unwrap().is_empty());

    // 2-year window (?days=500) works & returns consistent cached result from inline scorecard summary.
    let sc_500 = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/daily-brief/scorecard?days=500")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(sc_500["window_days"], 500);
    assert_eq!(sc_500["evaluated_sessions"], 1);
    assert_eq!(sc_500["minute_sessions"], 0);
    let sc_500_cached = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/daily-brief/scorecard?days=500")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(sc_500, sc_500_cached);

    // Stock search (local cls_concept_board)
    let search_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/stocks/search?q=000158")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let hits = search_json["items"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["security_id"], "000158.SZ");
    assert_eq!(hits[0]["security_name"], "常山北明");

    // Stock X-Ray (reads cls_concept_board + daily_brief.rotation_summary mainline_hits!)
    let xray_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/stocks/000158.SZ/xray?days=60")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(xray_json["security_id"], "000158.SZ");
    assert_eq!(xray_json["concepts"][0]["board_name"], "华为昇腾");
    assert_eq!(xray_json["mainline_hits"].as_array().unwrap().len(), 2);

    // Trading Charter v1.0 stateless ledger audit endpoint
    let ledger_sample = "成交日期\t成交时间\t证券代码\t证券名称\t操作\t成交数量\t成交编号\t成交均价\t成交金额\t余额\t股票余额\t发生金额\t手续费\t印花税\t其他杂费\t资金余额\t合同编号\t市场名称\n\
20261216\t09:33:02\t603728\t鸣志电器\t证券买入\t1000\t1\t60.000\t60000.000\t1000\t1000\t-60006.000\t6.000\t0.000\t0.000\t40000\tC1\t沪Ａ\n\
20261217\t09:36:00\t603728\t鸣志电器\t证券卖出\t1000\t2\t66.000\t66000.000\t0\t0\t65960.000\t7.000\t33.000\t0.000\t105000\tC2\t沪Ａ\n";
    let audit_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/charter/audit-ledger")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "ledger_text": ledger_sample,
                        "stage": 1,
                        "capital": 200000.0,
                        "enrich_market": false
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(audit_resp.status(), StatusCode::OK);
    let audit_json = body_json(audit_resp).await;
    assert_eq!(audit_json["closed_trade_count"], 1);
    assert_eq!(audit_json["severe_violation_trades"], 0);
    assert_eq!(audit_json["trades"][0]["compliant"], true);

    // System capabilities matrix (11 atomic capabilities) & active policy endpoints (RFC-0006/0007)
    // Compact Daily Brief Summary (< 20 KiB, RFC-0009 §3.2) & range-aware cache probe invariance (§4)
    let compact_uri = format!("/api/v2/daily-brief/compact?date={day1}");
    let compact_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&compact_uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(compact_resp.status(), StatusCode::OK);
    let compact_bytes = to_bytes(compact_resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert!(
        compact_bytes.len() < 20 * 1024,
        "compact brief exceeded 20 KiB: {} bytes",
        compact_bytes.len()
    );
    let compact_json: Value = serde_json::from_slice(&compact_bytes).unwrap();
    assert_eq!(compact_json["schema_version"], "dx-brief-compact-v1");
    assert_eq!(compact_json["report_date"], day1.to_string());
    assert!(!compact_json["top_mainlines"].as_array().unwrap().is_empty());

    // Range-aware probe invariance: ingesting a later trading day MUST NOT change historical probe max_ingested.
    let probe_d1_before = store.probe_daily_brief_cache_key(Some(day1)).await.unwrap();
    let mut future_brief = store.get_daily_brief(Some(day2)).await.unwrap();
    let future_day = day2 + chrono::Duration::days(2);
    future_brief.report_date = future_day;
    future_brief.market_session_date = future_day;
    future_brief.is_trading_day = true;
    future_brief.content_hash = dx::domain::daily_brief::compute_brief_hash(&future_brief).unwrap();
    store.persist_daily_brief(&future_brief).await.unwrap();

    let probe_d1_after = store.probe_daily_brief_cache_key(Some(day1)).await.unwrap();
    let probe_latest_after = store.probe_daily_brief_cache_key(None).await.unwrap();
    assert_eq!(
        probe_d1_before.max_ingested, probe_d1_after.max_ingested,
        "historical date cache probe must remain invariant when T+1 is ingested"
    );
    assert_eq!(probe_latest_after.report_date, future_brief.report_date);
    assert!(probe_latest_after.max_ingested > probe_d1_after.max_ingested);
    let cap_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/system/capabilities")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(cap_json["capabilities"].as_array().unwrap().len(), 11);
    let pol_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/system/policy")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(pol_json["policy_version"], "dx-policy-v1");
    assert_eq!(pol_json["policy_hash"].as_str().unwrap().len(), 64);

    // Similar news rejects empty query with 400
    let bad_rag = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/rag/similar-news")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"query":"   "}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_rag.status(), StatusCode::BAD_REQUEST);
}
