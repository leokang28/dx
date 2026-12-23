use super::*;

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
