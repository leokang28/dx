use super::*;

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
