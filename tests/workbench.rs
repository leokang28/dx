use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use chrono::{NaiveDate, TimeZone, Utc};
use dx::{
    api::router,
    domain::{
        daily_brief::build_daily_linkage_brief,
        market_catalog::{
            CompactDailyBar, ConceptBoardDef, ConceptMemberInfo, EnrichedNewsArticle,
            IndexDailyBar, SectorTrack, SecurityMeta,
        },
        news_enrichment::{
            EnrichedStockLink, EnrichedThemeLink, MatchMethod, NEWS_ENRICHMENT_VERSION,
            NewsEnrichmentRecord, compute_enrichment_hash,
        },
    },
    infrastructure::store::PgStore,
};
use serde_json::Value;
use sqlx::PgPool;
use std::collections::HashMap;
use tower::ServiceExt;

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = to_bytes(resp.into_body(), 4 * 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn sample_open_days() -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut d = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
    while out.len() < 16 {
        use chrono::Datelike;
        if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
            out.push(d);
        }
        d = d.succ_opt().unwrap();
    }
    out
}

#[sqlx::test(migrations = "./migrations")]
async fn end_to_end_daily_brief_rotation_xray_and_enrichment(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let days = sample_open_days();
    let day1 = days[days.len() - 2];
    let day2 = days[days.len() - 1];

    // 1. Seed fine-grained CLS concept boards into `cls_concept_board`.
    let members_ascend = vec![
        ConceptMemberInfo {
            code: "000158.SZ".into(),
            name: "常山北明".into(),
            is_core: true,
            weight: 100,
            assoc_desc: "昇腾算力核心合作伙伴".into(),
        },
        ConceptMemberInfo {
            code: "002261.SZ".into(),
            name: "拓维信息".into(),
            is_core: true,
            weight: 95,
            assoc_desc: "兆瀚昇腾AI服务器核心厂商".into(),
        },
        ConceptMemberInfo {
            code: "600410.SH".into(),
            name: "华胜天成".into(),
            is_core: false,
            weight: 70,
            assoc_desc: "智算中心建设与算力运营".into(),
        },
    ];
    let members_cpo = vec![
        ConceptMemberInfo {
            code: "300308.SZ".into(),
            name: "中际旭创".into(),
            is_core: true,
            weight: 100,
            assoc_desc: "800G/1.6T光模块全球龙头".into(),
        },
        ConceptMemberInfo {
            code: "300502.SZ".into(),
            name: "新易盛".into(),
            is_core: true,
            weight: 90,
            assoc_desc: "高速光模块核心供应商".into(),
        },
        ConceptMemberInfo {
            code: "300394.SZ".into(),
            name: "天孚通信".into(),
            is_core: true,
            weight: 85,
            assoc_desc: "光引擎与高速光器件".into(),
        },
    ];
    store
        .upsert_cls_concept_board("cls82534", "华为昇腾", true, &members_ascend, Utc::now())
        .await
        .unwrap();
    store
        .upsert_cls_concept_board("cls82452", "CPO", true, &members_cpo, Utc::now())
        .await
        .unwrap();

    // 2. Seed async CDC enrichment record in `news_enrichment` and verify PIT window read.
    let pub_dt = chrono_tz::Asia::Shanghai
        .from_local_datetime(&day2.and_hms_opt(16, 30, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let mut rec = NewsEnrichmentRecord {
        version: NEWS_ENRICHMENT_VERSION.into(),
        public_id: "cls-test-001".into(),
        source: "cls".into(),
        published_at: pub_dt,
        level: "B".into(),
        primary_topic: "科技".into(),
        title: "昇腾新一代算力集群正式交付".into(),
        rule_version: NEWS_ENRICHMENT_VERSION.into(),
        semantic_provider: Some("knowledge-platform/hybrid-rerank-v2".into()),
        theme_links: vec![EnrichedThemeLink {
            board_code: "cls82534".into(),
            board_name: "华为昇腾".into(),
            match_method: MatchMethod::RagHybridRerank,
            relevance_score: Some(0.91),
            matched_evidence: "rerank=2.30".into(),
        }],
        stock_links: vec![EnrichedStockLink {
            board_code: "cls82534".into(),
            security_id: "000158.SZ".into(),
            security_name: "常山北明".into(),
            match_method: MatchMethod::RagHybridRerank,
            relevance_score: Some(0.88),
            matched_evidence: "rerank=1.99".into(),
        }],
        signal: None,
        enriched_at: pub_dt,
        content_hash: String::new(),
    };
    rec.content_hash = compute_enrichment_hash(&rec).unwrap();
    store.persist_enrichment_record(&rec).await.unwrap();

    let loaded_enr = store
        .load_news_enrichments_in_window(
            pub_dt - chrono::Duration::hours(2),
            pub_dt + chrono::Duration::hours(1),
        )
        .await
        .unwrap();
    assert_eq!(loaded_enr.len(), 1);
    assert!(loaded_enr.contains_key("cls-test-001"));

    // 3. Build & persist two trading days of sealed DailyLinkageBriefs.
    let securities = vec![
        SecurityMeta {
            code: "000158.SZ".into(),
            name: "常山北明".into(),
            exchange: "SZ".into(),
            industry: "计算机".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2000, 7, 24).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "002261.SZ".into(),
            name: "拓维信息".into(),
            exchange: "SZ".into(),
            industry: "计算机".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2008, 7, 23).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "600410.SH".into(),
            name: "华胜天成".into(),
            exchange: "SH".into(),
            industry: "计算机".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2004, 4, 27).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "300308.SZ".into(),
            name: "中际旭创".into(),
            exchange: "SZ".into(),
            industry: "通信".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2012, 4, 10).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "300502.SZ".into(),
            name: "新易盛".into(),
            exchange: "SZ".into(),
            industry: "通信".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2016, 3, 3).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "300394.SZ".into(),
            name: "天孚通信".into(),
            exchange: "SZ".into(),
            industry: "通信".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2015, 2, 17).unwrap()),
            delist_date: None,
        },
    ];

    let mut bars_by_sec: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    for (si, sec) in securities.iter().enumerate() {
        let mut map = HashMap::new();
        let mut px = 20.0 + (si as f64) * 5.0;
        for (di, &d) in days.iter().enumerate() {
            let ret = if di >= days.len() - 2 && si < 3 {
                if si == 0 { 0.10 } else { 0.06 }
            } else if di >= days.len() - 2 {
                0.015
            } else {
                0.005
            };
            let prev = px;
            px = prev * (1.0 + ret);
            let amt = if di >= days.len() - 2 && si < 3 {
                3.5e9
            } else {
                1.0e9
            };
            map.insert(
                d,
                CompactDailyBar {
                    open: prev * 1.01,
                    high: px * 1.005,
                    low: prev * 0.995,
                    close: px,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: amt,
                    turnover: Some(8.5),
                    float_cap_cny: Some(25_000_000_000.0),
                },
            );
        }
        bars_by_sec.insert(sec.code.clone(), map);
    }

    let mut index_bars: HashMap<String, HashMap<NaiveDate, IndexDailyBar>> = HashMap::new();
    let mut sh_map = HashMap::new();
    for (di, &d) in days.iter().enumerate() {
        let px = 3400.0 + (di as f64) * 4.0;
        sh_map.insert(
            d,
            IndexDailyBar {
                open: px - 2.0,
                high: px + 5.0,
                low: px - 5.0,
                close: px,
                volume: 500_000_000,
                amount: 6.0e11,
            },
        );
    }
    index_bars.insert("000001.SH".into(), sh_map);

    let cls_boards = vec![
        ConceptBoardDef {
            board_code: "cls82534".into(),
            board_name: "华为昇腾".into(),
            track: SectorTrack::ClsConcept,
            members: members_ascend,
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls82452".into(),
            board_name: "CPO".into(),
            track: SectorTrack::ClsConcept,
            members: members_cpo,
            official_index_code: None,
        },
    ];

    let articles = vec![EnrichedNewsArticle {
        public_id: "cls-test-001".into(),
        source: "cls".into(),
        published_at: pub_dt,
        title: "昇腾新一代算力集群正式交付".into(),
        content: "常山北明与拓维信息深度参与昇腾AI算力集群建设。".into(),
        level: "B".into(),
        primary_topic: "科技".into(),
    }];

    for (idx, target) in [day1, day2].into_iter().enumerate() {
        let slice_days = &days[..days.len() - 1 + idx];
        let as_of = chrono_tz::Asia::Shanghai
            .from_local_datetime(&target.and_hms_opt(21, 0, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let brief = build_daily_linkage_brief(
            target,
            target,
            as_of,
            slice_days,
            securities.clone(),
            &bars_by_sec,
            &index_bars,
            cls_boards.clone(),
            &articles,
            &loaded_enr,
        )
        .unwrap();
        store.persist_daily_brief(&brief).await.unwrap();
    }

    // Also persist a non-trading weekend brief reusing `day2` as `market_session_date`
    // to verify P0-1: `/api/v2/daily-brief/rotation` MUST NOT duplicate `day2`!
    let weekend_date = day2 + chrono::Duration::days(1);
    let weekend_as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&weekend_date.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let weekend_brief = build_daily_linkage_brief(
        weekend_date,
        day2,
        weekend_as_of,
        &days,
        securities.clone(),
        &bars_by_sec,
        &index_bars,
        cls_boards.clone(),
        &articles,
        &loaded_enr,
    )
    .unwrap();
    assert!(!weekend_brief.is_trading_day);
    store.persist_daily_brief(&weekend_brief).await.unwrap();

    // 4. Exercise ALL HTTP terminal routes!
    let app = router(store.clone());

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

    // Dual-Gate Scoped Open API + Dynamic OpenAPI Tier A (RFC-0011 §2)
    let oa_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/openapi.json?tier=a")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(oa_json["openapi"], "3.1.0");
    assert_eq!(
        oa_json["paths"]["/api/v2/daily-brief/compact"]["get"]["x-required-scope"],
        "read:brief"
    );

    // Register a scoped `dxmcp_` token (read:brief only, rate limit = 2/min).
    let (mcp_plain, mcp_stored) = dx::api::open_gateway::generate_api_token(
        dx::api::open_gateway::TokenKind::Mcp,
        "test-mcp",
        vec!["read:brief".into()],
        Some(2),
    )
    .unwrap();
    store.open_api_gateway().register_inline_token(mcp_stored);

    // Gate 1: dxmcp_ with proxy forwarding header MUST be blocked with 403 BEFORE token check!
    let proxied_mcp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v2/daily-brief/compact")
                .header("authorization", format!("Bearer {mcp_plain}"))
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(proxied_mcp.status(), StatusCode::FORBIDDEN);

    // Gate 1: public IP under default local_only=true MUST be blocked with 403 BEFORE token check!
    let mut pub_req = Request::builder()
        .uri("/api/v2/daily-brief/compact")
        .header("authorization", "Bearer dx_nonexistent_public_probe")
        .body(Body::empty())
        .unwrap();
    pub_req
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [203, 0, 113, 55],
            44321,
        ))));
    let pub_resp = app.clone().oneshot(pub_req).await.unwrap();
    assert_eq!(pub_resp.status(), StatusCode::FORBIDDEN);

    // Gate 2: invalid token on loopback -> 401
    let bad_tok = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v2/daily-brief/compact")
                .header("authorization", "Bearer dx_invalid_token_xyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_tok.status(), StatusCode::UNAUTHORIZED);

    // Gate 2: valid token missing `read:rag` calling /api/v2/rag/similar-news -> 403
    let wrong_scope = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/rag/similar-news")
                .header("authorization", format!("Bearer {mcp_plain}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"query":"昇腾"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_scope.status(), StatusCode::FORBIDDEN);

    // Gate 2: allowed calls succeed with X-RateLimit-* headers, 3rd call hits 429 + Retry-After!
    for expected_rem in ["1", "0"] {
        let ok_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/daily-brief/compact")
                    .header("authorization", format!("Bearer {mcp_plain}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);
        assert_eq!(ok_resp.headers().get("x-ratelimit-limit").unwrap(), "2");
        assert_eq!(
            ok_resp.headers().get("x-ratelimit-remaining").unwrap(),
            expected_rem
        );
    }
    let limited = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v2/daily-brief/compact")
                .header("authorization", format!("Bearer {mcp_plain}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(limited.headers().contains_key("retry-after"));

    // Fact-driven AI NDJSON streaming brief commentary (RFC-0011 §4.1-4.2)
    let ai_brief_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/ai/brief-commentary")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "date": day2.to_string() }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ai_brief_resp.status(), StatusCode::OK);
    assert!(
        ai_brief_resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("application/x-ndjson")
    );
    let ai_brief_raw = String::from_utf8(
        to_bytes(ai_brief_resp.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let ai_frames: Vec<Value> = ai_brief_raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(ai_frames[0]["type"], "meta");
    assert_eq!(ai_frames[0]["compliance_guardrail"], true);
    assert!(ai_frames.iter().any(|f| f["type"] == "delta"));
    assert_eq!(ai_frames.last().unwrap()["type"], "done");

    // Asymmetric HITL ledger coach (RFC-0011 §4.3): rejected without fresh nonce, succeeds once, rejects replay!
    let coach_summary = serde_json::json!({
        "stage": 1,
        "stage_name": "Stage 1 (验证期·3成)",
        "date_range": "2026-12-16 ~ 2026-12-17",
        "closed_trade_count": 1,
        "all_gates_passed": false,
        "verdict": "笔数不足30笔",
        "compliant_count": 1,
        "violated_count": 0,
        "severe_violation_trades": 0,
        "severe_violation_rate": 0.0,
        "compliant_win_rate": 1.0,
        "compliant_profit_factor": null,
        "violated_win_rate": null,
        "violated_profit_factor": null,
        "gate_summaries": [],
        "top_violations": [],
        "time_window_stats": [],
        "entry_style_stats": []
    });
    let rejected_no_nonce = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/ai/ledger-coach")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "confirm_nonce": "",
                        "summary": coach_summary
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rejected_no_nonce.status(), StatusCode::BAD_REQUEST);

    let tok_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v2/ai/ledger-coach/confirm-token")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "summary": coach_summary }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let nonce = tok_json["confirm_nonce"].as_str().unwrap().to_string();
    assert!(nonce.starts_with("hitl_"));

    let coach_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/ai/ledger-coach")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "confirm_nonce": nonce,
                        "summary": coach_summary
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(coach_ok.status(), StatusCode::OK);
    let coach_raw = String::from_utf8(
        to_bytes(coach_ok.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let coach_frames: Vec<Value> = coach_raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(coach_frames[0]["type"], "meta");
    assert_eq!(coach_frames[0]["mode"], "ledger_coach");
    assert_eq!(coach_frames.last().unwrap()["type"], "done");

    // Replaying the exact same confirm_nonce MUST fail closed!
    let replay_resp = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/ai/ledger-coach")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "confirm_nonce": nonce,
                        "summary": coach_summary
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(replay_resp.status(), StatusCode::BAD_REQUEST);
}
