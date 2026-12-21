use super::queries::compute_rotation_churn_metrics;
use super::*;

fn mk_cell(rank: usize) -> Option<RotationDayCell> {
    Some(RotationDayCell {
        rank,
        heat_score: 80.0,
        weighted_excess_ret: Some(0.02),
        board_ret: Some(0.02),
        amount_billion_cny: 400.0,
        amount_ratio_20d: Some(1.3),
        limit_up_count: 4,
        broken_limit_up_count: Some(1),
        broken_board_rate: Some(0.2),
        max_streak: Some(2),
        up_count: Some(60),
        traded_members: Some(100),
        news_count: 3,
        top3_ret_5d: Some(0.15),
        trap_verdict: Some("clean".into()),
        trap_label: Some("承接稳健".into()),
        leaders: vec![],
    })
}

#[test]
fn fan_churn_classification_does_not_mislabel_multi_day_mainlines() {
    // Real 2026-12 pattern: 网络安全 had 3 fringe 1-day blips + an 8-day mainline streak.
    let mut cyber = vec![None; 25];
    for i in [2, 5, 8] {
        cyber[i] = mk_cell(20);
    }
    for slot in &mut cyber[14..22] {
        *slot = mk_cell(2);
    }
    let (cnt, rate, max_c, cur_s, is_fan) = compute_rotation_churn_metrics(&cyber);
    assert_eq!(cnt, 3);
    assert_eq!(max_c, 8);
    assert_eq!(cur_s, 0);
    assert!((rate.unwrap() - 0.273).abs() < 0.01);
    assert!(!is_fan);

    // Real 2026-12 pattern: 汽车 had 3 prior 1-day blips + current 3-day streak (#3->#2->#1).
    let mut auto = vec![None; 25];
    for i in [0, 2, 20] {
        auto[i] = mk_cell(12);
    }
    for slot in &mut auto[22..25] {
        *slot = mk_cell(2);
    }
    let (cnt_a, rate_a, max_a, cur_a, is_fan_a) = compute_rotation_churn_metrics(&auto);
    assert_eq!(cnt_a, 3);
    assert_eq!(max_a, 3);
    assert_eq!(cur_a, 3);
    assert!((rate_a.unwrap() - 0.50).abs() < 0.01);
    assert!(!is_fan_a);

    // Genuine fan-churn board: 4 isolated 1-day blips across 25 days, never consecutive.
    let mut fan = vec![None; 25];
    for i in [1, 7, 13, 19] {
        fan[i] = mk_cell(9);
    }
    let (cnt_f, rate_f, max_f, cur_f, is_fan_f) = compute_rotation_churn_metrics(&fan);
    assert_eq!(cnt_f, 4);
    assert_eq!(max_f, 1);
    assert_eq!(cur_f, 0);
    assert_eq!(rate_f, Some(1.0));
    assert!(is_fan_f);
}

#[test]
fn trading_session_gate_rejects_weekends_holidays_and_unlanded_bars() {
    let fri = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
    let sat = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
    let mon = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
    let oct1_holiday = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap();
    let sep30 = NaiveDate::from_ymd_opt(2026, 9, 30).unwrap();

    // Weekend Saturday: always skipped even if calendar mistakenly included it.
    assert_eq!(
        evaluate_trading_session_gate(sat, &[fri], fri),
        TradingSessionGate::SkippedNonTradingDay
    );
    // Weekday statutory holiday: not in `open_days_up_to_report`.
    assert_eq!(
        evaluate_trading_session_gate(oct1_holiday, &[sep30], sep30),
        TradingSessionGate::SkippedNonTradingDay
    );
    // Trading Monday intraday before close: in `open_days`, but `latest_bar_day == fri < mon`.
    assert_eq!(
        evaluate_trading_session_gate(mon, &[fri, mon], fri),
        TradingSessionGate::AwaitingMarketBars {
            latest_bar_day: fri
        }
    );
    // Trading Monday post-close with landed bars: ready!
    assert_eq!(
        evaluate_trading_session_gate(mon, &[fri, mon], mon),
        TradingSessionGate::Ready
    );
}
