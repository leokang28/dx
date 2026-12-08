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

    // 4. Exercise ALL HTTP terminal routes!
    let app = router(store);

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

    // Daily brief list (pure scalar scan)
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
    assert_eq!(items[0]["top_concept"], "华为昇腾");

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
    assert!(latest_json["top_hot_concepts"][0]["trap"]["verdict"].is_string());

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

    // Similar news rejects empty query with 400
    let bad_rag = app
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
