use super::*;
use crate::domain::{
    daily_brief::build_daily_linkage_brief_with_microstructure,
    market_catalog::{
        CompactDailyBar, ConceptBoardDef, ConceptMemberInfo, SectorTrack, SecurityMeta,
    },
    microstructure::StockMicrostructure,
};
use chrono::NaiveDate;
use chrono::{Datelike, TimeZone, Utc};
use std::collections::HashMap;

#[test]
fn pit_scorecard_separates_anchor_turnover_carrier_from_late_raid_and_keeps_failed_samples() {
    let mut days = Vec::new();
    let mut cur = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
    while days.len() < 18 {
        if cur.weekday().num_days_from_monday() < 5 {
            days.push(cur);
        }
        cur += chrono::Duration::days(1);
    }
    let mk_sec = |code: &str, name: &str| SecurityMeta {
        code: code.into(),
        name: name.into(),
        exchange: "SZ".into(),
        industry: "计算机".into(),
        status: "在市".into(),
        list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
        delist_date: None,
    };
    let secs = vec![
        mk_sec("000158.SZ", "一字锚龙"),
        mk_sec("002261.SZ", "换手载体"),
        mk_sec("002300.SZ", "尾盘偷袭"),
        mk_sec("002350.SZ", "盘中跟风"),
        mk_sec("002400.SZ", "普通成员"),
    ];

    // Day i=15 is signal day T; i=16 is T+1; i=17 is T+2 (so we test both 1d & partial 3d!).
    let t_idx = 15;
    let mut daily_bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
    let mut sc_bars: HashMap<String, HashMap<NaiveDate, ScorecardBar>> = HashMap::new();
    for m in &secs {
        let mut mp = HashMap::new();
        let mut smp = HashMap::new();
        let mut px = 10.0_f64;
        for (di, &d) in days.iter().enumerate() {
            let (open, high, low, close) = if di == t_idx - 1
                && (m.code == "000158.SZ" || m.code == "002261.SZ")
            {
                let lim = px * 1.10;
                (px * 1.01, lim, px, lim) // 1st board yesterday so today is 2nd board!
            } else if di == t_idx {
                if m.code == "000158.SZ" {
                    let lim = px * 1.10;
                    (lim, lim, lim, lim) // 2-board one-word height anchor
                } else if m.code == "002261.SZ" || m.code == "002300.SZ" || m.code == "002350.SZ" {
                    let lim = px * 1.10;
                    (px * 1.01, lim, px, lim) // turnover limit-up
                } else {
                    (px, px * 1.03, px * 0.99, px * 1.02)
                }
            } else if di == t_idx + 1 {
                if m.code == "000158.SZ" || m.code == "002261.SZ" {
                    // Strong continuation next day (+10% upgrade!)
                    let lim = px * 1.10;
                    (px * 1.04, lim, px * 1.02, lim)
                } else if m.code == "002300.SZ" {
                    // Late raid fails badly next day (-6% drawdown -> MUST be preserved!)
                    (px * 0.97, px * 0.98, px * 0.93, px * 0.94)
                } else {
                    (px, px * 1.01, px * 0.99, px)
                }
            } else {
                (px, px * 1.01, px * 0.99, px * 1.002)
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
                    amount: 1.5e9,
                    turnover: Some(8.0),
                    float_cap_cny: Some(20.0e9),
                },
            );
            smp.insert(
                d,
                ScorecardBar {
                    open,
                    high,
                    close,
                    adj_factor: 1.0,
                },
            );
            px = close;
        }
        daily_bars.insert(m.code.clone(), mp);
        sc_bars.insert(m.code.clone(), smp);
    }

    let boards = vec![ConceptBoardDef {
        board_code: "cls_ascend".into(),
        board_name: "华为昇腾".into(),
        track: SectorTrack::ClsConcept,
        official_index_code: None,
        members: secs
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

    let mut micros = HashMap::new();
    micros.insert(
        "000158.SZ".into(),
        StockMicrostructure {
            first_seal_time: Some("09:30".into()),
            last_seal_time: Some("09:30".into()),
            open_board_count: 0,
            late_session_amt_ratio: Some(0.05),
            late_session_ret: Some(0.0),
            intraday_rebound_amp: Some(0.0),
            seal_quality: Some("one_word".into()),
            vwap_support_ratio: None,
            underwater_time_ratio: None,
        },
    );
    micros.insert(
        "002261.SZ".into(),
        StockMicrostructure {
            first_seal_time: Some("09:34".into()),
            last_seal_time: Some("09:34".into()),
            open_board_count: 0,
            late_session_amt_ratio: Some(0.06),
            late_session_ret: Some(0.0),
            intraday_rebound_amp: Some(0.09),
            seal_quality: Some("early_iron".into()),
            vwap_support_ratio: None,
            underwater_time_ratio: None,
        },
    );
    micros.insert(
        "002300.SZ".into(),
        StockMicrostructure {
            first_seal_time: Some("14:36".into()),
            last_seal_time: Some("14:36".into()),
            open_board_count: 0,
            late_session_amt_ratio: Some(0.55),
            late_session_ret: Some(0.06),
            intraday_rebound_amp: Some(0.09),
            seal_quality: Some("late_raid".into()),
            vwap_support_ratio: None,
            underwater_time_ratio: None,
        },
    );
    micros.insert(
        "002350.SZ".into(),
        StockMicrostructure {
            first_seal_time: Some("13:28".into()),
            last_seal_time: Some("13:28".into()),
            open_board_count: 0,
            late_session_amt_ratio: Some(0.10),
            late_session_ret: Some(0.0),
            intraday_rebound_amp: Some(0.09),
            seal_quality: Some("mid_steady".into()),
            vwap_support_ratio: None,
            underwater_time_ratio: None,
        },
    );

    let mut briefs = Vec::new();
    for idx in [t_idx, t_idx + 1] {
        let d = days[idx];
        let as_of = chrono_tz::Asia::Shanghai
            .from_local_datetime(&d.and_hms_opt(21, 0, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let ms = if idx == t_idx {
            &micros
        } else {
            &HashMap::new()
        };
        let b = build_daily_linkage_brief_with_microstructure(
            d,
            d,
            as_of,
            &days[..=idx],
            secs.clone(),
            &daily_bars,
            &HashMap::new(),
            boards.clone(),
            &[],
            &HashMap::new(),
            ms,
        )
        .unwrap();
        briefs.push(b);
    }

    // Verify carrier_note on signal day T:
    let b_t = &briefs[0].top_hot_concepts[0];
    let r_anchor = b_t
        .top_stocks
        .iter()
        .find(|s| s.security_id == "000158.SZ")
        .unwrap();
    let r_turn = b_t
        .top_stocks
        .iter()
        .find(|s| s.security_id == "002261.SZ")
        .unwrap();
    let r_mid = b_t
        .top_stocks
        .iter()
        .find(|s| s.security_id == "002350.SZ")
        .unwrap();
    assert_eq!(r_anchor.carrier_note.as_deref(), Some("2板一字锚·仅观望"));
    assert_eq!(r_turn.carrier_note.as_deref(), Some("一字锚·次强换手"));
    assert_eq!(r_mid.carrier_note, None);

    let sc = compute_signal_scorecard(&briefs, &sc_bars, 25);
    assert_eq!(sc.evaluated_sessions, 1);
    assert_eq!(sc.minute_sessions, 1);
    assert!(sc.price_outcomes_available);

    // Verify compact ScorecardDaySummary JSON roundtrip & exact bar-key extraction produce identical output!
    let compact_days: Vec<ScorecardDaySummary> = briefs
        .iter()
        .map(|b| {
            let v = serde_json::to_value(extract_scorecard_day_summary(b)).unwrap();
            serde_json::from_value(v).unwrap()
        })
        .collect();
    let keys = collect_scorecard_bar_keys(&compact_days);
    assert!(!keys.is_empty());
    assert!(keys.contains(&(days[t_idx], "002261.SZ".into())));
    assert!(keys.contains(&(days[t_idx + 1], "002261.SZ".into())));
    let sc2 = compute_signal_scorecard_from_days(&compact_days, &sc_bars, 25);
    assert_eq!(
        serde_json::to_value(&sc).unwrap(),
        serde_json::to_value(&sc2).unwrap()
    );

    let anchor_b = sc
        .carrier_buckets
        .iter()
        .find(|b| b.key == "carrier_anchor_turnover")
        .unwrap();
    assert_eq!(anchor_b.sample_count, 1);
    assert_eq!(anchor_b.upgrade_or_retain_rate_1d, Some(1.0));
    assert!(anchor_b.close_ret_1d_median.unwrap() > 0.09);
    assert_eq!(anchor_b.win_count, 1);
    assert_eq!(anchor_b.cases.len(), 1);
    assert_eq!(anchor_b.cases[0].code, "002261.SZ");

    let late_b = sc
        .carrier_buckets
        .iter()
        .find(|b| b.key == "carrier_late_raid")
        .unwrap();
    assert_eq!(late_b.sample_count, 1);
    assert_eq!(late_b.big_drawdown_rate_1d, Some(1.0));
    assert!(late_b.close_ret_1d_median.unwrap() < -0.05);
    assert!(late_b.small_sample_warning);
    assert_eq!(late_b.fail_count, 1);
    assert_eq!(late_b.cases[0].verdict, "证伪");
}

#[test]
fn scorecard_uses_date_aware_limit_threshold_for_pre_reform_chinext() {
    let d_t = NaiveDate::from_ymd_opt(2020, 7, 15).unwrap();
    let d_1 = NaiveDate::from_ymd_opt(2020, 7, 16).unwrap();
    let days = vec![
        ScorecardDaySummary {
            market_session_date: d_t,
            equal_weight_mean_ret: Some(0.01),
            has_minute_data: true,
            top10_board_codes: vec!["cls80001".into()],
            mainline_top5: vec![ScorecardBoardRef {
                board_code: "cls80001".into(),
                board_name: "芯片".into(),
                rank: 1,
                board_amount_billion_cny: 120.0,
                trap_verdict: Some("clean".into()),
                trap_label: None,
                top_authority_tier: None,
                front_run_risk: false,
                members: vec![("300001.SZ".into(), "特锐德".into())],
            }],
            evening_top5: Vec::new(),
            carriers: vec![ScorecardCarrierRef {
                security_id: "300001.SZ".into(),
                security_name: "特锐德".into(),
                board_name: "芯片".into(),
                board_rank: 1,
                board_has_one_word: false,
                is_one_word: false,
                streak_days: Some(1),
                first_seal_time: Some("09:42".into()),
                last_seal_time: Some("09:42".into()),
                open_board_count: Some(0),
                turnover_health: Some("健康换手".into()),
                primary_theme_code: Some("cls80001".into()),
                seal_quality: Some("early_iron".into()),
                carrier_note: None,
                role_tag: Some("弹性先锋".into()),
                anomaly_status: None,
                amount_billion_cny: 12.0,
            }],
        },
        ScorecardDaySummary {
            market_session_date: d_1,
            equal_weight_mean_ret: Some(0.005),
            has_minute_data: false,
            top10_board_codes: Vec::new(),
            mainline_top5: Vec::new(),
            evening_top5: Vec::new(),
            carriers: Vec::new(),
        },
    ];
    let mut bars: HashMap<String, HashMap<NaiveDate, ScorecardBar>> = HashMap::new();
    let mut m = HashMap::new();
    m.insert(
        d_t,
        ScorecardBar {
            open: 10.0,
            high: 10.0,
            close: 10.0,
            adj_factor: 1.0,
        },
    );
    // +10.0% on 2020-07-16 (before 2020-08-24 ChiNext 20% reform) MUST count as 10% limit-up
    // upgrade, and MUST NOT enter the 20cm carrier bucket.
    m.insert(
        d_1,
        ScorecardBar {
            open: 10.5,
            high: 11.0,
            close: 11.0,
            adj_factor: 1.0,
        },
    );
    bars.insert("300001.SZ".into(), m);

    let sc = compute_signal_scorecard_from_days(&days, &bars, 25);
    let early_b = sc
        .carrier_buckets
        .iter()
        .find(|b| b.key == "carrier_early_turnover")
        .unwrap();
    assert_eq!(early_b.sample_count, 1);
    assert_eq!(early_b.upgrade_or_retain_rate_1d, Some(1.0));
    let b20 = sc
        .carrier_buckets
        .iter()
        .find(|b| b.key == "carrier_20cm")
        .unwrap();
    assert_eq!(b20.sample_count, 0);
}

#[test]
fn style_guardian_evaluates_insufficient_retired_healthy_and_caps_incomplete_at_watch() {
    // 1. Small sample -> Insufficient
    let small = GuardianSliceStats {
        sample_count: 4,
        win_rate_1d: Some(0.20),
        close_ret_1d_median: Some(-0.04),
        big_drawdown_rate_1d: Some(0.50),
        sessions_in_slice: 40,
    };
    let base = GuardianSliceStats {
        sample_count: 50,
        win_rate_1d: Some(0.65),
        close_ret_1d_median: Some(0.03),
        big_drawdown_rate_1d: Some(0.15),
        sessions_in_slice: 200,
    };
    let g_insuff = evaluate_bucket_guardian(&small, &base, false);
    assert_eq!(g_insuff.verdict, GuardianVerdict::Insufficient);

    // 2. Severe degradation with complete data -> Retired
    let degraded = GuardianSliceStats {
        sample_count: 12,
        win_rate_1d: Some(0.30),
        close_ret_1d_median: Some(-0.025),
        big_drawdown_rate_1d: Some(0.50),
        sessions_in_slice: 40,
    };
    let g_retired = evaluate_bucket_guardian(&degraded, &base, false);
    assert_eq!(g_retired.verdict, GuardianVerdict::Retired);

    // 3. RFC-0012 §2.2 Incomplete-data ceiling invariant: NEVER Retired when incomplete_data=true!
    let g_capped = evaluate_bucket_guardian(&degraded, &base, true);
    assert_eq!(g_capped.verdict, GuardianVerdict::Watch);
    assert!(g_capped.incomplete_data);

    // 4. Healthy performance -> Healthy
    let healthy = GuardianSliceStats {
        sample_count: 14,
        win_rate_1d: Some(0.68),
        close_ret_1d_median: Some(0.032),
        big_drawdown_rate_1d: Some(0.12),
        sessions_in_slice: 40,
    };
    let g_ok = evaluate_bucket_guardian(&healthy, &base, false);
    assert_eq!(g_ok.verdict, GuardianVerdict::Healthy);
}

#[test]
fn regime_slicing_filters_scorecard_sessions_by_macro_tier() {
    let d1 = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let d2 = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
    let d3 = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
    let mk_day = |d: NaiveDate| ScorecardDaySummary {
        market_session_date: d,
        equal_weight_mean_ret: Some(0.01),
        has_minute_data: true,
        top10_board_codes: vec!["cls1".into()],
        mainline_top5: vec![ScorecardBoardRef {
            board_code: "cls1".into(),
            board_name: "算力".into(),
            rank: 1,
            board_amount_billion_cny: 200.0,
            trap_verdict: Some("clean".into()),
            trap_label: Some("稳健".into()),
            top_authority_tier: None,
            front_run_risk: false,
            members: vec![],
        }],
        evening_top5: vec![],
        carriers: vec![],
    };
    let days = vec![mk_day(d1), mk_day(d2), mk_day(d3)];
    let mut regimes = HashMap::new();
    regimes.insert(d1, "attack".into());
    regimes.insert(d2, "defense".into());

    let sc_all = compute_signal_scorecard_from_days_with_regime(
        &days,
        &HashMap::new(),
        25,
        ScorecardRegimeFilter::All,
        Some(&regimes),
    );
    assert_eq!(sc_all.evaluated_sessions, 2);

    let sc_attack = compute_signal_scorecard_from_days_with_regime(
        &days,
        &HashMap::new(),
        25,
        ScorecardRegimeFilter::Attack,
        Some(&regimes),
    );
    assert_eq!(sc_attack.evaluated_sessions, 1);
    assert_eq!(sc_attack.regime_filter, "attack");

    let sc_thermo = compute_signal_scorecard_from_days_with_regime(
        &days,
        &HashMap::new(),
        25,
        ScorecardRegimeFilter::Thermometer,
        Some(&regimes),
    );
    assert_eq!(sc_thermo.evaluated_sessions, 0);
}
