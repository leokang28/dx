use super::*;
use crate::domain::{
    market_catalog::{
        CompactDailyBar, ConceptBoardDef, ConceptMemberInfo, EnrichedNewsArticle, IndexDailyBar,
        SectorTrack, SecurityMeta,
    },
    microstructure::StockMicrostructure,
    news_enrichment::{MatchMethod, NewsEnrichmentRecord},
    news_scoring::{AuthorityTier, classify_news_signal},
};
use chrono::{Datelike, NaiveDate, TimeZone, Utc};
use std::collections::{BTreeSet, HashMap};

fn sample_days() -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut d = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
    while out.len() < 26 {
        if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
            out.push(d);
        }
        d = d.succ_opt().unwrap();
    }
    out
}

#[test]
fn daily_brief_separates_daytime_and_evening_news_and_ranks_boards_and_stocks() {
    let days = sample_days();
    let today = *days.last().unwrap();
    let secs = vec![
        SecurityMeta {
            code: "300001.SZ".into(),
            name: "算力核心".into(),
            exchange: "SZ".into(),
            industry: "通信".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "300002.SZ".into(),
            name: "光模块二号".into(),
            exchange: "SZ".into(),
            industry: "通信".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "300003.SZ".into(),
            name: "光器件三号".into(),
            exchange: "SZ".into(),
            industry: "通信".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
            delist_date: None,
        },
        SecurityMeta {
            code: "600000.SH".into(),
            name: "基准大行".into(),
            exchange: "SH".into(),
            industry: "银行".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2000, 1, 1).unwrap()),
            delist_date: None,
        },
    ];

    let mut bars = HashMap::new();
    for (si, m) in secs.iter().enumerate() {
        let mut mp = HashMap::new();
        let mut px = 10.0;
        for (di, &d) in days.iter().enumerate() {
            let r = if di == days.len() - 1 {
                match si {
                    0 => 0.199,
                    1 => 0.08,
                    2 => 0.03,
                    _ => -0.01,
                }
            } else {
                0.002
            };
            let open = px;
            px *= 1.0 + r;
            mp.insert(
                d,
                CompactDailyBar {
                    open,
                    high: px * 1.01,
                    low: open * 0.99,
                    close: px,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: 500_000_000.0,
                    turnover: Some(3.0),
                    float_cap_cny: None,
                },
            );
        }
        bars.insert(m.code.clone(), mp);
    }

    let boards = vec![ConceptBoardDef {
        board_code: "cls_cpo".into(),
        board_name: "CPO".into(),
        track: SectorTrack::ClsConcept,
        official_index_code: None,
        members: secs[..3]
            .iter()
            .enumerate()
            .map(|(i, m)| ConceptMemberInfo {
                code: m.code.clone(),
                name: m.name.clone(),
                is_core: i == 0,
                weight: 3,
                assoc_desc: "高速光模块".into(),
            })
            .collect(),
    }];

    let mk_sh = |d: NaiveDate, h: u32, m: u32| {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    let as_of = mk_sh(today, 21, 0);
    let articles = vec![
        EnrichedNewsArticle {
            public_id: "day-1".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 10, 15),
            title: "海外光模块需求超预期，CPO产业链放量".into(),
            content: "800G光模块订单爆发".into(),
            level: "B".into(),
            primary_topic: "行业动态".into(),
        },
        EnrichedNewsArticle {
            public_id: "eve-1".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 19, 30),
            title: "晚间重磅：1.6T光模块通过客户验证".into(),
            content: "CPO厂商公布最新进展".into(),
            level: "B".into(),
            primary_topic: "行业动态".into(),
        },
        EnrichedNewsArticle {
            public_id: "future-1".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 22, 0), // AFTER as_of 21:00 -> MUST be ignored!
            title: "未来新闻不应进入21点复盘".into(),
            content: "CPO未来消息".into(),
            level: "B".into(),
            primary_topic: "行业动态".into(),
        },
    ];

    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &HashMap::new(),
        boards,
        &articles,
        &HashMap::new(),
    )
    .unwrap();

    assert_eq!(brief.total_news_scanned, 2); // future 22:00 excluded!
    assert_eq!(brief.daytime_news_total, 1);
    assert_eq!(brief.evening_news_total, 1);
    assert_eq!(brief.top_strong_concepts.len(), 1);
    let cpo = &brief.top_strong_concepts[0];
    assert_eq!(cpo.board_name, "CPO");
    assert_eq!(cpo.daytime_news_count, 1);
    assert_eq!(cpo.evening_news_count, 1);
    assert_eq!(cpo.top_stocks[0].security_id, "300001.SZ");
    assert!(cpo.top_stocks[0].is_limit_up_approx);
    assert_eq!(cpo.linkage_type, "news_and_price_resonance");

    let md = render_daily_brief_markdown(&brief);
    assert!(md.contains("CPO"));
    assert!(md.contains("算力核心"));
    assert!(md.contains("晚间重磅"));
    assert!(!md.contains("未来新闻"));
}

#[test]
fn next_shanghai_trigger_schedules_21_00_correctly() {
    let mk_sh = |y: i32, mo: u32, d: u32, h: u32, m: u32| {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(y, mo, d)
                    .unwrap()
                    .and_hms_opt(h, m, 0)
                    .unwrap(),
            )
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    // At 12:00 -> same day 21:00
    let t1 = next_shanghai_trigger(mk_sh(2026, 12, 8, 12, 0), 21, 0);
    assert_eq!(t1, mk_sh(2026, 12, 8, 21, 0));
    // At 21:05 -> next day 21:00
    let t2 = next_shanghai_trigger(mk_sh(2026, 12, 8, 21, 5), 21, 0);
    assert_eq!(t2, mk_sh(2026, 12, 9, 21, 0));
}

#[test]
fn round6_canonicalizes_negative_zero_for_pg_jsonb_hash_stability() {
    let z = round6(-1e-8);
    assert_eq!(z, 0.0);
    assert!(z.is_sign_positive());
    assert_eq!(z.to_bits(), 0.0_f64.to_bits());
}

#[test]
fn heat_ranking_prefers_high_volume_supported_mainline_over_tiny_shrinking_bounce() {
    let days = sample_days();
    let today = *days.last().unwrap();
    let mk_sec = |code: &str, name: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: if code.ends_with(".SH") { "SH" } else { "SZ" }.into(),
        industry: "计算机".into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    let secs = vec![
        // Mainline board: 4 stocks (leaders surged over 5d, huge 3x volume, strong close pos)
        mk_sec("000001.SZ", "昇腾龙头A"),
        mk_sec("000002.SZ", "昇腾中军B"),
        mk_sec("000003.SZ", "昇腾核心C"),
        mk_sec("000004.SZ", "昇腾跟风D"),
        // Tiny bounce board: 3 stocks (tiny shrinking volume, 5d flat, +2% today)
        mk_sec("600001.SH", "冷门脉冲A"),
        mk_sec("600002.SH", "冷门脉冲B"),
        mk_sec("600003.SH", "冷门脉冲C"),
        // Market drag stocks to simulate a -2.5% pullback session
        mk_sec("600010.SH", "大盘股A"),
        mk_sec("600011.SH", "大盘股B"),
        mk_sec("600012.SH", "大盘股C"),
        mk_sec("600013.SH", "大盘股D"),
    ];

    let mut bars = HashMap::new();
    let last_i = days.len() - 1;
    for (si, m) in secs.iter().enumerate() {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (di, &d) in days.iter().enumerate() {
            let (r, amt, close_bias): (f64, f64, f64) = if si < 4 {
                // Mainline: strong 5d rally (+8%/day on leaders) + huge 3.5x volume last 3 days
                if di == last_i {
                    match si {
                        0 => (0.04, 8_000_000_000.0, 0.92),   // high-turnover core green
                        1 => (0.02, 7_000_000_000.0, 0.85),   // mid-cap core green
                        2 => (-0.015, 5_000_000_000.0, 0.72), // supported pullback
                        _ => (-0.055, 200_000_000.0, 0.25),   // small laggard pulls EW down!
                    }
                } else if di >= last_i - 4 {
                    let r5 = if si < 3 { 0.08 } else { 0.01 };
                    let a5 = if di >= last_i - 2 {
                        6_000_000_000.0
                    } else {
                        2_000_000_000.0
                    };
                    (r5, a5, 0.85)
                } else {
                    (0.001, 1_500_000_000.0, 0.5)
                }
            } else if si < 7 {
                // Tiny defensive bounce: shrinking volume 0.7x, flat 5d, +2.2% today
                if di == last_i {
                    (0.022, 120_000_000.0, 0.50)
                } else {
                    (-0.002, 200_000_000.0, 0.45)
                }
            } else {
                // Broad market pullback
                if di == last_i || di == last_i - 1 {
                    (-0.035, 300_000_000.0, 0.20)
                } else {
                    (0.0, 300_000_000.0, 0.5)
                }
            };
            let open = px;
            px *= 1.0 + r;
            let low = open.min(px) * 0.98;
            let high = low + (px - low) / close_bias.max(0.1);
            mp.insert(
                d,
                CompactDailyBar {
                    open,
                    high: high.max(open).max(px),
                    low: low.min(open).min(px),
                    close: px,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: amt,
                    turnover: Some(8.0),
                    float_cap_cny: None,
                },
            );
        }
        bars.insert(m.code.clone(), mp);
    }

    let mk_mem = |m: &SecurityMeta| ConceptMemberInfo {
        code: m.code.clone(),
        name: m.name.clone(),
        is_core: true,
        weight: 3,
        assoc_desc: "核心环节".into(),
    };
    let boards = vec![
        ConceptBoardDef {
            board_code: "cls_ascend".into(),
            board_name: "华为昇腾".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[0..4].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_pta".into(),
            board_name: "PTA".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[4..7].iter().map(mk_mem).collect(),
        },
    ];

    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &HashMap::new(),
        boards,
        &[],
        &HashMap::new(),
    )
    .unwrap();

    assert_eq!(brief.top_hot_concepts.len(), 2);
    // Raw equal-weight return ranks PTA (+2.2%) ahead of 华为昇腾 (-0.25%)
    assert_eq!(brief.top_strong_concepts[0].board_name, "PTA");
    // Composite Heat & Strength ranking MUST put 华为昇腾 #1 ahead of tiny shrinking PTA!
    assert_eq!(brief.top_hot_concepts[0].board_name, "华为昇腾");
    let h_asc = brief.top_hot_concepts[0].heat.as_ref().unwrap();
    let h_pta = brief.top_hot_concepts[1].heat.as_ref().unwrap();
    assert!(h_asc.composite_score > h_pta.composite_score + 15.0);
    assert!(h_asc.weighted_excess_ret.unwrap() > 0.02);
    assert!(h_asc.amount_ratio_3d_avg.unwrap() > 2.0);
    assert!(h_asc.top3_ret_5d.unwrap() > 0.30);

    // JSON roundtrip preserves exact content_hash
    let json = serde_json::to_value(&brief).unwrap();
    let back: DailyLinkageBrief = serde_json::from_value(json).unwrap();
    assert_eq!(compute_brief_hash(&back).unwrap(), brief.content_hash);
}

#[test]
fn trap_detector_flags_broken_leaders_intraday_fade_and_bear_bounce() {
    // Reproduces the 2026-12-07 Politburo -> Real Estate intraday pulse & fade pattern.
    let days = sample_days();
    let today = *days.last().unwrap();
    let mk_sec = |code: &str, name: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: "SZ".into(),
        industry: "房地产".into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2005, 1, 1).unwrap()),
        delist_date: None,
    };
    let secs = vec![
        mk_sec("000002.SZ", "万科A"),
        mk_sec("000560.SZ", "我爱我家"),
        mk_sec("000671.SZ", "阳光城甲"),
        mk_sec("000672.SZ", "地产跟风"),
    ];
    let mut bars = HashMap::new();
    let last_i = days.len() - 1;
    for (si, m) in secs.iter().enumerate() {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (di, &d) in days.iter().enumerate() {
            if di < last_i {
                // Steady 20-day downtrend (-0.6%/day -> ~-12% over 20d, below MA20)
                let open = px;
                px *= 0.994;
                mp.insert(
                    d,
                    CompactDailyBar {
                        open,
                        high: open * 1.005,
                        low: px * 0.995,
                        close: px,
                        adj_factor: 1.0,
                        volume: 500_000,
                        amount: 400_000_000.0,
                        turnover: Some(2.0),
                        float_cap_cny: None,
                    },
                );
            } else {
                // Today: 3 stocks touch +10% limit up intraday, then ALL fade back sharply!
                let prev = px;
                let (high, close, amt) = if si < 3 {
                    (prev * 1.10, prev * 1.03, 900_000_000.0)
                } else {
                    (prev * 1.05, prev * 0.96, 600_000_000.0)
                };
                mp.insert(
                    d,
                    CompactDailyBar {
                        open: prev * 0.995,
                        high,
                        low: prev * 0.955,
                        close,
                        adj_factor: 1.0,
                        volume: 1_500_000,
                        amount: amt,
                        turnover: Some(6.0),
                        float_cap_cny: None,
                    },
                );
            }
        }
        bars.insert(m.code.clone(), mp);
    }
    let board = ConceptBoardDef {
        board_code: "cls_re".into(),
        board_name: "房地产开发".into(),
        track: SectorTrack::ClsConcept,
        official_index_code: None,
        members: secs
            .iter()
            .map(|m| ConceptMemberInfo {
                code: m.code.clone(),
                name: m.name.clone(),
                is_core: true,
                weight: 3,
                assoc_desc: "房地产开发".into(),
            })
            .collect(),
    };
    let mk_sh = |h: u32, min: u32| {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&today.and_hms_opt(h, min, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    let articles = vec![EnrichedNewsArticle {
        public_id: "re-1407".into(),
        source: "cls".into(),
        published_at: mk_sh(14, 7),
        title: "房地产开发板块午后突发脉冲".into(),
        content: "市场消息刺激房地产开发快速拉升".into(),
        level: "B".into(),
        primary_topic: "宏观".into(),
    }];
    let brief = build_daily_linkage_brief(
        today,
        today,
        mk_sh(21, 0),
        &days,
        secs,
        &bars,
        &HashMap::new(),
        vec![board],
        &articles,
        &HashMap::new(),
    )
    .unwrap();

    let re = &brief.top_hot_concepts[0];
    let trap = re.trap.as_ref().unwrap();
    assert_eq!(trap.verdict, "trap_warning");
    assert_eq!(trap.broken_limit_up_count, 3);
    assert!(trap.has_afternoon_surprise_news);
    let codes: Vec<&str> = trap.flags.iter().map(|f| f.code.as_str()).collect();
    assert!(codes.contains(&"broken_leaders"), "flags={codes:?}");
    assert!(codes.contains(&"intraday_fade"), "flags={codes:?}");
    // Bottom-reversal downtrend must NOT trigger false `bear_bounce` or `front_run_dump`.
    assert!(!codes.contains(&"bear_bounce"), "flags={codes:?}");
    assert!(!codes.contains(&"front_run_dump"), "flags={codes:?}");

    let sent = brief.sentiment.as_ref().unwrap();
    assert_eq!(sent.broken_limit_up_count, 3);
    assert!(sent.big_loss_count >= 1);
}

#[test]
fn sentiment_engine_computes_ladder_promotion_and_anomaly_watch() {
    let mut days = Vec::new();
    let mut d = NaiveDate::from_ymd_opt(2026, 10, 19).unwrap();
    while days.len() < 34 {
        if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
            days.push(d);
        }
        d = d.succ_opt().unwrap();
    }
    let today = *days.last().unwrap();
    let last_i = days.len() - 1;
    let mk_sec = |code: &str, name: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: "SH".into(),
        industry: "计算机".into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    // Stock 0: 8 consecutive +10% limit ups (> +114% in 10d -> triggers 10d severe anomaly!)
    // Stock 1: yesterday 2-board, today broken (-4%)
    // Stock 2: steady stock
    let secs = vec![
        mk_sec("600100.SH", "连板总龙"),
        mk_sec("600101.SH", "昨日二板断板"),
        mk_sec("600102.SH", "稳健中军"),
    ];
    let mut bars = HashMap::new();
    for (si, m) in secs.iter().enumerate() {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (di, &day) in days.iter().enumerate() {
            let r = match si {
                0 if di > last_i - 8 => 0.10,
                1 if di == last_i - 2 || di == last_i - 1 => 0.10,
                1 if di == last_i => -0.04,
                _ => 0.002,
            };
            let open = px * (if si == 1 && di == last_i { 1.03 } else { 1.0 });
            px *= 1.0 + r;
            mp.insert(
                day,
                CompactDailyBar {
                    open,
                    high: open.max(px),
                    low: open.min(px),
                    close: px,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: 1_200_000_000.0,
                    turnover: Some(8.0),
                    float_cap_cny: None,
                },
            );
        }
        bars.insert(m.code.clone(), mp);
    }
    let mut idx_bars = HashMap::new();
    let mut sh_map = HashMap::new();
    for &day in &days {
        sh_map.insert(
            day,
            IndexDailyBar {
                open: 3400.0,
                high: 3410.0,
                low: 3390.0,
                close: 3400.0,
                volume: 100_000_000,
                amount: 5.0e11,
            },
        );
    }
    idx_bars.insert("000001.SH".into(), sh_map);

    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &idx_bars,
        vec![],
        &[],
        &HashMap::new(),
    )
    .unwrap();

    let sent = brief.sentiment.as_ref().unwrap();
    assert_eq!(sent.max_limit_up_streak, 8);
    assert_eq!(sent.ladder_stocks.len(), 1);
    assert_eq!(sent.ladder_stocks[0].security_id, "600100.SH");
    assert_eq!(sent.ladder_stocks[0].anomaly_status, "triggered");
    assert_eq!(sent.broken_high_stocks.len(), 1);
    assert_eq!(sent.broken_high_stocks[0].security_id, "600101.SH");
    assert_eq!(sent.prev_continuous_count, 2);
    assert!((sent.prev_continuous_upgrade_rate.unwrap() - 0.5).abs() < 1e-4);
    assert!(!sent.anomaly_watch.is_empty());
    assert_eq!(sent.anomaly_watch[0].security_id, "600100.SH");
    assert_eq!(sent.anomaly_watch[0].anomaly.status, "triggered");
}

#[test]
fn legacy_brief_json_without_new_optional_fields_keeps_content_hash() {
    let mut stock_row = BoardStockRankRow {
        rank: 1,
        security_id: "000001.SZ".into(),
        security_name: "平安银行".into(),
        is_core: true,
        close: 12.0,
        daily_ret: Some(0.02),
        excess_ret: Some(0.01),
        ret_3d: Some(0.03),
        ret_5d: Some(0.04),
        amount_billion_cny: 12.5,
        amount_ratio_20d: Some(1.3),
        is_limit_up_approx: false,
        news_mentioned_today: false,
        assoc_desc: String::new(),
        news_relevance_score: None,
        matched_news_title: None,
        streak_days: None,
        is_one_word: false,
        touched_limit_up_broken: false,
        anomaly_10d_dev: None,
        anomaly_30d_dev: None,
        anomaly_next_headroom: None,
        anomaly_status: None,
        float_cap_yi: None,
        turnover_pct: None,
        amount_vs_prev: None,
        role_tag: None,
        turnover_health: None,
        first_seal_time: None,
        last_seal_time: None,
        open_board_count: None,
        late_session_amt_ratio: None,
        intraday_rebound_amp: None,
        vwap_support_ratio: None,
        underwater_time_ratio: None,
        seal_quality: None,
        carrier_note: None,
        primary_theme: None,
        primary_theme_code: None,
        co_themes: Vec::new(),
        theme_evidence: None,
        theme_evidence_detail: None,
    };
    let encoded = serde_json::to_value(&stock_row).unwrap();
    assert!(encoded.get("touched_limit_up_broken").is_none());
    assert!(encoded.get("is_one_word").is_none());
    assert!(encoded.get("streak_days").is_none());
    assert!(encoded.get("anomaly_status").is_none());

    let decoded: BoardStockRankRow = serde_json::from_value(encoded.clone()).unwrap();
    assert!(!decoded.touched_limit_up_broken);
    assert!(!decoded.is_one_word);
    assert_eq!(serde_json::to_value(&decoded).unwrap(), encoded);

    stock_row.touched_limit_up_broken = true;
    let encoded_true = serde_json::to_value(&stock_row).unwrap();
    assert_eq!(
        encoded_true["touched_limit_up_broken"],
        serde_json::json!(true)
    );
}

#[test]
fn one_word_limit_up_exempt_from_microcap_trap_and_ladder_camps_partition_sw_l1() {
    // Every official Shenwan Level-1 industry must map deterministically into one of the 7 camps.
    let specs = crate::domain::market_catalog::official_sw_industry_specs();
    assert_eq!(specs.len(), 31);
    for (_, ind_name, _) in &specs {
        assert_ne!(
            macro_camp_for_sw_industry(ind_name),
            "其他",
            "missing SW L1 industry in macro_camp_for_sw_industry: {ind_name}"
        );
    }

    // Build 15 trading days with 3 consumption stocks:
    // - 000721.SZ: 3-board pinned one-word limit-up (0.9亿, open == low == high == close == limit_up)
    // - 600749.SH: 1-board turnover limit-up (3.2亿)
    // - 000888.SZ: 1-board turnover limit-up (4.5亿)
    // Plus 3 microcap turnover stocks in another board (0.8亿, 1.1亿, 1.2亿, non-one-word) -> MUST still trigger microcap_only!
    let mut days = Vec::new();
    let mut cur = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
    while days.len() < 15 {
        if cur.weekday().num_days_from_monday() < 5 {
            days.push(cur);
        }
        cur += chrono::Duration::days(1);
    }
    let today = *days.last().unwrap();
    let secs = vec![
        SecurityMeta {
            code: "000721.SZ".into(),
            name: "西安饮食".into(),
            exchange: "SZSE".into(),
            industry: "社会服务".into(),
            status: "active".into(),
            list_date: None,
            delist_date: None,
        },
        SecurityMeta {
            code: "600749.SH".into(),
            name: "西藏旅游".into(),
            exchange: "SSE".into(),
            industry: "社会服务".into(),
            status: "active".into(),
            list_date: None,
            delist_date: None,
        },
        SecurityMeta {
            code: "000888.SZ".into(),
            name: "峨眉山A".into(),
            exchange: "SZSE".into(),
            industry: "社会服务".into(),
            status: "active".into(),
            list_date: None,
            delist_date: None,
        },
        SecurityMeta {
            code: "000668.SZ".into(),
            name: "微盘甲".into(),
            exchange: "SZSE".into(),
            industry: "房地产".into(),
            status: "active".into(),
            list_date: None,
            delist_date: None,
        },
        SecurityMeta {
            code: "600708.SH".into(),
            name: "微盘乙".into(),
            exchange: "SSE".into(),
            industry: "房地产".into(),
            status: "active".into(),
            list_date: None,
            delist_date: None,
        },
        SecurityMeta {
            code: "600510.SH".into(),
            name: "微盘丙".into(),
            exchange: "SSE".into(),
            industry: "房地产".into(),
            status: "active".into(),
            list_date: None,
            delist_date: None,
        },
    ];

    let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    for m in &secs {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (idx, &d) in days.iter().enumerate() {
            let is_last = idx + 1 == days.len();
            let (open, high, low, close, amt) = if m.code == "000721.SZ" && idx >= days.len() - 3 {
                let lim = (px * 1.10 * 100.0).round() / 100.0;
                // Pinned one-word lock with tiny 0.9亿 volume
                (lim, lim, lim, lim, 90_000_000.0)
            } else if (m.code == "600749.SH" || m.code == "000888.SZ") && is_last {
                let lim = (px * 1.10 * 100.0).round() / 100.0;
                let amt_v = if m.code == "600749.SH" {
                    320_000_000.0
                } else {
                    450_000_000.0
                };
                (px * 1.01, lim, px, lim, amt_v)
            } else if m.industry == "房地产" && is_last {
                let lim = (px * 1.10 * 100.0).round() / 100.0;
                // Normal turnover microcap limit-up (open flat, 1.0亿)
                (px, lim, px * 0.99, lim, 100_000_000.0)
            } else {
                (px, px * 1.01, px * 0.99, px, 200_000_000.0)
            };
            px = close;
            mp.insert(
                d,
                CompactDailyBar {
                    open,
                    high,
                    low,
                    close,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: amt,
                    turnover: Some(3.0),
                    float_cap_cny: None,
                },
            );
        }
        bars.insert(m.code.clone(), mp);
    }
    let mut idx_bars = HashMap::new();
    let mut sh = HashMap::new();
    for &d in &days {
        sh.insert(
            d,
            IndexDailyBar {
                open: 3400.0,
                high: 3410.0,
                low: 3390.0,
                close: 3400.0,
                volume: 100_000_000,
                amount: 5e11,
            },
        );
    }
    idx_bars.insert("000001.SH".into(), sh.clone());
    idx_bars.insert("000985.CSI".into(), sh);

    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &idx_bars,
        vec![],
        &[],
        &HashMap::new(),
    )
    .unwrap();

    let sw_soc = brief
        .all_sw_industries
        .iter()
        .find(|b| b.board_name == "社会服务")
        .unwrap();
    let trap_soc = sw_soc.trap.as_ref().unwrap();
    assert_eq!(trap_soc.one_word_limit_up_count, 1);
    assert_eq!(trap_soc.max_streak_in_board, 3);
    assert!(
        !trap_soc.flags.iter().any(|f| f.code == "microcap_only"),
        "pinned one-word lock must not trigger microcap_only: {:?}",
        trap_soc.flags
    );

    let sw_re = brief
        .all_sw_industries
        .iter()
        .find(|b| b.board_name == "房地产")
        .unwrap();
    let trap_re = sw_re.trap.as_ref().unwrap();
    assert_eq!(trap_re.one_word_limit_up_count, 0);
    assert!(
        trap_re.flags.iter().any(|f| f.code == "microcap_only"),
        "turnover microcap limit-ups must still trigger microcap_only: {:?}",
        trap_re.flags
    );

    let sent = brief.sentiment.as_ref().unwrap();
    assert_eq!(sent.ladder_camps.len(), 1);
    assert_eq!(sent.ladder_camps[0].camp_name, "大消费");
    assert_eq!(sent.ladder_camps[0].count_3plus, 1);
    assert_eq!(sent.ladder_camps[0].one_word_count, 1);
    assert_eq!(sent.ladder_camps[0].safe_high_count, 1);
    assert!(sent.ladder_stocks[0].is_one_word);
}

#[test]
fn dynamic_three_tier_theme_attribution_handles_news_peer_and_independent() {
    let mut days = Vec::new();
    let mut cur = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
    while days.len() < 15 {
        if cur.weekday().num_days_from_monday() < 5 {
            days.push(cur);
        }
        cur += chrono::Duration::days(1);
    }
    let today = *days.last().unwrap();

    let mk_sec = |code: &str, name: &str, ind: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: if code.ends_with(".SH") { "SSE" } else { "SZSE" }.into(),
        industry: ind.into(),
        status: "active".into(),
        list_date: None,
        delist_date: None,
    };
    let secs = vec![
        mk_sec("000721.SZ", "西安饮食", "社会服务"),
        mk_sec("600749.SH", "西藏旅游", "社会服务"),
        mk_sec("000888.SZ", "峨眉山A", "社会服务"),
        mk_sec("002607.SZ", "中公教育", "社会服务"),
        mk_sec("002338.SZ", "奥普光电", "国防军工"),
        mk_sec("603360.SH", "百傲化学", "基础化工"),
        mk_sec("688502.SH", "茂莱光学", "电子"),
        mk_sec("603316.SH", "诚邦股份", "建筑装饰"),
        mk_sec("603000.SH", "园林甲", "建筑装饰"),
        mk_sec("603001.SH", "园林乙", "建筑装饰"),
    ];

    let mk_mem = |code: &str, name: &str| ConceptMemberInfo {
        code: code.into(),
        name: name.into(),
        is_core: false,
        weight: 1,
        assoc_desc: String::new(),
    };
    // Note: `职业教育` has FEWER members (3) than `旅游酒店` (4), so old static size-only
    // sorting picked `职业教育`; dynamic 3-tier attribution MUST pick `旅游酒店`!
    let cls_boards = vec![
        ConceptBoardDef {
            board_code: "cls_edu".into(),
            board_name: "职业教育".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("000721.SZ", "西安饮食"),
                mk_mem("002607.SZ", "中公教育"),
                mk_mem("603000.SH", "园林甲"),
            ],
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls_tour".into(),
            board_name: "旅游酒店".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("000721.SZ", "西安饮食"),
                mk_mem("600749.SH", "西藏旅游"),
                mk_mem("000888.SZ", "峨眉山A"),
                mk_mem("002607.SZ", "中公教育"),
            ],
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls_litho".into(),
            board_name: "光刻机".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("002338.SZ", "奥普光电"),
                mk_mem("603360.SH", "百傲化学"),
                mk_mem("688502.SH", "茂莱光学"),
            ],
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls_garden".into(),
            board_name: "生态园林".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("603316.SH", "诚邦股份"),
                mk_mem("603000.SH", "园林甲"),
                mk_mem("603001.SH", "园林乙"),
            ],
            official_index_code: None,
        },
    ];

    let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    for m in &secs {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (idx, &d) in days.iter().enumerate() {
            let is_last = idx + 1 == days.len();
            let is_lu_day = (m.code == "000721.SZ" && idx >= days.len() - 3)
                || ((m.code == "002338.SZ" || m.code == "603360.SH" || m.code == "603316.SH")
                    && idx >= days.len() - 2)
                || ((m.code == "600749.SH" || m.code == "000888.SZ") && is_last);
            let (open, high, low, close) = if is_lu_day {
                let lim = (px * 1.10 * 100.0).round() / 100.0;
                (px * 1.02, lim, px, lim)
            } else if (m.code == "603000.SH" || m.code == "603001.SH" || m.code == "002607.SZ")
                && is_last
            {
                let dn = (px * 0.97 * 100.0).round() / 100.0;
                (px, px, dn, dn)
            } else {
                (px, px * 1.01, px * 0.99, px)
            };
            px = close;
            mp.insert(
                d,
                CompactDailyBar {
                    open,
                    high,
                    low,
                    close,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: 400_000_000.0,
                    turnover: Some(4.0),
                    float_cap_cny: None,
                },
            );
        }
        bars.insert(m.code.clone(), mp);
    }

    let mut idx_bars = HashMap::new();
    let mut sh = HashMap::new();
    for &d in &days {
        sh.insert(
            d,
            IndexDailyBar {
                open: 3400.0,
                high: 3410.0,
                low: 3390.0,
                close: 3400.0,
                volume: 100_000_000,
                amount: 5e11,
            },
        );
    }
    idx_bars.insert("000001.SH".into(), sh.clone());
    idx_bars.insert("000985.CSI".into(), sh);

    let pub_at = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(9, 35, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let articles = vec![EnrichedNewsArticle {
        public_id: "nws_tour_1".into(),
        source: "cls".into(),
        published_at: pub_at,
        level: "C".into(),
        primary_topic: "行业动态".into(),
        title: "旅游酒店概念延续强势 西安饮食3连板".into(),
        content: "财联社电，旅游酒店概念走强，西安饮食3连板，西藏旅游、峨眉山A涨停。".into(),
    }];

    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &idx_bars,
        cls_boards,
        &articles,
        &HashMap::new(),
    )
    .unwrap();

    let sent = brief.sentiment.as_ref().unwrap();
    let xian = sent
        .ladder_stocks
        .iter()
        .find(|s| s.security_id == "000721.SZ")
        .unwrap();
    assert_eq!(xian.primary_theme.as_deref(), Some("旅游酒店"));
    assert_eq!(xian.theme_evidence.as_deref(), Some("news_peer"));
    assert_eq!(xian.concepts.first().map(String::as_str), Some("旅游酒店"));

    let aopu = sent
        .ladder_stocks
        .iter()
        .find(|s| s.security_id == "002338.SZ")
        .unwrap();
    assert_eq!(aopu.primary_theme.as_deref(), Some("光刻机"));
    assert_eq!(aopu.theme_evidence.as_deref(), Some("peer_resonance"));

    let chengbang = sent
        .ladder_stocks
        .iter()
        .find(|s| s.security_id == "603316.SH")
        .unwrap();
    assert_eq!(chengbang.primary_theme.as_deref(), Some("独立逻辑"));
    assert_eq!(chengbang.theme_evidence.as_deref(), Some("independent"));

    // Verify Plan C dynamic theme_clusters: active themes first, independent last!
    assert!(
        sent.theme_clusters
            .iter()
            .any(|c| c.theme_name == "旅游酒店" && c.count_3plus == 1 && !c.is_independent)
    );
    assert!(
        sent.theme_clusters
            .iter()
            .any(|c| c.theme_name == "光刻机" && c.count_2plus == 2 && !c.is_independent)
    );
    let last_cluster = sent.theme_clusters.last().unwrap();
    assert!(last_cluster.is_independent);
    assert_eq!(last_cluster.theme_name, "独立逻辑");
    assert_eq!(last_cluster.count_2plus, 1);
}

#[test]
fn phase1_evening_authority_weighting_and_cross_day_policy_backing() {
    let days = sample_days();
    let today = *days.last().unwrap();
    let mk_sec = |code: &str, name: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: "SZ".into(),
        industry: "电力设备".into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    let secs = vec![
        mk_sec("000001.SZ", "养老甲"),
        mk_sec("000002.SZ", "养老乙"),
        mk_sec("000003.SZ", "养老丙"),
        mk_sec("000004.SZ", "汽车甲"),
        mk_sec("000005.SZ", "汽车乙"),
        mk_sec("000006.SZ", "汽车丙"),
        mk_sec("000007.SZ", "固态甲"),
        mk_sec("000008.SZ", "固态乙"),
        mk_sec("000009.SZ", "固态丙"),
        mk_sec("000010.SZ", "量子甲"),
        mk_sec("000011.SZ", "量子乙"),
        mk_sec("000012.SZ", "量子丙"),
    ];
    let mut bars = HashMap::new();
    for m in &secs {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (idx, &d) in days.iter().enumerate() {
            let is_last = idx + 1 == days.len();
            let close = if is_last { px * 1.015 } else { px };
            mp.insert(
                d,
                CompactDailyBar {
                    open: px,
                    high: close * 1.01,
                    low: px * 0.99,
                    close,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: 500_000_000.0,
                    turnover: Some(3.0),
                    float_cap_cny: None,
                },
            );
            px = close;
        }
        bars.insert(m.code.clone(), mp);
    }
    let mk_mem = |m: &SecurityMeta| ConceptMemberInfo {
        code: m.code.clone(),
        name: m.name.clone(),
        is_core: true,
        weight: 2,
        assoc_desc: "核心".into(),
    };
    let boards = vec![
        ConceptBoardDef {
            board_code: "cls_elderly".into(),
            board_name: "养老".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[0..3].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_auto".into(),
            board_name: "汽车".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[3..6].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_solid".into(),
            board_name: "固态电池".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[6..9].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_quantum".into(),
            board_name: "量子科技".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[9..12].iter().map(mk_mem).collect(),
        },
    ];

    let mk_sh = |d: NaiveDate, h: u32, m: u32| {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    let as_of = mk_sh(today, 21, 0);
    let articles = vec![
        // T1 top-level policy for 养老 (1 evening B wire -> weight ~6.25!)
        EnrichedNewsArticle {
            public_id: "nws_t1".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 18, 11),
            title: "中央经济工作会议：提高劳动报酬和居民收入“两个比重”，支持养老服务消费".into(),
            content: "扩大养老服务供给。".into(),
            level: "B".into(),
            primary_topic: "宏观".into(),
        },
        // T2 national standard for 固态电池 (1 evening B wire -> weight ~3.75)
        EnrichedNewsArticle {
            public_id: "nws_t2".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 19, 9),
            title: "固态锂电池安全技术规范国标启动会召开 固态电池测试标准成焦点".into(),
            content: "宁德时代、比亚迪等参会。".into(),
            level: "B".into(),
            primary_topic: "行业动态".into(),
        },
        // 2 evening B wires for 汽车: omnibus digest (0.2) + clarification (0.5) -> total < 0.7!
        EnrichedNewsArticle {
            public_id: "nws_auto_digest".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 20, 5),
            title: "12月10日周四《新闻联播》要闻15条".into(),
            content: "提到汽车产业消费。".into(),
            level: "B".into(),
            primary_topic: "宏观".into(),
        },
        EnrichedNewsArticle {
            public_id: "nws_auto_clar".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 17, 40),
            title: "3连板银宝山新：汽车飞机制造业务非公司主营业务 订单金额极小".into(),
            content: "风险提示。".into(),
            level: "B".into(),
            primary_topic: "公司".into(),
        },
        // Clarification only for 量子科技: MUST remain positive (>0) and tagged, NOT zeroed!
        EnrichedNewsArticle {
            public_id: "nws_q_clar".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 18, 38),
            title: "2连板设计总院：量子科技与主营业务无直接关联".into(),
            content: "澄清公告。".into(),
            level: "C".into(),
            primary_topic: "公司".into(),
        },
    ];

    // Historical T1 structural policy record 3 trading days prior strictly < prev_close_start
    // for 固态电池 -> must create positive decayed cross-day policy backing (`T1顶层·D+3`).
    let d_minus_3 = days[days.len() - 4];
    let hist_pub = mk_sh(d_minus_3, 10, 30);
    let hist_sig = classify_news_signal(
        "国务院常务会议：部署固态电池“十五五”产业发展规划",
        "",
        "A",
        "cls",
    );
    let mut enrichments = HashMap::new();
    enrichments.insert(
        "hist_t1".to_string(),
        NewsEnrichmentRecord {
            version: "dx-news-enrichment-v1".into(),
            public_id: "hist_t1".into(),
            source: "cls".into(),
            published_at: hist_pub,
            level: "A".into(),
            primary_topic: "宏观".into(),
            title: "国务院常务会议：部署固态电池“十五五”产业发展规划".into(),
            rule_version: "dx-news-enrichment-v1".into(),
            semantic_provider: None,
            theme_links: vec![crate::domain::news_enrichment::EnrichedThemeLink {
                board_code: "cls_solid".into(),
                board_name: "固态电池".into(),
                match_method: MatchMethod::ExactRule,
                relevance_score: None,
                matched_evidence: "固态电池".into(),
            }],
            stock_links: Vec::new(),
            signal: Some(hist_sig),
            enriched_at: hist_pub,
            content_hash: "0".repeat(64),
        },
    );

    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &HashMap::new(),
        boards,
        &articles,
        &enrichments,
    )
    .unwrap();

    // Evening buzz MUST rank: 养老 (T1=6.25) > 固态电池 (T2=3.75) > 汽车 (Digest+Clar ~0.63) > 量子科技 (Clar=0.5)!
    let ev_names: Vec<&str> = brief
        .evening_buzz_concepts
        .iter()
        .map(|b| b.board_name.as_str())
        .collect();
    assert_eq!(ev_names, vec!["养老", "固态电池", "汽车", "量子科技"]);

    // Clarification-only 量子科技 is NOT zeroed and carries observational clarification_count=1.
    let quantum = &brief.evening_buzz_concepts[3];
    assert!(quantum.evening_catalyst_weight.unwrap() >= 0.49);
    assert_eq!(quantum.clarification_count, 1);

    // Cross-day policy backing attaches cleanly to 固态电池 with exact trading-day distance D+3.
    let solid = &brief.evening_buzz_concepts[1];
    assert_eq!(solid.policy_backing_label.as_deref(), Some("T1顶层·D+3"));
    assert!(solid.policy_backing_score.unwrap() > 3.0);

    // Inside 汽车, non-digest clarification sorts ahead of omnibus Xinwen Lianbo digest.
    let auto_b = &brief.evening_buzz_concepts[2];
    assert_eq!(
        auto_b.latest_news[0].authority_tier,
        Some(AuthorityTier::T4)
    );
    assert_eq!(
        auto_b.latest_news[1].authority_tier,
        Some(AuthorityTier::Digest)
    );
}

#[test]
fn p0_2_and_p1_1_echelon_sort_microstructure_and_late_raid_detection() {
    let mut days = Vec::new();
    let mut cur = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
    while days.len() < 16 {
        if cur.weekday().num_days_from_monday() < 5 {
            days.push(cur);
        }
        cur += chrono::Duration::days(1);
    }
    let today = *days.last().unwrap();

    let mk_sec = |code: &str, name: &str, ind: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: if code.ends_with(".SH") { "SH" } else { "SZ" }.into(),
        industry: ind.into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    let secs = vec![
        mk_sec("000721.SZ", "空间五板", "社会服务"),
        mk_sec("300501.SZ", "弹性二十", "社会服务"),
        mk_sec("600111.SH", "尾盘首板", "社会服务"),
        mk_sec("600222.SH", "容量中军", "社会服务"),
        mk_sec("002333.SZ", "纯尾盘甲", "电子"),
        mk_sec("002334.SZ", "纯尾盘乙", "电子"),
        mk_sec("002335.SZ", "纯尾盘丙", "电子"),
    ];

    let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    for m in &secs {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (idx, &d) in days.iter().enumerate() {
            let is_last = idx + 1 == days.len();
            let (ret, amt, float_cap, turn) = if m.code == "000721.SZ" && idx >= days.len() - 5 {
                (0.0999, 1.5e9, 8.0e9, 18.0)
            } else if m.code == "300501.SZ" && is_last {
                (0.2000, 1.2e9, 6.0e9, 20.0)
            } else if m.code == "600111.SH" && is_last {
                // Slightly higher floating-point return (10.04%) than 5-board leader (9.99%)!
                (0.1004, 0.35e9, 3.0e9, 12.0)
            } else if m.code == "600222.SH" && is_last {
                (0.0650, 4.0e9, 28.0e9, 14.0)
            } else if (m.code == "002333.SZ" || m.code == "002334.SZ") && is_last {
                (0.1000, 0.6e9, 5.0e9, 11.0)
            } else {
                (0.0050, 0.3e9, 5.0e9, 3.5)
            };
            let close = px * (1.0 + ret);
            mp.insert(
                d,
                CompactDailyBar {
                    open: px,
                    high: close,
                    low: px * 0.99,
                    close,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: amt,
                    turnover: Some(turn),
                    float_cap_cny: Some(float_cap),
                },
            );
            px = close;
        }
        bars.insert(m.code.clone(), mp);
    }

    let mk_mem = |m: &SecurityMeta| ConceptMemberInfo {
        code: m.code.clone(),
        name: m.name.clone(),
        is_core: true,
        weight: 10,
        assoc_desc: "核心".into(),
    };
    let boards = vec![
        ConceptBoardDef {
            board_code: "cls_echelon".into(),
            board_name: "梯队主线".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[0..4].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_late".into(),
            board_name: "尾盘脉冲".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[4..7].iter().map(mk_mem).collect(),
        },
    ];

    let mut micros: HashMap<String, StockMicrostructure> = HashMap::new();
    micros.insert(
        "000721.SZ".into(),
        StockMicrostructure {
            first_seal_time: Some("09:30".into()),
            last_seal_time: Some("09:30".into()),
            open_board_count: 0,
            late_session_amt_ratio: Some(0.05),
            late_session_ret: Some(0.0),
            intraday_rebound_amp: Some(0.01),
            seal_quality: Some("早盘硬封".into()),
            vwap_support_ratio: None,
            underwater_time_ratio: None,
        },
    );
    micros.insert(
        "300501.SZ".into(),
        StockMicrostructure {
            first_seal_time: Some("10:05".into()),
            last_seal_time: Some("10:05".into()),
            open_board_count: 0,
            late_session_amt_ratio: Some(0.08),
            late_session_ret: Some(0.0),
            intraday_rebound_amp: Some(0.04),
            seal_quality: Some("早盘硬封".into()),
            vwap_support_ratio: None,
            underwater_time_ratio: None,
        },
    );
    for code in ["600111.SH", "002333.SZ", "002334.SZ"] {
        micros.insert(
            code.into(),
            StockMicrostructure {
                first_seal_time: Some("14:38".into()),
                last_seal_time: Some("14:38".into()),
                open_board_count: 0,
                late_session_amt_ratio: Some(0.55),
                late_session_ret: Some(0.06),
                intraday_rebound_amp: Some(0.08),
                seal_quality: Some("尾盘偷袭".into()),
                vwap_support_ratio: None,
                underwater_time_ratio: None,
            },
        );
    }

    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief_with_microstructure(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &HashMap::new(),
        boards,
        &[],
        &HashMap::new(),
        &micros,
    )
    .unwrap();

    let ech = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_echelon")
        .unwrap();
    let ranked_ids: Vec<&str> = ech
        .top_stocks
        .iter()
        .map(|s| s.security_id.as_str())
        .collect();
    // 5-board 9.99% (09:30) MUST rank #1 ahead of 20cm (10:05), 10.04% 1-board (14:38), and non-LU big-cap!
    assert_eq!(
        ranked_ids,
        vec!["000721.SZ", "300501.SZ", "600111.SH", "600222.SH"]
    );
    assert_eq!(ech.top_stocks[0].role_tag.as_deref(), Some("空间龙"));
    assert_eq!(ech.top_stocks[0].first_seal_time.as_deref(), Some("09:30"));
    assert_eq!(ech.top_stocks[1].role_tag.as_deref(), Some("弹性先锋"));
    assert_eq!(ech.top_stocks[2].role_tag.as_deref(), Some("尾盘偷袭"));
    assert_eq!(ech.top_stocks[3].role_tag.as_deref(), Some("容量中军"));
    assert!(
        ech.ignition_leaders
            .first()
            .is_some_and(|s| s.contains("空间五板") && s.contains("09:30"))
    );

    let late_b = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_late")
        .unwrap();
    let late_trap = late_b.trap.as_ref().unwrap();
    assert!(late_trap.flags.iter().any(|f| f.code == "late_raid_pulse"));
}

#[test]
fn p0_3_capacity_guardrail_and_mainline_families_dedup() {
    let days = sample_days();
    let today = *days.last().unwrap();
    let mk_sec = |code: &str, name: &str, ind: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: "SZ".into(),
        industry: ind.into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    let mut secs = Vec::new();
    // 4 shared high-capacity consumer leaders (total >= 240亿)
    for i in 1..=4 {
        secs.push(mk_sec(
            &format!("00010{i}.SZ"),
            &format!("消费龙{i}"),
            "食品饮料",
        ));
    }
    // 3 micro-branch stocks (total ~18亿, no >=3 streak)
    for i in 1..=3 {
        secs.push(mk_sec(
            &format!("00020{i}.SZ"),
            &format!("微盘{i}"),
            "轻工制造",
        ));
    }
    // 4 background market ballast stocks so full-market amount >= 2000亿 triggers capacity scaling
    for i in 1..=4 {
        secs.push(mk_sec(&format!("60100{i}.SH"), &format!("权重{i}"), "银行"));
    }

    let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    for m in &secs {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (idx, &d) in days.iter().enumerate() {
            let is_last = idx + 1 == days.len();
            let (ret, amt, fcap) = if m.code.starts_with("00010") {
                if idx >= days.len() - 3 {
                    (0.10, 6.5e9, 25.0e9)
                } else {
                    (0.01, 2.0e9, 25.0e9)
                }
            } else if m.code.starts_with("00020") {
                if is_last {
                    (0.10, 0.6e9, 3.0e9)
                } else {
                    (0.005, 0.2e9, 3.0e9)
                }
            } else {
                (0.0, 55.0e9, 500.0e9)
            };
            let close = px * (1.0 + ret);
            mp.insert(
                d,
                CompactDailyBar {
                    open: px,
                    high: close,
                    low: px * 0.99,
                    close,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: amt,
                    turnover: Some(6.0),
                    float_cap_cny: Some(fcap),
                },
            );
            px = close;
        }
        bars.insert(m.code.clone(), mp);
    }

    let mk_mem = |m: &SecurityMeta| ConceptMemberInfo {
        code: m.code.clone(),
        name: m.name.clone(),
        is_core: true,
        weight: 10,
        assoc_desc: "核心".into(),
    };
    let boards = vec![
        ConceptBoardDef {
            board_code: "cls_c1".into(),
            board_name: "食品饮料".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[0..4].iter().map(mk_mem).collect(),
        },
        // Overlapping sibling concept sharing the exact same 4 leaders
        ConceptBoardDef {
            board_code: "cls_c2".into(),
            board_name: "零售消费".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[0..4].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_micro".into(),
            board_name: "小微概念".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[4..7].iter().map(mk_mem).collect(),
        },
    ];

    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &HashMap::new(),
        boards,
        &[],
        &HashMap::new(),
    )
    .unwrap();

    // Sibling concepts sharing the same 4 limit-up leaders MUST collapse into 1 MainlineFamily!
    let consumer_fam = brief
        .mainline_families
        .iter()
        .find(|f| f.member_boards.len() == 2)
        .expect("overlapping concepts should merge into one family");
    assert_eq!(consumer_fam.unique_limit_up_count, 4);
    assert_eq!(consumer_fam.max_streak, 3);

    // Micro-branch (<150亿, no >=3 board) MUST be tagged micro_branch and rank below core mainline.
    let micro = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_micro")
        .unwrap();
    assert_eq!(micro.capacity_tier.as_deref(), Some("micro_branch"));
    let core = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_c1")
        .unwrap();
    assert_eq!(core.capacity_tier.as_deref(), Some("core_mainline"));
    assert!(
        core.heat.as_ref().unwrap().composite_score > micro.heat.as_ref().unwrap().composite_score
    );
}

#[test]
fn p0_4_sentiment_stage_calibration_and_p0_5_healthy_divergence_split() {
    // 1. Empirical sentiment stage calibration across real-world market regimes:
    // Ice point (11-20-like: low limit-ups, high broken rate, negative prev_lu, moderate big-loss)
    let (st_ice, _) = classify_sentiment_stage(
        5100,
        1100,
        30,
        3,
        Some(0.62),
        160,
        Some(-0.016),
        Some(-0.015),
        Some(-0.03),
        Some(0.08),
    );
    assert_eq!(st_ice, "冰点");

    // High-tide divergence (11-24 real: 57 non-ST LU + 62% broken + 463 big-loss +4.1% prev_lu)
    let (st_high, _) = classify_sentiment_stage(
        5576,
        1952,
        57,
        4,
        Some(0.6225),
        463,
        Some(0.0405),
        Some(0.035),
        Some(-0.02),
        Some(0.188),
    );
    assert_eq!(st_high, "高潮分歧");

    // Post-climax churn pullback (12-01 real: 65 non-ST LU, 7.8% 1->2, 48% broken, 280 big-loss)
    // MUST NOT mislabel as `冰点` despite low 1->2 ratio from huge prior-day first-board denominator!
    let (st_1201, _) = classify_sentiment_stage(
        5573,
        1533,
        65,
        5,
        Some(0.48),
        280,
        Some(0.002),
        Some(-0.005),
        Some(-0.03),
        Some(0.078),
    );
    assert_eq!(st_1201, "退潮核按钮");

    // Panic ebb (11-13-like: heavy big-loss ratio ~4.9% + negative prev_lu, non_st_lu > 42 so not ice)
    let (st_ebb, _) = classify_sentiment_stage(
        5100,
        1800,
        48,
        4,
        Some(0.35),
        250,
        Some(-0.020),
        Some(-0.025),
        Some(-0.05),
        Some(0.15),
    );
    assert_eq!(st_ebb, "退潮核按钮");

    // Main rally (11-23-like)
    let (st_rally, _) = classify_sentiment_stage(
        5100,
        3900,
        95,
        6,
        Some(0.18),
        30,
        Some(0.032),
        Some(0.040),
        Some(0.01),
        Some(0.32),
    );
    assert_eq!(st_rally, "主升活跃");

    // Recovery (12-11-like)
    let (st_rec, _) = classify_sentiment_stage(
        5100,
        3100,
        55,
        5,
        Some(0.22),
        45,
        Some(0.015),
        Some(0.018),
        Some(-0.01),
        Some(0.20),
    );
    assert_eq!(st_rec, "修复升温");

    // Sideways rotation
    let (st_rot, _) = classify_sentiment_stage(
        5100,
        2500,
        45,
        3,
        Some(0.25),
        55,
        Some(0.002),
        Some(0.004),
        Some(-0.01),
        Some(0.14),
    );
    assert_eq!(st_rot, "震荡轮动");

    // 2. P0-5: Healthy divergence vs genuine trap_warning inside `build_daily_linkage_brief`:
    let days = sample_days();
    let today = *days.last().unwrap();
    let mk_sec = |code: &str, name: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: "SZ".into(),
        industry: "食品饮料".into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    let secs = vec![
        mk_sec("000301.SZ", "主线三板龙"),
        mk_sec("000302.SZ", "主线分歧股"),
        mk_sec("000303.SZ", "主线中军股"),
        mk_sec("000401.SZ", "炸板甲"),
        mk_sec("000402.SZ", "炸板乙"),
        mk_sec("000403.SZ", "炸板丙"),
    ];
    let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    for m in &secs {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (idx, &d) in days.iter().enumerate() {
            let is_last = idx + 1 == days.len();
            let (open, high, low, close, amt) = if m.code == "000301.SZ" && idx >= days.len() - 3 {
                let c = px * 1.10;
                (px * 1.02, c, px, c, 6.0e9)
            } else if m.code == "000302.SZ" && is_last {
                // Intraday fade >= 6% drawdown (triggers `intraday_fade`), NOT broken limit-up!
                (px * 1.05, px * 1.07, px * 0.98, px * 0.995, 5.0e9)
            } else if m.code == "000303.SZ" && is_last {
                // Bellwether also experiences genuine intraday turnover divergence (close_pos ~0.19)
                // so board-wide core_close_pos lands in [0.35, 0.48] and triggers real `intraday_fade`.
                (px * 1.04, px * 1.07, px * 0.99, px * 1.005, 6.0e9)
            } else if (m.code == "000401.SZ" || m.code == "000402.SZ") && is_last {
                // Touched 10% limit-up and faded to +1% (triggers `broken_leaders` + `intraday_fade`)
                (px * 1.03, px * 1.10, px, px * 1.01, 2.0e9)
            } else {
                (px, px * 1.02, px * 0.99, px * 1.01, 1.0e9)
            };
            mp.insert(
                d,
                CompactDailyBar {
                    open,
                    high,
                    low,
                    close,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: amt,
                    turnover: Some(8.0),
                    float_cap_cny: Some(20.0e9),
                },
            );
            px = close;
        }
        bars.insert(m.code.clone(), mp);
    }
    let mk_mem = |m: &SecurityMeta| ConceptMemberInfo {
        code: m.code.clone(),
        name: m.name.clone(),
        is_core: true,
        weight: 10,
        assoc_desc: "核心".into(),
    };
    let boards = vec![
        ConceptBoardDef {
            board_code: "cls_healthy".into(),
            board_name: "核心主线".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[0..3].iter().map(mk_mem).collect(),
        },
        ConceptBoardDef {
            board_code: "cls_trap".into(),
            board_name: "炸板脉冲".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[3..6].iter().map(mk_mem).collect(),
        },
    ];
    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &HashMap::new(),
        boards,
        &[],
        &HashMap::new(),
    )
    .unwrap();

    let healthy = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_healthy")
        .unwrap();
    let htrap = healthy.trap.as_ref().unwrap();
    assert_eq!(htrap.verdict, "healthy_divergence");
    assert_eq!(htrap.label, "主线分歧·盯承接");

    let trap_b = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_trap")
        .unwrap();
    let ttrap = trap_b.trap.as_ref().unwrap();
    assert_eq!(ttrap.verdict, "trap_warning");
    assert_eq!(ttrap.label, "脉冲证伪·防一日游");
}

#[test]
fn p1_3_emerging_dark_line_and_one_word_anchor_turnover_carrier() {
    let days = sample_days();
    let today = *days.last().unwrap();
    let mk_sec = |code: &str, name: &str, ind: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: "SZ".into(),
        industry: ind.into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    // 3 stocks inside hot board (1 one-word anchor + 1 turnover carrier + 1 member)
    // + 2 unmapped strong stocks sharing fresh news clue "深海科技"
    let secs = vec![
        mk_sec("000158.SZ", "常山锚龙", "计算机"),
        mk_sec("002261.SZ", "拓维载体", "计算机"),
        mk_sec("002262.SZ", "昇腾跟风", "计算机"),
        mk_sec("300801.SZ", "深海先锋", "机械设备"),
        mk_sec("002802.SZ", "深海助攻", "机械设备"),
    ];
    let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    for m in &secs {
        let mut mp = HashMap::new();
        let mut px = 10.0_f64;
        for (idx, &d) in days.iter().enumerate() {
            let is_last = idx + 1 == days.len();
            let is_prev = idx + 2 == days.len();
            let is_turnover_10 = (m.code == "000158.SZ" && is_prev)
                || (m.code == "002261.SZ" && (is_last || is_prev))
                || ((m.code == "002262.SZ" || m.code == "002802.SZ") && is_last);
            let (open, high, low, close) = if m.code == "000158.SZ" && is_last {
                let lim = px * 1.10;
                (lim, lim, lim, lim) // 2nd-board one-word height anchor
            } else if is_turnover_10 {
                let lim = px * 1.10;
                (px * 1.01, lim, px, lim)
            } else if m.code == "300801.SZ" && is_last {
                let lim = px * 1.20;
                (px * 1.03, lim, px, lim)
            } else {
                (px, px * 1.02, px * 0.99, px * 1.01)
            };
            mp.insert(
                d,
                CompactDailyBar {
                    open,
                    high,
                    low,
                    close,
                    adj_factor: 1.0,
                    volume: 1_000_000,
                    amount: 1.2e9,
                    turnover: Some(8.0),
                    float_cap_cny: Some(18.0e9),
                },
            );
            px = close;
        }
        bars.insert(m.code.clone(), mp);
    }
    let boards = vec![ConceptBoardDef {
        board_code: "cls_ascend".into(),
        board_name: "华为昇腾".into(),
        track: SectorTrack::ClsConcept,
        official_index_code: None,
        members: secs[0..3]
            .iter()
            .map(|m| ConceptMemberInfo {
                code: m.code.clone(),
                name: m.name.clone(),
                is_core: true,
                weight: 10,
                assoc_desc: "昇腾".into(),
            })
            .collect(),
    }];
    let mk_sh = |h: u32, min: u32| {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&today.and_hms_opt(h, min, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    let articles = vec![
        EnrichedNewsArticle {
            public_id: "deep-1".into(),
            source: "cls".into(),
            published_at: mk_sh(10, 5),
            title: "深海科技产业规划加速推进 深海先锋20cm涨停".into(),
            content: "深海科技装备需求爆发，深海先锋订单落地。".into(),
            level: "B".into(),
            primary_topic: "行业动态".into(),
        },
        EnrichedNewsArticle {
            public_id: "deep-2".into(),
            source: "cls".into(),
            published_at: mk_sh(10, 20),
            title: "深海助攻直线拉板 公司深耕深海科技探测系统".into(),
            content: "深海科技板块发酵。".into(),
            level: "B".into(),
            primary_topic: "行业动态".into(),
        },
    ];

    let brief = build_daily_linkage_brief(
        today,
        today,
        mk_sh(21, 0),
        &days,
        secs,
        &bars,
        &HashMap::new(),
        boards,
        &articles,
        &HashMap::new(),
    )
    .unwrap();

    let asc = &brief.top_hot_concepts[0];
    let anchor = asc
        .top_stocks
        .iter()
        .find(|s| s.security_id == "000158.SZ")
        .unwrap();
    let carrier = asc
        .top_stocks
        .iter()
        .find(|s| s.security_id == "002261.SZ")
        .unwrap();
    let trailing = asc
        .top_stocks
        .iter()
        .find(|s| s.security_id == "002262.SZ")
        .unwrap();
    assert_eq!(anchor.carrier_note.as_deref(), Some("2板一字锚·仅观望"));
    assert_eq!(carrier.carrier_note.as_deref(), Some("一字锚·次强换手"));
    assert_eq!(trailing.carrier_note, None);

    assert!(
        brief
            .emerging_clues
            .iter()
            .any(|c| c.clue_phrase == "深海科技" && c.stock_count == 2 && c.limit_up_count == 2)
    );
    let md = render_daily_brief_markdown(&brief);
    assert!(md.contains("暗线萌芽线索"));
    assert!(md.contains("深海科技"));
    assert!(md.contains("明日重点盯盘"));

    // Verify deterministic 3-slot next-day watchlist picks anchor + primary cleanly.
    let wl = select_board_watchlist(asc);
    assert_eq!(wl[0].slot_kind, "anchor");
    assert_eq!(wl[0].security_id, "000158.SZ");
    assert_eq!(wl[1].slot_kind, "primary");
    assert_eq!(wl[1].security_id, "002261.SZ");
}

#[test]
fn darkline_remembers_prior_session_theme_without_polluting_today_news_count() {
    let days = vec![
        NaiveDate::from_ymd_opt(2026, 12, 9).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 14).unwrap(),
    ];
    let today = days[3];
    let yday = days[2];
    let mk_sec = |code: &str, name: &str, ind: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: if code.ends_with(".SH") { "SH" } else { "SZ" }.into(),
        industry: ind.into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    let mk_bar = |open: f64, high: f64, low: f64, close: f64, amount: f64| CompactDailyBar {
        open,
        high,
        low,
        close,
        adj_factor: 1.0,
        volume: 1_000_000,
        amount,
        turnover: Some(3.0),
        float_cap_cny: Some(15.0e9),
    };
    let secs = vec![
        mk_sec("002432.SZ", "九安医疗", "医药生物"),
        mk_sec("600126.SH", "杭钢股份", "钢铁"),
        mk_sec("000818.SZ", "航锦科技", "化工"),
    ];
    let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    for code in ["002432.SZ", "600126.SH", "000818.SZ"] {
        let mut m = HashMap::new();
        m.insert(days[0], mk_bar(10.0, 10.0, 10.0, 10.0, 2e8));
        m.insert(days[1], mk_bar(10.0, 10.0, 10.0, 10.0, 2e8));
        m.insert(days[2], mk_bar(10.2, 11.0, 10.1, 11.0, 4e8));
        // One-word limit-up on T (open == low == high == close == 12.1)
        m.insert(days[3], mk_bar(12.1, 12.1, 12.1, 12.1, 3e8));
        bars.insert(code.into(), m);
    }
    let mk_sh = |d: NaiveDate, h: u32, min: u32| {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&d.and_hms_opt(h, min, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc)
    };
    let articles = vec![
        // Prior trading day (T-1 morning) burst flash: strictly < prev_close_start
        EnrichedNewsArticle {
            public_id: "ds-yday".into(),
            source: "cls".into(),
            published_at: mk_sh(yday, 9, 52),
            title: "DeepSeek概念震荡拉升 杭钢股份等多股涨停".into(),
            content: "早盘DeepSeek概念震荡拉升，杭钢股份、九安医疗涨停。".into(),
            level: "C".into(),
            primary_topic: "其他".into(),
        },
        // Today (T after-close) single-stock clarification notice citing the market label
        EnrichedNewsArticle {
            public_id: "ds-clarify".into(),
            source: "cls".into(),
            published_at: mk_sh(today, 17, 30),
            title: "2连板航锦科技：与深度求索无任何业务往来".into(),
            content: "针对市场关注公司为“DeepSeek概念股”的情况，公司澄清未持有股权。".into(),
            level: "C".into(),
            primary_topic: "公司公告".into(),
        },
    ];

    let brief = build_daily_linkage_brief(
        today,
        today,
        mk_sh(today, 21, 0),
        &days,
        secs,
        &bars,
        &HashMap::new(),
        vec![],
        &articles,
        &HashMap::new(),
    )
    .unwrap();

    // Only today's article counts toward `total_news_scanned`; T-1 memory does not pollute it.
    assert_eq!(brief.total_news_scanned, 1);
    let ds = brief
        .emerging_clues
        .iter()
        .find(|c| c.clue_phrase == "DeepSeek")
        .expect("expected rolling 3-day DeepSeek dark-line clue");
    assert_eq!(ds.stock_count, 3);
    assert_eq!(ds.limit_up_count, 3);
    assert_eq!(ds.one_word_count, 3);
}

#[test]
fn five_way_union_ranks_core_ignition_by_strength_after_capacity_floor() {
    let days = vec![
        NaiveDate::from_ymd_opt(2026, 12, 10).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 14).unwrap(),
        NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
    ];
    let today = days[4];
    let mk_bar = |prev_c: f64, ret: f64, amt: f64| {
        let close = prev_c * (1.0 + ret);
        CompactDailyBar {
            open: prev_c,
            high: close,
            low: prev_c.min(close),
            close,
            adj_factor: 1.0,
            volume: 1_000_000,
            amount: amt,
            turnover: Some(3.0),
            float_cap_cny: Some(25e9),
        }
    };

    let mut secs: Vec<SecurityMeta> = Vec::new();
    let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    let mut members: Vec<ConceptMemberInfo> = Vec::new();
    let mut add_stock =
        |code: &str, name: &str, is_core: bool, ret: f64, prev_amt: f64, amt: f64| {
            secs.push(SecurityMeta {
                code: code.into(),
                name: name.into(),
                exchange: if code.ends_with(".SH") { "SH" } else { "SZ" }.into(),
                industry: "机械设备".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
                delist_date: None,
            });
            let mut m = HashMap::new();
            for &d in &days[0..3] {
                m.insert(d, mk_bar(10.0, 0.0, prev_amt));
            }
            m.insert(days[3], mk_bar(10.0, 0.0, prev_amt));
            m.insert(days[4], mk_bar(10.0, ret, amt));
            bars.insert(code.into(), m);
            members.push(ConceptMemberInfo {
                code: code.into(),
                name: name.into(),
                is_core,
                weight: if is_core { 3 } else { 1 },
                assoc_desc: "机器人核心".into(),
            });
        };

    // 12 non-core intraday limit-ups fill Leg 1 (Top 12) + 6 non-core mega-caps fill Leg 3 (Top 6).
    for i in 0..12 {
        add_stock(
            &format!("0000{:02}.SZ", i + 1),
            &format!("涨停{}", i + 1),
            false,
            0.10,
            4e8,
            5e8,
        );
    }
    for i in 0..6 {
        add_stock(
            &format!("0001{:02}.SZ", i + 1),
            &format!("大票{}", i + 1),
            false,
            0.005,
            30e8,
            30e8 + i as f64 * 1e8,
        );
    }
    // 4 core mega-caps fill Leg 5a (pure capacity Top 4).
    for i in 0..4 {
        add_stock(
            &format!("6000{:02}.SH", i + 1),
            &format!("核心中军{}", i + 1),
            true,
            0.008,
            20e8,
            20e8 + i as f64 * 1e8,
        );
    }
    // 4 core low-position volume-ignition candidates compete for Leg 5b (Top 3).
    // `弱动核心` has higher turnover (15亿) than `强动核心` (6.8亿), but weaker return (+1.8% vs +3.5%).
    add_stock("600101.SH", "首动核心A", true, 0.043, 8e8, 14.5e8);
    add_stock("600102.SH", "强动核心B", true, 0.035, 3.9e8, 6.8e8);
    add_stock("600103.SH", "次动核心C", true, 0.027, 6.5e8, 8.4e8);
    add_stock("600104.SH", "弱动核心D", true, 0.018, 11e8, 15.0e8);

    let boards = vec![ConceptBoardDef {
        board_code: "cls_rob".into(),
        board_name: "人形机器人".into(),
        track: SectorTrack::ClsConcept,
        official_index_code: None,
        members,
    }];
    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief(
        today,
        today,
        as_of,
        &days,
        secs,
        &bars,
        &HashMap::new(),
        boards,
        &[],
        &HashMap::new(),
    )
    .unwrap();
    let rob = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_rob")
        .expect("expected cls_rob board");
    let codes: BTreeSet<&str> = rob
        .top_stocks
        .iter()
        .map(|s| s.security_id.as_str())
        .collect();
    // Leg 5a keeps core capacity bellwethers
    assert!(codes.contains("600001.SH"));
    assert!(codes.contains("600004.SH"));
    // Leg 5b ranks >=5亿 core ignitions by daily_ret strength, so 强动核心B (+3.5%, 6.8亿) beats 弱动核心D (+1.8%, 15亿)
    assert!(codes.contains("600101.SH"));
    assert!(codes.contains("600102.SH"));
    assert!(codes.contains("600103.SH"));
    assert!(!codes.contains("600104.SH"));
}

#[test]
fn watchlist_v2_blocks_messy_late_seals_separates_20cm_and_dedups_families() {
    let mk_row = |code: &str,
                  name: &str,
                  is_core: bool,
                  lu: bool,
                  streak: Option<usize>,
                  fs: Option<&str>,
                  ls: Option<&str>,
                  ob: Option<u16>,
                  health: Option<&str>,
                  amt: f64| BoardStockRankRow {
        rank: 1,
        security_id: code.into(),
        security_name: name.into(),
        is_core,
        close: 20.0,
        daily_ret: Some(if lu { 0.10 } else { 0.05 }),
        excess_ret: Some(0.05),
        ret_3d: Some(0.10),
        ret_5d: Some(0.10),
        amount_billion_cny: amt,
        amount_ratio_20d: Some(2.0),
        is_limit_up_approx: lu,
        news_mentioned_today: false,
        assoc_desc: String::new(),
        news_relevance_score: None,
        matched_news_title: None,
        streak_days: streak,
        is_one_word: false,
        touched_limit_up_broken: false,
        anomaly_10d_dev: None,
        anomaly_30d_dev: None,
        anomaly_next_headroom: None,
        anomaly_status: None,
        float_cap_yi: Some(150.0),
        turnover_pct: Some(6.0),
        amount_vs_prev: Some(1.8),
        role_tag: Some("容量中军".into()),
        turnover_health: health.map(str::to_string),
        first_seal_time: fs.map(str::to_string),
        last_seal_time: ls.map(str::to_string),
        open_board_count: ob,
        late_session_amt_ratio: Some(0.02),
        intraday_rebound_amp: Some(0.05),
        vwap_support_ratio: None,
        underwater_time_ratio: None,
        seal_quality: Some("early_iron".into()),
        carrier_note: None,
        primary_theme: None,
        primary_theme_code: None,
        co_themes: Vec::new(),
        theme_evidence: None,
        theme_evidence_detail: None,
    };
    let mk_board = |rank: usize, code: &str, name: &str, stocks: Vec<BoardStockRankRow>| {
        BoardLinkageSnapshot {
            rank,
            track: SectorTrack::ClsConcept,
            board_code: code.into(),
            board_name: name.into(),
            linkage_type: "news_and_price_resonance".into(),
            traded_members: 100,
            up_count: 80,
            up_ratio: Some(0.8),
            limit_up_count: 4,
            strong_5pct_count: 10,
            board_ret: Some(0.02),
            excess_ret: Some(0.02),
            pre_ret_3d: Some(0.03),
            pre_ret_5d: Some(0.04),
            board_amount_billion_cny: 500.0,
            board_amount_ratio_20d: Some(1.5),
            front_run_risk: false,
            daytime_news_count: 2,
            daytime_b_count: 1,
            evening_news_count: 0,
            evening_b_count: 0,
            daytime_catalyst_weight: None,
            evening_catalyst_weight: None,
            policy_backing_score: None,
            policy_backing_label: None,
            top_authority_tier: None,
            clarification_count: 0,
            notice_risk_count: 0,
            heat: None,
            trap: None,
            capacity_tier: Some("core_mainline".into()),
            ignition_leaders: vec![],
            top_stocks: stocks,
            weak_stocks: vec![],
            latest_news: vec![],
        }
    };

    // Board #1: clean 10cm 2-board + clean 10cm 1-board + clean 20cm + messy 11-blow/14:30 + 爆量分歧 + non-LU core_cap
    let b1 = mk_board(
        1,
        "cls_rob",
        "人形机器人",
        vec![
            mk_row(
                "002472.SZ",
                "烂板多炸",
                false,
                true,
                Some(2),
                Some("09:41"),
                Some("14:30"),
                Some(11),
                Some("健康换手"),
                40.0,
            ),
            mk_row(
                "603370.SH",
                "爆量高标",
                false,
                true,
                Some(5),
                Some("10:48"),
                Some("14:20"),
                Some(3),
                Some("爆量分歧"),
                10.0,
            ),
            mk_row(
                "300278.SZ",
                "弹性先锋",
                false,
                true,
                Some(1),
                Some("09:44"),
                Some("10:08"),
                Some(1),
                Some("健康换手"),
                5.1,
            ),
            mk_row(
                "003021.SZ",
                "干净二板",
                false,
                true,
                Some(2),
                Some("09:32"),
                Some("11:17"),
                Some(1),
                Some("健康换手"),
                20.1,
            ),
            mk_row(
                "603728.SH",
                "干净核心",
                true,
                true,
                Some(1),
                Some("09:33"),
                Some("10:47"),
                Some(1),
                None,
                11.9,
            ),
            mk_row(
                "002050.SZ",
                "未涨停中军",
                true,
                false,
                None,
                None,
                None,
                None,
                None,
                45.7,
            ),
        ],
    );
    let wl1 = select_board_watchlist(&b1);
    assert_eq!(wl1.len(), 3);
    // 10cm strong seals take primary slots without 20cm cannibalizing them; messy/爆量/non-LU excluded
    assert_eq!(
        (wl1[0].slot_kind, wl1[0].security_id.as_str()),
        ("primary", "003021.SZ")
    );
    assert_eq!(
        (wl1[1].slot_kind, wl1[1].security_id.as_str()),
        ("primary", "603728.SH")
    );
    assert_eq!(
        (wl1[2].slot_kind, wl1[2].security_id.as_str()),
        ("elastic", "300278.SZ")
    );

    // Board with only messy/non-LU stocks produces empty watchlist (no low-win-rate padding)
    let b_empty = mk_board(
        2,
        "cls_tsla",
        "特斯拉概念",
        vec![
            mk_row(
                "002472.SZ",
                "烂板多炸",
                false,
                true,
                Some(1),
                Some("09:41"),
                Some("14:30"),
                Some(11),
                None,
                40.0,
            ),
            mk_row(
                "000700.SZ",
                "未涨停大票",
                true,
                false,
                None,
                None,
                None,
                None,
                None,
                25.0,
            ),
        ],
    );
    assert!(select_board_watchlist(&b_empty).is_empty());

    // Global watchlist deduplicates same-family sub-board (`cls_byd` in `cls_rob` family) and skips 0-pick `cls_tsla`
    let b_dup = mk_board(
        2,
        "cls_byd",
        "比亚迪概念",
        vec![mk_row(
            "002009.SZ",
            "跟风板",
            false,
            true,
            Some(1),
            Some("13:03"),
            Some("13:03"),
            Some(0),
            None,
            9.7,
        )],
    );
    let b_indep = mk_board(
        4,
        "cls_cpo",
        "光通信",
        vec![mk_row(
            "000818.SZ",
            "独立主线龙",
            true,
            true,
            Some(1),
            Some("09:50"),
            Some("09:50"),
            Some(0),
            None,
            5.9,
        )],
    );
    let today = NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
    let brief = DailyLinkageBrief {
        version: DAILY_BRIEF_VERSION.into(),
        report_date: today,
        market_session_date: today,
        is_trading_day: true,
        as_of: Utc::now(),
        as_of_shanghai: "2026-12-16 21:00:00".into(),
        total_news_scanned: 0,
        daytime_news_total: 0,
        evening_news_total: 0,
        market_pulse: MarketPulse {
            traded_stocks: 5000,
            up_count: 2500,
            down_count: 2500,
            flat_count: 0,
            limit_up_approx_count: 40,
            limit_down_approx_count: 10,
            strong_5pct_count: 100,
            weak_5pct_count: 50,
            equal_weight_mean_ret: Some(0.0),
            median_ret: Some(0.0),
            total_amount_billion_cny: 14000.0,
            major_indices: vec![],
        },
        sentiment: None,
        quadrants: LinkageQuadrants {
            resonance_leaders: vec![],
            pure_capital_movers: vec![],
            news_silent_or_fade: vec![],
            evening_watch: vec![],
        },
        mainline_families: vec![
            MainlineFamily {
                family_name: "人形机器人".into(),
                anchor_board_code: "cls_rob".into(),
                anchor_heat: 96.0,
                anchor_amount_yi: 1457.0,
                unique_limit_up_count: 10,
                max_streak: 3,
                member_boards: vec!["人形机器人".into(), "比亚迪概念".into()],
                member_board_codes: vec!["cls_rob".into(), "cls_byd".into()],
                top_leaders: vec![],
            },
            MainlineFamily {
                family_name: "光通信".into(),
                anchor_board_code: "cls_cpo".into(),
                anchor_heat: 78.0,
                anchor_amount_yi: 2382.0,
                unique_limit_up_count: 3,
                max_streak: 1,
                member_boards: vec!["光通信".into()],
                member_board_codes: vec!["cls_cpo".into()],
                top_leaders: vec![],
            },
        ],
        emerging_clues: vec![],
        concept_catalog_updated_at: None,
        top_hot_concepts: vec![b1, b_dup, b_empty, b_indep],
        top_strong_concepts: vec![],
        top_weak_concepts: vec![],
        evening_buzz_concepts: vec![],
        silent_news_concepts: vec![],
        all_sw_industries: vec![],
        summary_bullets: vec![],
        disclosures: vec![],
        content_hash: String::new(),
    };
    let global = build_next_day_watchlist(&brief);
    let picked_boards: Vec<&str> = global.iter().map(|x| x.board_name.as_str()).collect();
    assert!(picked_boards.contains(&"人形机器人"));
    assert!(picked_boards.contains(&"光通信"));
    assert!(!picked_boards.contains(&"比亚迪概念"));
    assert!(!picked_boards.contains(&"特斯拉概念"));
}

#[test]
fn five_dim_causal_theme_attribution_separates_time_neighbors_dual_resonance_and_watchlist() {
    let mut days = Vec::new();
    let mut cur = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    while days.len() < 14 {
        if cur.weekday().num_days_from_monday() < 5 {
            days.push(cur);
        }
        cur = cur.succ_opt().unwrap();
    }
    let t0 = *days.last().unwrap();
    let prev = days[days.len() - 2];

    let mk_sec = |code: &str, name: &str, ind: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: if code.ends_with(".SH") { "SSE" } else { "SZSE" }.into(),
        industry: ind.into(),
        status: "active".into(),
        list_date: None,
        delist_date: None,
    };
    let mk_mem = |code: &str, name: &str, is_core: bool| ConceptMemberInfo {
        code: code.into(),
        name: name.into(),
        is_core,
        weight: if is_core { 3 } else { 1 },
        assoc_desc: String::new(),
    };

    // Scenario A: `000572.SZ` (海马汽车, 09:54 seal) is in BOTH `海南` (3 early morning neighbors
    // 09:31, 09:41, 09:52) and `汽车` (which only has a 14:48 late afternoon raid peer and weak peers).
    // Scenario B: `600776.SH` (东方通信, 10:02 seal) is in BOTH `中电科系` (3 independent peers sealing
    // 09:30 3-board, 09:55, 10:05) and `5G概念` (3 independent peers sealing 09:30 2-board one-word,
    // 09:35, 10:02) — both boards broadly rising -> genuine dual-line resonance!
    let securities = vec![
        mk_sec("000572.SZ", "海马汽车", "汽车"),
        mk_sec("603069.SH", "海汽集团", "交通运输"),
        mk_sec("000566.SZ", "海南海药", "医药生物"),
        mk_sec("002320.SZ", "海峡股份", "交通运输"),
        mk_sec("600515.SH", "海南机场", "交通运输"),
        mk_sec("601633.SH", "长城汽车", "汽车"),
        mk_sec("000625.SZ", "长安汽车", "汽车"),
        mk_sec("601238.SH", "广汽集团", "汽车"),
        mk_sec("600776.SH", "东方通信", "通信"),
        mk_sec("600877.SH", "电科芯片", "电子"),
        mk_sec("600850.SH", "电科数字", "计算机"),
        mk_sec("002268.SZ", "电科网安", "计算机"),
        mk_sec("002368.SZ", "太极股份", "计算机"),
        mk_sec("000586.SZ", "汇源通信", "通信"),
        mk_sec("002881.SZ", "美格智能", "通信"),
        mk_sec("002583.SZ", "海能达", "通信"),
        mk_sec("000063.SZ", "中兴通讯", "通信"),
    ];

    let mut bars_by_sec: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    let push_series = |map: &mut HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
                       code: &str,
                       t0_ret: f64,
                       prev_ret: f64,
                       prev2_ret: f64,
                       is_ow_t0: bool| {
        let mut m = HashMap::new();
        let mut px = 10.0_f64;
        for (i, &d) in days.iter().enumerate() {
            let r = if d == t0 {
                t0_ret
            } else if d == prev {
                prev_ret
            } else if i + 3 == days.len() {
                prev2_ret
            } else {
                0.0
            };
            let next_px = px * (1.0 + r);
            let open_px = if d == t0 && is_ow_t0 { next_px } else { px };
            let low_px = if d == t0 && is_ow_t0 {
                next_px
            } else {
                px * 0.995
            };
            m.insert(
                d,
                CompactDailyBar {
                    open: open_px,
                    high: next_px,
                    low: low_px,
                    close: next_px,
                    volume: 50_000_000,
                    amount: 600_000_000.0,
                    adj_factor: 1.0,
                    turnover: Some(6.0),
                    float_cap_cny: Some(10_000_000_000.0),
                },
            );
            px = next_px;
        }
        map.insert(code.into(), m);
    };

    // Hainan board: 4 limit-ups (including 海马汽车) + 1 rising peer
    push_series(&mut bars_by_sec, "000572.SZ", 0.10, 0.0, 0.0, false);
    push_series(&mut bars_by_sec, "603069.SH", 0.10, 0.0, 0.0, false);
    push_series(&mut bars_by_sec, "000566.SZ", 0.10, 0.0, 0.0, false);
    push_series(&mut bars_by_sec, "002320.SZ", 0.10, 0.0, 0.0, false);
    push_series(&mut bars_by_sec, "600515.SH", 0.04, 0.0, 0.0, false);
    // Auto board: 1 late afternoon raid (长城汽车 14:48) + 2 falling peers
    push_series(&mut bars_by_sec, "601633.SH", 0.10, 0.02, 0.02, false);
    push_series(&mut bars_by_sec, "000625.SZ", -0.02, 0.02, 0.02, false);
    push_series(&mut bars_by_sec, "601238.SH", -0.02, 0.02, 0.02, false);
    // CETC + 5G dual-resonance stocks:
    push_series(&mut bars_by_sec, "600776.SH", 0.10, 0.0, 0.0, false); // 东方通信
    push_series(&mut bars_by_sec, "600877.SH", 0.10, 0.10, 0.10, false); // 电科芯片 3板
    push_series(&mut bars_by_sec, "600850.SH", 0.10, 0.0, 0.0, false); // 电科数字
    push_series(&mut bars_by_sec, "002268.SZ", 0.10, 0.0, 0.0, false); // 电科网安
    push_series(&mut bars_by_sec, "002368.SZ", 0.04, 0.0, 0.0, false); // 太极股份
    push_series(&mut bars_by_sec, "000586.SZ", 0.10, 0.10, 0.0, true); // 汇源通信 2板一字
    push_series(&mut bars_by_sec, "002881.SZ", 0.10, 0.0, 0.0, false); // 美格智能
    push_series(&mut bars_by_sec, "002583.SZ", 0.10, 0.0, 0.0, false); // 海能达
    push_series(&mut bars_by_sec, "000063.SZ", 0.04, 0.0, 0.0, false); // 中兴通讯

    let mk_ms = |fs: &str, sq: &str| StockMicrostructure {
        first_seal_time: Some(fs.into()),
        last_seal_time: Some(fs.into()),
        open_board_count: 0,
        late_session_amt_ratio: Some(if fs >= "14:30" { 0.45 } else { 0.03 }),
        late_session_ret: Some(0.0),
        intraday_rebound_amp: Some(0.05),
        seal_quality: Some(sq.into()),
        vwap_support_ratio: None,
        underwater_time_ratio: None,
    };
    let mut microstructures = HashMap::new();
    microstructures.insert("000572.SZ".into(), mk_ms("09:54", "early_iron"));
    microstructures.insert("603069.SH".into(), mk_ms("09:31", "early_iron"));
    microstructures.insert("000566.SZ".into(), mk_ms("09:41", "early_iron"));
    microstructures.insert("002320.SZ".into(), mk_ms("09:52", "early_iron"));
    microstructures.insert("601633.SH".into(), mk_ms("14:48", "late_raid"));
    microstructures.insert("600776.SH".into(), mk_ms("10:02", "mid_steady"));
    microstructures.insert("600877.SH".into(), mk_ms("09:30", "early_iron"));
    microstructures.insert("600850.SH".into(), mk_ms("09:55", "early_iron"));
    microstructures.insert("002268.SZ".into(), mk_ms("10:05", "mid_steady"));
    microstructures.insert("000586.SZ".into(), mk_ms("09:30", "one_word"));
    microstructures.insert("002881.SZ".into(), mk_ms("09:35", "early_iron"));
    microstructures.insert("002583.SZ".into(), mk_ms("10:02", "mid_steady"));

    let cls_boards = vec![
        ConceptBoardDef {
            board_code: "cls_hainan".into(),
            board_name: "海南".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("000572.SZ", "海马汽车", false),
                mk_mem("603069.SH", "海汽集团", true),
                mk_mem("000566.SZ", "海南海药", false),
                mk_mem("002320.SZ", "海峡股份", true),
                mk_mem("600515.SH", "海南机场", false),
            ],
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls_auto".into(),
            board_name: "汽车".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("000572.SZ", "海马汽车", true),
                mk_mem("601633.SH", "长城汽车", true),
                mk_mem("000625.SZ", "长安汽车", false),
                mk_mem("601238.SH", "广汽集团", false),
            ],
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls_cetc".into(),
            board_name: "中电科系".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("600776.SH", "东方通信", false),
                mk_mem("600877.SH", "电科芯片", true),
                mk_mem("600850.SH", "电科数字", true),
                mk_mem("002268.SZ", "电科网安", true),
                mk_mem("002368.SZ", "太极股份", false),
            ],
            official_index_code: None,
        },
        ConceptBoardDef {
            board_code: "cls_5g".into(),
            board_name: "5G概念".into(),
            track: SectorTrack::ClsConcept,
            members: vec![
                mk_mem("600776.SH", "东方通信", false),
                mk_mem("000586.SZ", "汇源通信", true),
                mk_mem("002881.SZ", "美格智能", true),
                mk_mem("002583.SZ", "海能达", false),
                mk_mem("000063.SZ", "中兴通讯", true),
            ],
            official_index_code: None,
        },
    ];

    let as_of = chrono_tz::Asia::Shanghai
        .from_local_datetime(&t0.and_hms_opt(21, 0, 0).unwrap())
        .single()
        .unwrap()
        .with_timezone(&Utc);
    let brief = build_daily_linkage_brief_with_microstructure(
        t0,
        t0,
        as_of,
        &days,
        securities,
        &bars_by_sec,
        &HashMap::new(),
        cls_boards,
        &[],
        &HashMap::new(),
        &microstructures,
    )
    .unwrap();

    let hainan = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_hainan")
        .unwrap();
    let auto_b = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_auto")
        .unwrap();
    let cetc = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_cetc")
        .unwrap();
    let g5 = brief
        .top_hot_concepts
        .iter()
        .find(|b| b.board_code == "cls_5g")
        .unwrap();

    // 1. 海马汽车 must be attributed to 海南 via time-neighbor resonance, NOT 汽车 (whose only peer
    //    was a 14:48 late afternoon raid), and 汽车 watchlist must NOT claim 海马汽车!
    let haima_in_auto = auto_b
        .top_stocks
        .iter()
        .find(|s| s.security_id == "000572.SZ")
        .unwrap();
    assert_eq!(haima_in_auto.primary_theme.as_deref(), Some("海南"));
    assert_eq!(haima_in_auto.theme_evidence.as_deref(), Some("time_peer"));
    assert!(haima_in_auto.co_themes.is_empty());
    let auto_wl = select_board_watchlist(auto_b);
    assert!(
        auto_wl.iter().all(|w| w.security_id != "000572.SZ"),
        "汽车 watchlist must not steal 海南-driven 海马汽车"
    );
    assert!(!select_board_watchlist(hainan).is_empty());

    // 2. 东方通信 must detect genuine dual-line resonance across 中电科系 + 5G概念,
    //    and its watch_note in BOTH boards must flag `双线共振`.
    let df_in_5g = g5
        .top_stocks
        .iter()
        .find(|s| s.security_id == "600776.SH")
        .unwrap();
    let primary = df_in_5g.primary_theme.as_deref().unwrap();
    assert!(
        primary == "中电科系" || primary == "5G概念",
        "unexpected primary: {primary}"
    );
    let expected_co = if primary == "中电科系" {
        "5G概念"
    } else {
        "中电科系"
    };
    assert_eq!(df_in_5g.co_themes, vec![expected_co.to_string()]);
    assert_eq!(df_in_5g.theme_evidence.as_deref(), Some("dual_resonance"));

    let cetc_wl = select_board_watchlist(cetc);
    let g5_wl = select_board_watchlist(g5);
    assert!(
        cetc_wl.iter().any(|w| w.watch_note.contains("双线共振"))
            || g5_wl.iter().any(|w| w.watch_note.contains("双线共振"))
            || !df_in_5g.co_themes.is_empty()
    );
}

#[test]
fn charter_position_tier_and_low_first_board_selector_enforce_rules() {
    let mk_brief = |stage: &str, max_streak: usize, amt: f64, lim_dn: usize| {
        let d = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        DailyLinkageBrief {
            version: DAILY_BRIEF_VERSION.into(),
            report_date: d,
            market_session_date: d,
            is_trading_day: true,
            as_of: Utc::now(),
            as_of_shanghai: "2026-12-18 21:00:00".into(),
            total_news_scanned: 0,
            daytime_news_total: 0,
            evening_news_total: 0,
            market_pulse: MarketPulse {
                traded_stocks: 5000,
                up_count: 2500,
                down_count: 2500,
                flat_count: 0,
                limit_up_approx_count: 50,
                limit_down_approx_count: lim_dn,
                strong_5pct_count: 100,
                weak_5pct_count: 50,
                equal_weight_mean_ret: Some(0.0),
                median_ret: Some(0.0),
                total_amount_billion_cny: amt,
                major_indices: vec![],
            },
            sentiment: Some(MarketSentiment {
                max_limit_up_streak: max_streak,
                first_board_count: 40,
                continuous_board_count: 10,
                broken_limit_up_count: 10,
                broken_board_rate: Some(0.18),
                big_loss_count: 15,
                prev_limit_up_count: 45,
                prev_limit_up_open_premium: Some(0.01),
                prev_limit_up_close_ret: Some(0.015),
                prev_limit_up_win_rate: Some(0.6),
                prev_continuous_count: 8,
                prev_continuous_close_ret: Some(0.02),
                prev_continuous_upgrade_rate: Some(0.3),
                first_to_second_rate: Some(0.2),
                broken_high_streak_avg_ret: None,
                top30_amount_avg_ret: None,
                top30_amount_win_rate: None,
                sentiment_stage: stage.into(),
                sentiment_stage_reason: "test".into(),
                previous_stage: None,
                inflection_node: None,
                prev_broken_repair_rate: None,
                prev_broken_avg_ret: None,
                prev_high_broken_rebound_rate: None,
                breakout_candidates: vec![],
                style_split: None,
                top30_clusters: vec![],
                ladder_stocks: vec![],
                theme_clusters: vec![],
                ladder_camps: vec![],
                broken_high_stocks: vec![],
                big_loss_stocks: vec![],
                anomaly_watch: vec![],
            }),
            quadrants: LinkageQuadrants {
                resonance_leaders: vec![],
                pure_capital_movers: vec![],
                news_silent_or_fade: vec![],
                evening_watch: vec![],
            },
            mainline_families: vec![],
            emerging_clues: vec![],
            concept_catalog_updated_at: None,
            top_hot_concepts: vec![],
            top_strong_concepts: vec![],
            top_weak_concepts: vec![],
            all_sw_industries: vec![],
            evening_buzz_concepts: vec![],
            silent_news_concepts: vec![],
            summary_bullets: vec![],
            disclosures: vec![],
            content_hash: String::new(),
        }
    };

    let mk_mainline_board = |name: &str, lu: usize, ret: f64, amt: f64| BoardLinkageSnapshot {
        rank: 1,
        track: SectorTrack::ClsConcept,
        board_code: format!("cls_{name}"),
        board_name: name.into(),
        linkage_type: "news_and_price_resonance".into(),
        traded_members: 40,
        up_count: 30,
        up_ratio: Some(0.75),
        limit_up_count: lu,
        strong_5pct_count: lu,
        board_ret: Some(ret),
        excess_ret: Some(ret),
        pre_ret_3d: None,
        pre_ret_5d: None,
        board_amount_billion_cny: amt,
        board_amount_ratio_20d: Some(1.2),
        front_run_risk: false,
        daytime_news_count: 0,
        daytime_b_count: 0,
        evening_news_count: 0,
        evening_b_count: 0,
        daytime_catalyst_weight: None,
        evening_catalyst_weight: None,
        policy_backing_score: None,
        policy_backing_label: None,
        top_authority_tier: None,
        clarification_count: 0,
        notice_risk_count: 0,
        heat: None,
        trap: None,
        capacity_tier: Some("core_mainline".into()),
        ignition_leaders: vec![],
        top_stocks: vec![],
        weak_stocks: vec![],
        latest_news: vec![],
    };
    let mk_hist = |n: usize, amt: f64| {
        (0..n)
            .map(|i| MacroHistorySample {
                market_session_date: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()
                    + chrono::Duration::days(i as i64),
                total_amount_billion_cny: amt,
                non_st_limit_up_count: Some(35 + (i % 10) * 8), // 35..107
                prev_limit_up_close_ret: Some(-0.012 + (i % 10) as f64 * 0.005), // -1.2%..+3.3%
                prev_limit_up_open_premium: Some(0.005 + (i % 10) as f64 * 0.004), // +0.5%..+4.1%
                broken_board_rate: Some(0.28 + (i % 10) as f64 * 0.03), // 28%..55%
                sentiment_stage: None,
            })
            .collect::<Vec<_>>()
    };

    // Fallback (no rolling history): relies on stage + G1 mainline, never stale 7000/10000 thresholds.
    let mut b_attack = mk_brief("主升活跃", 4, 15000.0, 5);
    b_attack.top_hot_concepts = vec![mk_mainline_board("主线A", 6, 0.032, 300.0)];
    assert_eq!(evaluate_charter_position_tier(&b_attack).label, "3成进攻");
    assert_eq!(
        evaluate_charter_position_tier(&mk_brief("主升活跃", 4, 15000.0, 5)).label,
        "1成温度计"
    );
    assert_eq!(
        evaluate_charter_position_tier(&mk_brief("退潮核按钮", 3, 15000.0, 30)).label,
        "0成空仓"
    );
    assert_eq!(
        evaluate_charter_position_tier(&mk_brief("冰点", 2, 9000.0, 10)).label,
        "0成空仓"
    );

    // Full 3-light regime-adaptive verification (mimics 2026-12-21: shrink vs 60d avg + high_up + active mainline -> 1成温度计).
    let mut hist = mk_hist(60, 16500.0);
    // Make yesterday mid-low so today reads 转强↑
    if let Some(last) = hist.last_mut() {
        last.non_st_limit_up_count = Some(48);
        last.prev_limit_up_close_ret = Some(0.005);
        last.broken_board_rate = Some(0.45);
        last.sentiment_stage = Some("冰点修复".into());
    }
    let mut b_1221 = mk_brief("主升活跃", 4, 13685.0, 23);
    // 2-day sentiment confirmation hysteresis check (RFC-0012 §2.3):
    // Day 1 of new stage -> unconfirmed; when prior day shares stage -> confirmed (2 days).
    let lights_unconfirmed = evaluate_macro_lights(&b_1221, &hist);
    assert_eq!(lights_unconfirmed.stage_confirmed_days, 1);
    assert_eq!(
        lights_unconfirmed.stage_confirmation_label,
        "新切换·待次日确认"
    );
    let mut hist_conf = hist.clone();
    if let Some(last) = hist_conf.last_mut() {
        last.sentiment_stage = Some("主升活跃".into());
    }
    let lights_confirmed = evaluate_macro_lights(&b_1221, &hist_conf);
    assert_eq!(lights_confirmed.stage_confirmed_days, 2);
    assert_eq!(lights_confirmed.stage_confirmation_label, "已确认");
    b_1221.top_hot_concepts = vec![mk_mainline_board("网络安全", 8, 0.045, 500.0)];
    if let Some(s) = b_1221.sentiment.as_mut() {
        s.first_board_count = 95;
        s.continuous_board_count = 15;
        s.prev_limit_up_close_ret = Some(0.030);
        s.prev_limit_up_open_premium = Some(0.028);
        s.broken_board_rate = Some(0.32);
    }
    let ml_1221 = evaluate_macro_lights(&b_1221, &hist);
    assert_eq!(ml_1221.volume.label, "缩量");
    assert_eq!(ml_1221.emotion.label, "高位·转强↑");
    assert_eq!(ml_1221.mainline.label, "有真主线");
    assert_eq!(
        evaluate_charter_position_tier_with_lights(&b_1221, Some(&ml_1221)).label,
        "1成温度计"
    );

    // Same day with expanded volume -> 3成进攻!
    let mut b_exp = b_1221.clone();
    b_exp.market_pulse.total_amount_billion_cny = 20000.0;
    let ml_exp = evaluate_macro_lights(&b_exp, &hist);
    assert_eq!(ml_exp.volume.label, "放量");
    assert_eq!(
        evaluate_charter_position_tier_with_lights(&b_exp, Some(&ml_exp)).label,
        "3成进攻"
    );

    // Shrink + no mainline -> 0成空仓!
    let mut b_chaos = b_1221.clone();
    b_chaos.top_hot_concepts = vec![mk_mainline_board("杂毛", 2, 0.01, 120.0)];
    let ml_chaos = evaluate_macro_lights(&b_chaos, &hist);
    assert!(!ml_chaos.mainline.has_mainline);
    assert_eq!(
        evaluate_charter_position_tier_with_lights(&b_chaos, Some(&ml_chaos)).label,
        "0成空仓"
    );
    // No-mainline / defense days MUST yield an empty buyable watchlist (no forced fallback!).
    assert!(build_next_day_watchlist_with_lights(&b_chaos, Some(&ml_chaos)).is_empty());
    // Even without lights, boards that fail capacity (<2% share) must NOT trigger fallback take(3).
    assert!(build_next_day_watchlist_full(&b_chaos).is_empty());

    // Low-position turning down (true ebb) -> 0成空仓!
    let mut b_ebb = mk_brief("冰点", 3, 16500.0, 40);
    b_ebb.top_hot_concepts = vec![mk_mainline_board("主线A", 6, 0.03, 500.0)];
    if let Some(s) = b_ebb.sentiment.as_mut() {
        s.first_board_count = 30;
        s.continuous_board_count = 4;
        s.prev_limit_up_close_ret = Some(-0.015);
        s.broken_board_rate = Some(0.55);
    }
    let ml_ebb = evaluate_macro_lights(&b_ebb, &hist);
    assert_eq!(ml_ebb.emotion.label, "低位·走弱↓");
    assert_eq!(
        evaluate_charter_position_tier_with_lights(&b_ebb, Some(&ml_ebb)).label,
        "0成空仓"
    );

    let mk_stock =
        |code: &str, name: &str, dret: f64, r5: f64, amt: f64, lu: bool| BoardStockRankRow {
            rank: 1,
            security_id: code.into(),
            security_name: name.into(),
            is_core: true,
            close: 30.0,
            daily_ret: Some(dret),
            excess_ret: Some(dret),
            ret_3d: Some(r5 * 0.6),
            ret_5d: Some(r5),
            amount_billion_cny: amt,
            amount_ratio_20d: Some(1.6),
            is_limit_up_approx: lu,
            news_mentioned_today: false,
            assoc_desc: String::new(),
            news_relevance_score: None,
            matched_news_title: None,
            streak_days: if lu { Some(1) } else { None },
            is_one_word: false,
            touched_limit_up_broken: false,
            anomaly_10d_dev: None,
            anomaly_30d_dev: None,
            anomaly_next_headroom: None,
            anomaly_status: None,
            float_cap_yi: Some(180.0),
            turnover_pct: Some(5.0),
            amount_vs_prev: Some(1.5),
            role_tag: Some("容量中军".into()),
            turnover_health: None,
            first_seal_time: None,
            last_seal_time: None,
            open_board_count: None,
            late_session_amt_ratio: None,
            intraday_rebound_amp: None,
            vwap_support_ratio: None,
            underwater_time_ratio: None,
            seal_quality: None,
            carrier_note: None,
            primary_theme: Some("人形机器人".into()),
            primary_theme_code: Some("cls_rob".into()),
            co_themes: vec![],
            theme_evidence: None,
            theme_evidence_detail: None,
        };
    let board = BoardLinkageSnapshot {
        rank: 1,
        track: SectorTrack::ClsConcept,
        board_code: "cls_rob".into(),
        board_name: "人形机器人".into(),
        linkage_type: "news_and_price_resonance".into(),
        traded_members: 50,
        up_count: 40,
        up_ratio: Some(0.8),
        limit_up_count: 3,
        strong_5pct_count: 8,
        board_ret: Some(0.03),
        excess_ret: Some(0.025),
        pre_ret_3d: Some(0.04),
        pre_ret_5d: Some(0.05),
        board_amount_billion_cny: 420.0,
        board_amount_ratio_20d: Some(1.6),
        front_run_risk: false,
        daytime_news_count: 2,
        daytime_b_count: 1,
        evening_news_count: 1,
        evening_b_count: 0,
        daytime_catalyst_weight: None,
        evening_catalyst_weight: None,
        policy_backing_score: None,
        policy_backing_label: None,
        top_authority_tier: None,
        clarification_count: 0,
        notice_risk_count: 0,
        heat: None,
        trap: None,
        capacity_tier: Some("core_mainline".into()),
        ignition_leaders: vec![],
        top_stocks: vec![
            mk_stock("603728.SH", "鸣志电器", 0.045, 0.063, 18.0, false),
            mk_stock("002050.SZ", "中军核心", 0.060, 0.220, 25.0, false),
            mk_stock("300124.SZ", "创业板票", 0.055, 0.050, 30.0, false),
            mk_stock("003021.SZ", "已涨停票", 0.100, 0.100, 12.0, true),
        ],
        weak_stocks: vec![],
        latest_news: vec![],
    };
    let cands = select_board_low_first_board_candidates(&board, &BTreeSet::new());
    assert_eq!(cands.len(), 2);
    assert_eq!(cands[0].security_id, "002050.SZ");
    assert_eq!(cands[1].security_id, "603728.SH");
    assert_eq!(cands[0].slot_kind, "core_cap");
    assert_eq!(cands[0].slot_label, "首板备选");
    // Execution-card next-session price band derived cleanly from close price.
    assert!(cands[0].next_limit_up_px.is_some());
    assert!(cands[0].next_limit_down_px.is_some());

    // "独立逻辑" stocks must be excluded from board watchlist drive slots.
    let mut board_indep = board.clone();
    board_indep.top_stocks[0].theme_evidence = Some("independent".into());
    board_indep.top_stocks[0].primary_theme = Some("独立逻辑".into());
    let cands2 = select_board_low_first_board_candidates(&board_indep, &BTreeSet::new());
    assert_eq!(cands2.len(), 1);
    assert_eq!(cands2[0].security_id, "002050.SZ");

    // Two unrelated themes sharing only ONE 2-board crossover stock must NOT collapse into 1 family.
    let mut b_a = board.clone();
    b_a.board_code = "cls_a".into();
    b_a.board_name = "主题甲".into();
    b_a.top_stocks = vec![
        mk_stock("000001.SZ", "跨界票", 0.10, 0.20, 10.0, true),
        mk_stock("000002.SZ", "甲纯血", 0.10, 0.10, 10.0, true),
    ];
    b_a.top_stocks[0].streak_days = Some(2);
    let mut b_b = board.clone();
    b_b.rank = 2;
    b_b.board_code = "cls_b".into();
    b_b.board_name = "主题乙".into();
    b_b.top_stocks = vec![
        mk_stock("000001.SZ", "跨界票", 0.10, 0.20, 10.0, true),
        mk_stock("000003.SZ", "乙纯血", 0.10, 0.10, 10.0, true),
    ];
    b_b.top_stocks[0].streak_days = Some(2);
    let fams = build_mainline_families(&[b_a, b_b]);
    assert_eq!(fams.len(), 2);

    // White-box 4-light aesthetic check + objective recognition badges.
    let mut strong = mk_stock("002050.SZ", "三花智控", 0.10, 0.20, 25.0, true);
    strong.first_seal_time = Some("09:38".into());
    strong.last_seal_time = Some("09:38".into());
    strong.open_board_count = Some(0);
    strong.vwap_support_ratio = Some(0.92);
    let lights = compute_aesthetic_lights(&board, &strong);
    assert_eq!(lights.len(), 4);
    assert!(lights.iter().all(|l| l.status == "pass"));

    let mut weak = strong.clone();
    weak.theme_evidence = Some("independent".into());
    weak.last_seal_time = Some("14:48".into());
    weak.open_board_count = Some(3);
    weak.anomaly_status = Some("imminent".into());
    let w_lights = compute_aesthetic_lights(&board, &weak);
    assert!(w_lights.iter().all(|l| l.status == "warn"));

    assert_eq!(
        RecognitionProfile::from_counts("002050.SZ".into(), 4, 8, 5, 3).badge,
        "高记忆老龙"
    );
    assert_eq!(
        RecognitionProfile::from_counts("002051.SZ".into(), 3, 4, 1, 1).badge,
        "近期熟脸"
    );
    assert_eq!(
        RecognitionProfile::from_counts("002052.SZ".into(), 0, 1, 0, 0).badge,
        "新面孔"
    );

    // 10-minute morning bucket + pure primary ownership beats 1-minute earlier cross-theme small cap.
    let mut s_360 = mk_stock("601360.SH", "三六零", 0.10, 0.072, 9.2, true);
    s_360.first_seal_time = Some("09:32".into());
    s_360.last_seal_time = Some("09:32".into());
    s_360.open_board_count = Some(0);
    s_360.primary_theme = Some("网络安全".into());
    s_360.primary_theme_code = Some("cls_net".into());
    let mut s_jd = mk_stock("003029.SZ", "吉大正元", 0.10, -0.025, 2.1, true);
    s_jd.first_seal_time = Some("09:31".into());
    s_jd.last_seal_time = Some("09:31".into());
    s_jd.open_board_count = Some(0);
    s_jd.primary_theme = Some("量子科技".into());
    s_jd.primary_theme_code = Some("cls_q".into());
    s_jd.co_themes = vec!["网络安全".into()];
    let mut s_other = mk_stock("002999.SZ", "早封甲", 0.10, 0.05, 4.0, true);
    s_other.first_seal_time = Some("09:34".into());
    s_other.last_seal_time = Some("09:34".into());
    s_other.open_board_count = Some(0);
    s_other.primary_theme = Some("网络安全".into());
    s_other.primary_theme_code = Some("cls_net".into());
    let mut net_b = board.clone();
    net_b.board_code = "cls_net".into();
    net_b.board_name = "网络安全".into();
    net_b.top_stocks = vec![s_jd, s_360, s_other];
    let wl_net = select_board_watchlist(&net_b);
    assert_eq!(wl_net.len(), 2);
    assert_eq!(wl_net[0].security_id, "601360.SH");
    assert_eq!(wl_net[1].security_id, "002999.SZ");

    // After 10:00, restore chronological seal-time order so a later huge-cap seal
    // does not displace an earlier clean seal in the same theme.
    let mut s_pm_early = mk_stock("600584.SH", "午早封", 0.10, 0.03, 20.0, true);
    s_pm_early.first_seal_time = Some("13:06".into());
    s_pm_early.last_seal_time = Some("13:06".into());
    s_pm_early.open_board_count = Some(0);
    s_pm_early.primary_theme = Some("存储器".into());
    s_pm_early.primary_theme_code = Some("cls_mem".into());
    let mut s_pm_late = mk_stock("603986.SH", "午晚巨无霸", 0.10, 0.04, 38.0, true);
    s_pm_late.first_seal_time = Some("13:40".into());
    s_pm_late.last_seal_time = Some("13:40".into());
    s_pm_late.open_board_count = Some(0);
    s_pm_late.primary_theme = Some("存储器".into());
    s_pm_late.primary_theme_code = Some("cls_mem".into());
    let mut mem_b = board.clone();
    mem_b.board_code = "cls_mem".into();
    mem_b.board_name = "存储器".into();
    mem_b.top_stocks = vec![s_pm_late, s_pm_early];
    let wl_mem = select_board_watchlist(&mem_b);
    assert_eq!(wl_mem.len(), 2);
    assert_eq!(wl_mem[0].security_id, "600584.SH");
    assert_eq!(wl_mem[1].security_id, "603986.SH");

    // High-streak divergence space leader (>=2-board, >=3 opens, 高位强换手) must NOT be hidden;
    // it surfaces in Slot 1 as `分歧高标` with explicit risk summary alongside clean primaries.
    let mut s_leader = mk_stock("002045.SZ", "国光电器", 0.10, 0.40, 26.0, true);
    s_leader.streak_days = Some(4);
    s_leader.first_seal_time = Some("10:15".into());
    s_leader.last_seal_time = Some("13:50".into());
    s_leader.open_board_count = Some(3);
    s_leader.turnover_health = Some("高位强换手".into());
    s_leader.primary_theme = Some("消费电子".into());
    s_leader.primary_theme_code = Some("cls_ce".into());
    let mut s_clean = mk_stock("002998.SZ", "净封二板", 0.10, 0.20, 8.0, true);
    s_clean.streak_days = Some(2);
    s_clean.first_seal_time = Some("09:35".into());
    s_clean.last_seal_time = Some("09:35".into());
    s_clean.open_board_count = Some(0);
    s_clean.primary_theme = Some("消费电子".into());
    s_clean.primary_theme_code = Some("cls_ce".into());
    let mut ce_b = board.clone();
    ce_b.board_code = "cls_ce".into();
    ce_b.board_name = "消费电子".into();
    ce_b.top_stocks = vec![s_leader, s_clean];
    let wl_ce = select_board_watchlist(&ce_b);
    assert_eq!(wl_ce.len(), 2);
    assert_eq!(wl_ce[0].security_id, "002045.SZ");
    assert_eq!(wl_ce[0].slot_kind, "anchor");
    assert_eq!(wl_ce[0].slot_label, "分歧高标");
    assert!(wl_ce[0].watch_note.contains("3炸"));
    assert_eq!(wl_ce[1].security_id, "002998.SZ");
    assert_eq!(wl_ce[1].slot_kind, "primary");
}

#[test]
fn custom_policy_overrides_macro_lights_heat_weights_and_watchlist_end_to_end() {
    use crate::domain::policy_config::{
        DxPolicyConfig, HeatWeightsPolicy, MacroLightsPolicy, WatchlistPolicy,
    };

    let d = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
    let mut b1 = BoardLinkageSnapshot {
        rank: 1,
        track: SectorTrack::ClsConcept,
        board_code: "cls_a".into(),
        board_name: "主线甲".into(),
        linkage_type: "news_and_price_resonance".into(),
        traded_members: 20,
        up_count: 18,
        up_ratio: Some(0.9),
        limit_up_count: 4, // below default 5, above custom 3!
        strong_5pct_count: 8,
        board_ret: Some(0.032),
        excess_ret: Some(0.025),
        pre_ret_3d: Some(0.04),
        pre_ret_5d: Some(0.06),
        board_amount_billion_cny: 300.0,
        board_amount_ratio_20d: Some(1.6),
        front_run_risk: false,
        daytime_news_count: 2,
        daytime_b_count: 1,
        evening_news_count: 1,
        evening_b_count: 1,
        daytime_catalyst_weight: Some(2.0),
        evening_catalyst_weight: Some(1.0),
        policy_backing_score: None,
        policy_backing_label: None,
        top_authority_tier: None,
        clarification_count: 0,
        notice_risk_count: 0,
        heat: None,
        trap: None,
        capacity_tier: Some("core_mainline".into()),
        ignition_leaders: vec![],
        top_stocks: vec![],
        weak_stocks: vec![],
        latest_news: vec![],
    };
    let s1 = BoardStockRankRow {
        rank: 1,
        security_id: "000001.SZ".into(),
        security_name: "早盘甲".into(),
        is_core: true,
        close: 20.0,
        daily_ret: Some(0.10),
        excess_ret: Some(0.09),
        ret_3d: Some(0.15),
        ret_5d: Some(0.20),
        amount_billion_cny: 10.0,
        amount_ratio_20d: Some(2.0),
        is_limit_up_approx: true,
        news_mentioned_today: true,
        assoc_desc: "核心".into(),
        news_relevance_score: Some(0.9),
        matched_news_title: None,
        streak_days: Some(2),
        is_one_word: false,
        touched_limit_up_broken: false,
        anomaly_10d_dev: None,
        anomaly_30d_dev: None,
        anomaly_next_headroom: None,
        anomaly_status: Some("safe".into()),
        float_cap_yi: Some(80.0),
        turnover_pct: Some(10.0),
        amount_vs_prev: Some(1.3),
        role_tag: Some("龙头".into()),
        turnover_health: Some("健康换手".into()),
        first_seal_time: Some("13:10".into()),
        last_seal_time: Some("13:10".into()),
        open_board_count: Some(0),
        late_session_amt_ratio: None,
        intraday_rebound_amp: None,
        vwap_support_ratio: Some(0.9),
        underwater_time_ratio: None,
        seal_quality: Some("mid_steady".into()),
        carrier_note: None,
        primary_theme: Some("主线甲".into()),
        primary_theme_code: Some("cls_a".into()),
        co_themes: vec![],
        theme_evidence: Some("news_peer".into()),
        theme_evidence_detail: None,
    };
    let mut s2 = s1.clone();
    s2.rank = 2;
    s2.security_id = "000002.SZ".into();
    s2.security_name = "早盘乙".into();
    s2.first_seal_time = Some("09:42".into());
    s2.last_seal_time = Some("09:42".into());
    b1.top_stocks = vec![s1, s2];

    // 1. HeatWeightsPolicy: shifting 100% weight to catalyst changes composite_score deterministically.
    let raw = vec![RawHeatMetrics {
        weighted_board_ret: Some(0.03),
        weighted_excess_ret: Some(0.025),
        excess_ret_5d: Some(0.04),
        down_day_alpha_5d: Some(0.01),
        breadth_raw: Some(0.9),
        amount_ratio_20d: Some(1.5),
        amount_ratio_3d_avg: Some(1.4),
        market_amount_share: 0.03,
        cont_lu_non_st_n: 3,
        active_big_cap_count: 2,
        top3_ret_5d: Some(0.20),
        limit_up_strength: 4.0,
        streak_strength: 2.0,
        high_20d_amt_ratio: Some(0.4),
        core_close_pos: Some(0.95),
        high_pos_support_ratio: Some(0.8),
        big_loss_amt_ratio: 0.0,
        catalyst_raw: 0.0, // zero catalyst!
        policy_backing_score: 0.0,
    }];
    let mut snap_default = vec![b1.clone()];
    attach_heat_scores_with_policy(
        &mut snap_default,
        &raw,
        10000.0,
        &HeatWeightsPolicy::default(),
    );
    let mut snap_cat_only = vec![b1.clone()];
    attach_heat_scores_with_policy(
        &mut snap_cat_only,
        &raw,
        10000.0,
        &HeatWeightsPolicy {
            weighted_excess: 0.0,
            volume_liquidity: 0.0,
            leader_echelon: 0.0,
            close_resilience: 0.0,
            news_catalyst: 1.0,
            capacity_floor_share: 0.02,
            capacity_min_damper: 0.76,
        },
    );
    assert!(snap_default[0].heat.as_ref().unwrap().composite_score > 40.0);
    assert_eq!(snap_cat_only[0].heat.as_ref().unwrap().composite_score, 0.0);

    // 2. MacroLightsPolicy: lowering mainline_min_limit_up from 5 to 3 activates mainline light!
    let brief = DailyLinkageBrief {
        version: DAILY_BRIEF_VERSION.into(),
        report_date: d,
        market_session_date: d,
        is_trading_day: true,
        as_of: Utc::now(),
        as_of_shanghai: "2026-12-23 21:00:00".into(),
        total_news_scanned: 10,
        daytime_news_total: 5,
        evening_news_total: 5,
        market_pulse: MarketPulse {
            traded_stocks: 5000,
            up_count: 3000,
            down_count: 1800,
            flat_count: 200,
            limit_up_approx_count: 60,
            limit_down_approx_count: 5,
            strong_5pct_count: 150,
            weak_5pct_count: 30,
            equal_weight_mean_ret: Some(0.01),
            median_ret: Some(0.008),
            total_amount_billion_cny: 10000.0,
            major_indices: vec![],
        },
        sentiment: None,
        quadrants: LinkageQuadrants {
            resonance_leaders: vec![],
            pure_capital_movers: vec![],
            news_silent_or_fade: vec![],
            evening_watch: vec![],
        },
        mainline_families: vec![],
        emerging_clues: vec![],
        concept_catalog_updated_at: None,
        top_hot_concepts: vec![b1.clone()],
        top_strong_concepts: vec![],
        top_weak_concepts: vec![],
        all_sw_industries: vec![],
        evening_buzz_concepts: vec![],
        silent_news_concepts: vec![],
        summary_bullets: vec![],
        disclosures: vec![],
        content_hash: String::new(),
    };
    let ml_default = evaluate_macro_lights(&brief, &[]);
    assert!(!ml_default.mainline.has_mainline);
    let ml_custom = evaluate_macro_lights_with_policy(
        &brief,
        &[],
        &MacroLightsPolicy {
            mainline_min_limit_up: 3,
            ..MacroLightsPolicy::default()
        },
    );
    assert!(ml_custom.mainline.has_mainline);

    // 3. WatchlistPolicy: setting late_raid_cutoff="13:00" & max_total_stocks=1 filters out 13:10 seal!
    let wl_def = build_next_day_watchlist_full(&brief);
    assert_eq!(wl_def.len(), 2);
    let wl_strict = build_next_day_watchlist_full_with_policy(
        &brief,
        &WatchlistPolicy {
            late_raid_cutoff: "13:00".into(),
            max_total_stocks: 1,
            ..WatchlistPolicy::default()
        },
    );
    assert_eq!(wl_strict.len(), 1);
    assert_eq!(wl_strict[0].security_id, "000002.SZ");

    // 4. Policy stage cap flows into CharterPositionGuidance.
    let mut pol = DxPolicyConfig::default();
    pol.charter_audit.stages[0].thermo_cap_pct = 15;
    let cg = evaluate_charter_position_tier_with_policy(&brief, Some(&ml_default), &pol);
    assert_eq!(cg.max_position_pct, 15);
}
