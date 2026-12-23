use super::*;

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
