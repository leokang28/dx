use super::*;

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
