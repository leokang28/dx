use super::*;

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
