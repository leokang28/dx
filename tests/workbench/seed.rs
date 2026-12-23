use chrono::{NaiveDate, TimeZone, Utc};
use dx::{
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
use std::collections::HashMap;

pub(crate) async fn seed_workbench_fixture(
    store: &PgStore,
    days: &[NaiveDate],
    day1: NaiveDate,
    day2: NaiveDate,
) -> NaiveDate {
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
        days,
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
    weekend_date
}
