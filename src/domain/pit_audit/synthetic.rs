//! Synthetic multi-session dataset generator for offline `dx audit-pit` verification.
use super::{PitAuditDataset, PitAuditReport, audit_daily_brief_pit};
use crate::domain::{
    error::Result,
    market_catalog::{
        CompactDailyBar, ConceptBoardDef, ConceptMemberInfo, EnrichedNewsArticle, IndexDailyBar,
        SectorTrack, SecurityMeta,
    },
    news_enrichment::{
        EnrichedStockLink, EnrichedThemeLink, MatchMethod, NEWS_ENRICHMENT_VERSION,
        NewsEnrichmentRecord, compute_enrichment_hash,
    },
};
use chrono::{Datelike, NaiveDate, TimeZone, Utc};
use std::collections::HashMap;

pub fn build_synthetic_pit_dataset() -> PitAuditDataset {
    let mut open_days = Vec::new();
    let mut d = NaiveDate::from_ymd_opt(2026, 11, 2).expect("valid date");
    while open_days.len() < 16 {
        if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
            open_days.push(d);
        }
        d = d.succ_opt().expect("next date");
    }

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
        let mut px = 18.0 + (si as f64) * 6.0;
        for (di, &day) in open_days.iter().enumerate() {
            let ret = match (si, di % 5) {
                (0, 3 | 4) => 0.10,
                (1, 4) => 0.10,
                (2, 4) => 0.065,
                (3, 2) => 0.199,
                (_, 0) => -0.012,
                _ => 0.015,
            };
            let prev = px;
            px = (prev * (1.0 + ret) * 100.0).round() / 100.0;
            map.insert(
                day,
                CompactDailyBar {
                    open: prev * 1.005,
                    high: px * 1.003,
                    low: prev * 0.992,
                    close: px,
                    adj_factor: 1.0,
                    volume: 1_200_000 + (di as i64) * 50_000,
                    amount: if si < 3 { 2.8e9 } else { 1.9e9 },
                    turnover: Some(7.5 + (si as f64) * 0.8),
                    float_cap_cny: Some(22_000_000_000.0),
                },
            );
        }
        bars_by_sec.insert(sec.code.clone(), map);
    }

    let mut index_bars: HashMap<String, HashMap<NaiveDate, IndexDailyBar>> = HashMap::new();
    let mut sh = HashMap::new();
    for (di, &day) in open_days.iter().enumerate() {
        let px = 3350.0 + (di as f64) * 6.5;
        sh.insert(
            day,
            IndexDailyBar {
                open: px - 3.0,
                high: px + 8.0,
                low: px - 7.0,
                close: px,
                volume: 480_000_000,
                amount: 6.2e11,
            },
        );
    }
    index_bars.insert("000001.SH".into(), sh);

    let cls_boards = vec![
        ConceptBoardDef {
            board_code: "cls82534".into(),
            board_name: "华为昇腾".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                ConceptMemberInfo {
                    code: "000158.SZ".into(),
                    name: "常山北明".into(),
                    is_core: true,
                    weight: 100,
                    assoc_desc: "昇腾算力生态核心伙伴".into(),
                },
                ConceptMemberInfo {
                    code: "002261.SZ".into(),
                    name: "拓维信息".into(),
                    is_core: true,
                    weight: 95,
                    assoc_desc: "昇腾服务器整机核心厂商".into(),
                },
                ConceptMemberInfo {
                    code: "600410.SH".into(),
                    name: "华胜天成".into(),
                    is_core: false,
                    weight: 70,
                    assoc_desc: "智算中心运营与算力集成".into(),
                },
            ],
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls82452".into(),
            board_name: "CPO".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                ConceptMemberInfo {
                    code: "300308.SZ".into(),
                    name: "中际旭创".into(),
                    is_core: true,
                    weight: 100,
                    assoc_desc: "800G/1.6T光模块龙头".into(),
                },
                ConceptMemberInfo {
                    code: "300502.SZ".into(),
                    name: "新易盛".into(),
                    is_core: true,
                    weight: 90,
                    assoc_desc: "高速光模块核心厂商".into(),
                },
                ConceptMemberInfo {
                    code: "300394.SZ".into(),
                    name: "天孚通信".into(),
                    is_core: true,
                    weight: 85,
                    assoc_desc: "高速光引擎供应商".into(),
                },
            ],
            official_index_code: None,
        },
    ];

    let mut articles = Vec::new();
    let mut enrichments = HashMap::new();
    for (di, &day) in open_days.iter().enumerate() {
        for (slot, (hour, level, topic, title, content, b_code, b_name, s_code, s_name)) in [
            (
                10,
                "B",
                "科技",
                format!("工信部印发算力基础设施行动计划第{di}期"),
                "华为昇腾生态与常山北明、拓维信息加速交付智算集群。".to_string(),
                "cls82534",
                "华为昇腾",
                "000158.SZ",
                "常山北明",
            ),
            (
                17,
                "B",
                "通信",
                format!("海外云厂上调1.6T光模块采购指引第{di}期"),
                "中际旭创与新易盛CPO高速光模块订单饱满。".to_string(),
                "cls82452",
                "CPO",
                "300308.SZ",
                "中际旭创",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let pub_dt = chrono_tz::Asia::Shanghai
                .from_local_datetime(&day.and_hms_opt(hour, 15, 0).unwrap())
                .single()
                .unwrap()
                .with_timezone(&Utc);
            let public_id = format!("pit-syn-{di}-{slot}");
            articles.push(EnrichedNewsArticle {
                public_id: public_id.clone(),
                source: "cls".into(),
                published_at: pub_dt,
                title: title.clone(),
                content,
                level: level.into(),
                primary_topic: topic.into(),
            });
            let mut rec = NewsEnrichmentRecord {
                version: NEWS_ENRICHMENT_VERSION.into(),
                public_id: public_id.clone(),
                source: "cls".into(),
                published_at: pub_dt,
                level: level.into(),
                primary_topic: topic.into(),
                title,
                rule_version: NEWS_ENRICHMENT_VERSION.into(),
                semantic_provider: Some("synthetic-pit-audit".into()),
                theme_links: vec![EnrichedThemeLink {
                    board_code: b_code.into(),
                    board_name: b_name.into(),
                    match_method: MatchMethod::RagHybridRerank,
                    relevance_score: Some(0.90),
                    matched_evidence: "synthetic".into(),
                }],
                stock_links: vec![EnrichedStockLink {
                    board_code: b_code.into(),
                    security_id: s_code.into(),
                    security_name: s_name.into(),
                    match_method: MatchMethod::RagHybridRerank,
                    relevance_score: Some(0.88),
                    matched_evidence: "synthetic".into(),
                }],
                signal: None,
                enriched_at: pub_dt,
                content_hash: String::new(),
            };
            rec.content_hash = compute_enrichment_hash(&rec).expect("hash");
            enrichments.insert(public_id, rec);
        }
    }

    PitAuditDataset {
        open_days,
        securities,
        bars_by_sec,
        index_bars,
        cls_boards,
        articles,
        enrichments,
    }
}

/// Run the default self-contained PIT causal audit across `max_cutoffs` historical dates.
pub fn run_synthetic_pit_audit(max_cutoffs: usize) -> Result<PitAuditReport> {
    let ds = build_synthetic_pit_dataset();
    audit_daily_brief_pit(&ds, max_cutoffs)
}
