use super::*;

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
