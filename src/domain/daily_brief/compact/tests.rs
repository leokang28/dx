use super::*;
use crate::domain::market_catalog::SectorTrack;

fn sample_board(code: &str, name: &str, rank: usize) -> BoardLinkageSnapshot {
    let stocks: Vec<BoardStockRankRow> = (1..=8)
        .map(|i| BoardStockRankRow {
            rank: i,
            security_id: format!("0000{i:02}.SZ"),
            security_name: format!("样本股{i}"),
            is_core: i <= 3,
            close: 18.5 + i as f64,
            daily_ret: Some(0.0998),
            excess_ret: Some(0.085),
            ret_3d: Some(0.22),
            ret_5d: Some(0.31),
            amount_billion_cny: 24.5,
            amount_ratio_20d: Some(2.4),
            is_limit_up_approx: i <= 4,
            news_mentioned_today: true,
            assoc_desc: "核心算力产业链配套业务说明文本用于验证归一化去重体积缩减".into(),
            news_relevance_score: Some(0.88),
            matched_news_title: Some("算力基础设施高质量发展行动计划正式印发".into()),
            streak_days: Some(if i == 1 { 3 } else { 1 }),
            is_one_word: false,
            touched_limit_up_broken: false,
            anomaly_10d_dev: Some(0.35),
            anomaly_30d_dev: Some(0.45),
            anomaly_next_headroom: Some(0.65),
            anomaly_status: Some("safe".into()),
            float_cap_yi: Some(120.0),
            turnover_pct: Some(12.5),
            amount_vs_prev: Some(1.6),
            role_tag: Some("龙头".into()),
            turnover_health: Some("良性换手".into()),
            first_seal_time: Some("09:38".into()),
            last_seal_time: Some("09:38".into()),
            open_board_count: Some(0),
            late_session_amt_ratio: Some(0.08),
            intraday_rebound_amp: Some(0.02),
            vwap_support_ratio: Some(0.95),
            underwater_time_ratio: Some(0.02),
            seal_quality: Some("early_iron".into()),
            carrier_note: Some("早盘核心换手".into()),
            primary_theme: Some(name.into()),
            primary_theme_code: Some(code.into()),
            co_themes: vec![],
            theme_evidence: Some("news_peer".into()),
            theme_evidence_detail: Some("同题材共振".into()),
        })
        .collect();

    BoardLinkageSnapshot {
        rank,
        track: SectorTrack::ClsConcept,
        board_code: code.into(),
        board_name: name.into(),
        linkage_type: "news_and_price_resonance".into(),
        traded_members: 28,
        up_count: 24,
        up_ratio: Some(0.857),
        limit_up_count: 5,
        strong_5pct_count: 11,
        board_ret: Some(0.045),
        excess_ret: Some(0.038),
        pre_ret_3d: Some(0.06),
        pre_ret_5d: Some(0.09),
        board_amount_billion_cny: 320.5,
        board_amount_ratio_20d: Some(1.9),
        front_run_risk: false,
        daytime_news_count: 4,
        daytime_b_count: 2,
        evening_news_count: 3,
        evening_b_count: 2,
        daytime_catalyst_weight: Some(2.6),
        evening_catalyst_weight: Some(2.1),
        policy_backing_score: Some(1.8),
        policy_backing_label: Some("T2部委政策加持".into()),
        top_authority_tier: None,
        clarification_count: 0,
        notice_risk_count: 0,
        heat: Some(BoardHeatBreakdown {
            composite_score: 88.5,
            deviation_score: 90.0,
            capital_score: 87.0,
            leader_score: 92.0,
            resilience_score: 84.0,
            catalyst_score: 86.0,
            weighted_board_ret: Some(0.046),
            weighted_excess_ret: Some(0.039),
            excess_ret_5d: Some(0.08),
            down_day_alpha_5d: Some(0.02),
            amount_ratio_3d_avg: Some(1.8),
            market_amount_share: 0.042,
            active_big_cap_count: 3,
            top3_ret_5d: Some(0.28),
            high_20d_amt_ratio: Some(0.45),
            core_close_pos: Some(0.92),
            high_pos_support_ratio: Some(0.75),
            big_loss_amt_ratio: 0.01,
            catalyst_weighted_raw: Some(3.2),
            policy_backing_score: Some(1.8),
        }),
        trap: None,
        capacity_tier: Some("core_mainline".into()),
        ignition_leaders: vec!["000001.SZ 样本股1 (09:38)".into()],
        top_stocks: stocks,
        weak_stocks: vec![],
        latest_news: vec![],
    }
}

fn sample_brief() -> DailyLinkageBrief {
    let b1 = sample_board("cls82534", "华为昇腾", 1);
    let b2 = sample_board("cls82452", "CPO", 2);
    let b3 = sample_board("cls82999", "商业航天", 3);
    let d = NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
    let mut brief = DailyLinkageBrief {
        version: DAILY_BRIEF_VERSION.into(),
        report_date: d,
        market_session_date: d,
        is_trading_day: true,
        as_of: Utc::now(),
        as_of_shanghai: "2026-12-23 21:00:00".into(),
        total_news_scanned: 120,
        daytime_news_total: 80,
        evening_news_total: 40,
        market_pulse: MarketPulse {
            traded_stocks: 5100,
            up_count: 3400,
            down_count: 1500,
            flat_count: 200,
            limit_up_approx_count: 72,
            limit_down_approx_count: 6,
            strong_5pct_count: 210,
            weak_5pct_count: 45,
            equal_weight_mean_ret: Some(0.0112),
            median_ret: Some(0.0085),
            total_amount_billion_cny: 1620.5,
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
        // Same 3 boards appear across hot, strong, evening, and silent lists (classic 4x nesting).
        top_hot_concepts: vec![b1.clone(), b2.clone(), b3.clone()],
        top_strong_concepts: vec![b1.clone(), b2.clone(), b3.clone()],
        top_weak_concepts: vec![],
        all_sw_industries: vec![],
        evening_buzz_concepts: vec![b1.clone(), b2.clone(), b3.clone()],
        silent_news_concepts: vec![b1, b2, b3],
        summary_bullets: vec!["主线明确".into()],
        disclosures: vec!["盘后统计".into()],
        content_hash: String::new(),
    };
    brief.content_hash = compute_brief_hash(&brief).unwrap();
    brief
}

#[test]
fn normalized_brief_envelope_roundtrips_and_shrinks_overlapping_boards_by_over_40_percent() {
    let brief = sample_brief();
    let raw_bytes = serde_json::to_vec(&brief).unwrap();

    let env = NormalizedBriefEnvelope::from_brief(&brief);
    assert_eq!(env.boards_by_code.len(), 3);
    assert_eq!(env.top_hot_codes, vec!["cls82534", "cls82452", "cls82999"]);
    let norm_bytes = serde_json::to_vec(&env).unwrap();

    let savings_ratio = 1.0 - (norm_bytes.len() as f64 / raw_bytes.len() as f64);
    assert!(
        savings_ratio >= 0.40,
        "expected >=40% size reduction on overlapping lists, got {:.1}% (raw={}, norm={})",
        savings_ratio * 100.0,
        raw_bytes.len(),
        norm_bytes.len()
    );

    let restored = env.into_brief();
    assert_eq!(restored.top_hot_concepts.len(), 3);
    assert_eq!(restored.top_strong_concepts.len(), 3);
    assert_eq!(restored.evening_buzz_concepts.len(), 3);
    assert_eq!(restored.silent_news_concepts.len(), 3);
    assert_eq!(compute_brief_hash(&restored).unwrap(), brief.content_hash);
}

#[test]
fn compact_daily_brief_summary_fits_under_20_kib_budget() {
    let brief = sample_brief();
    let lights = evaluate_macro_lights(&brief, &[]);
    let wl = build_next_day_watchlist_with_lights(&brief, Some(&lights));
    let compact = build_compact_daily_brief_summary(&brief, &lights, &wl);

    assert_eq!(compact.schema_version, COMPACT_BRIEF_SCHEMA_VERSION);
    assert_eq!(compact.top_mainlines.len(), 3);
    let bytes = serde_json::to_vec(&compact).unwrap();
    assert!(
        bytes.len() < 20 * 1024,
        "compact summary exceeded 20 KiB budget: {} bytes",
        bytes.len()
    );
}
