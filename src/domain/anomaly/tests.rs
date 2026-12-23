use super::*;

#[test]
fn anomaly_monitor_computes_exact_10d_30d_deviation_and_rolling_headroom() {
    // Suppose P_{t-10} = 10.0, P_{t-9} = 11.0 (jumped +10% 10 days ago!), P_t = 19.5.
    // Bench flat (100 -> 100).
    // Today's 10d dev = (19.5/10.0 - 1) - 0 = +95% (< 100%, not triggered).
    // Tomorrow's window drops P_{t-10}=10.0 and anchors on P_{t-9}=11.0:
    // Target close for +100% is 11.0 * 2.0 = 22.0 -> headroom = 22.0/19.5 - 1 = +12.82%!
    // On a 10% main board stock (lim_th=0.095), tomorrow's +10% limit up stays SAFE (watch, not imminent)!
    let m1 = compute_stock_anomaly(
        "600410.SH",
        "华胜天成",
        19.5,
        Some(11.0),
        Some(10.0),
        Some(9.0),
        Some(9.0),
        Some(3400.0),
        Some(3400.0),
        Some(3400.0),
        Some(3400.0),
        Some(3400.0),
    );
    assert_eq!(m1.status, "watch");
    assert!((m1.dev_10d.unwrap() - 0.95).abs() < 1e-4);
    assert!((m1.next_day_headroom_10d.unwrap() - (22.0 / 19.5 - 1.0)).abs() < 1e-4);

    // Now suppose P_{t-9} = 10.0 (flat!), P_t = 19.0 -> today dev_10d = +90%,
    // tomorrow target = 20.0 -> headroom = 20.0/19.0 - 1 = +5.26% <= 10.3% => IMMINENT!
    let m2 = compute_stock_anomaly(
        "600410.SH",
        "华胜天成",
        19.0,
        Some(10.0),
        Some(10.0),
        Some(10.0),
        Some(10.0),
        Some(3400.0),
        Some(3400.0),
        Some(3400.0),
        Some(3400.0),
        Some(3400.0),
    );
    assert_eq!(m2.status, "imminent");
    assert!((m2.next_day_headroom_10d.unwrap() - (20.0 / 19.0 - 1.0)).abs() < 1e-4);

    // STAR stock uses exact official 000680.SH benchmark (benchmark_approx = false)
    let m3 = compute_stock_anomaly(
        "688111.SH",
        "金山办公",
        220.0,
        Some(105.0),
        Some(100.0),
        Some(80.0),
        Some(70.0),
        Some(1050.0),
        Some(1020.0),
        Some(1000.0),
        Some(1000.0),
        Some(1000.0),
    );
    assert_eq!(m3.benchmark_code, "000680.SH");
    assert!(!m3.benchmark_approx);
    // dev_10d = 120% - 5% = 115% >= 100% => triggered!
    assert_eq!(m3.status, "triggered");
}

#[test]
fn catalyst_quality_distinguishes_hard_soft_and_risk() {
    assert_eq!(
        classify_news_catalyst_quality("某公司：控股股东拟减持不超过3%股份", "", "B"),
        "risk"
    );
    assert_eq!(
        classify_news_catalyst_quality(
            "【风口研报·洞察】政治局会议定调努力稳住房地产市场",
            "",
            "C"
        ),
        "soft"
    );
    assert_eq!(
        classify_news_catalyst_quality("房地产板块异动拉升 我爱我家、华发股份双双涨停", "", "C"),
        "soft"
    );
    assert_eq!(
        classify_news_catalyst_quality("中共中央政治局：完善资本市场稳市机制", "", "B"),
        "hard"
    );
}

#[test]
fn limit_thresholds_cover_302_689_st_20cm_30cm_and_ipo_exemption() {
    assert_eq!(approx_limit_threshold("302001.SZ", "创业板新股"), 0.195);
    assert_eq!(approx_limit_threshold("689009.SH", "九号公司-WD"), 0.195);
    assert_eq!(benchmark_for_stock("689009.SH"), ("000680.SH", false));
    assert_eq!(benchmark_for_stock("302001.SZ"), ("399006.SZ", true));
    // Registration-reform ST on ChiNext / STAR / BSE retain 20% / 30% limits!
    assert_eq!(approx_limit_threshold("300001.SZ", "ST特锐德"), 0.195);
    assert_eq!(approx_limit_threshold("688001.SH", "*ST华兴"), 0.195);
    assert_eq!(approx_limit_threshold("920001.BJ", "ST北交"), 0.295);
    // Main board ST remains 5%
    assert_eq!(approx_limit_threshold("600001.SH", "*ST样例"), 0.047);
    assert_eq!(
        limit_price_band(10.0, "600001.SH", "华胜"),
        Some((11.0, 9.0))
    );
    assert_eq!(
        limit_price_band(10.0, "300001.SZ", "创例"),
        Some((12.0, 8.0))
    );
    // First 5 trading days of registration IPO are exempt; day 6 is not.
    let ld = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let d1 = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    let d6 = chrono::NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
    assert!(is_registration_ipo_no_limit(
        "603999.SH",
        Some(ld),
        d1,
        Some(5)
    ));
    assert!(!is_registration_ipo_no_limit(
        "603999.SH",
        Some(ld),
        d6,
        Some(6)
    ));
}

#[test]
fn historical_chinext_reform_date_and_unopened_approval_ipo_rules() {
    use crate::domain::market_catalog::CompactDailyBar;
    use chrono::NaiveDate;
    use std::collections::HashMap;

    let pre_reform = NaiveDate::from_ymd_opt(2020, 8, 21).unwrap();
    let on_reform = NaiveDate::from_ymd_opt(2020, 8, 24).unwrap();
    assert_eq!(
        approx_limit_threshold_on("300001.SZ", "特锐德", pre_reform),
        0.095
    );
    assert_eq!(
        approx_limit_threshold_on("300001.SZ", "*ST特锐", pre_reform),
        0.047
    );
    assert_eq!(
        approx_limit_threshold_on("300001.SZ", "特锐德", on_reform),
        0.195
    );
    assert_eq!(
        approx_limit_threshold_on("300001.SZ", "*ST特锐", on_reform),
        0.195
    );
    // STAR was 20% even before ChiNext reform.
    assert_eq!(
        approx_limit_threshold_on("688001.SH", "华兴源创", pre_reform),
        0.195
    );
    // Pre-reform ChiNext IPO is NOT a 5-day no-limit registration IPO.
    assert!(!is_registration_ipo_no_limit(
        "300860.SZ",
        Some(pre_reform),
        pre_reform,
        Some(1)
    ));
    assert!(is_registration_ipo_no_limit(
        "300861.SZ",
        Some(on_reform),
        on_reform,
        Some(1)
    ));

    // Approval-system Main Board IPO: day 1 (+44%), days 2-3 unopened one-word 10%,
    // day 4 opens board (low < high) and re-seals -> secondary-market tradable from day 4!
    let days = vec![
        NaiveDate::from_ymd_opt(2023, 3, 2).unwrap(),
        NaiveDate::from_ymd_opt(2023, 3, 3).unwrap(), // list_date
        NaiveDate::from_ymd_opt(2023, 3, 6).unwrap(), // day 2 one-word
        NaiveDate::from_ymd_opt(2023, 3, 7).unwrap(), // day 3 one-word
        NaiveDate::from_ymd_opt(2023, 3, 8).unwrap(), // day 4 opens & re-seals
        NaiveDate::from_ymd_opt(2023, 3, 9).unwrap(), // day 5 re-seals one-word
    ];
    let mk = |o: f64, h: f64, l: f64, c: f64| CompactDailyBar {
        open: o,
        high: h,
        low: l,
        close: c,
        adj_factor: 1.0,
        volume: 100_000,
        amount: 10_000_000.0,
        turnover: Some(1.0),
        float_cap_cny: Some(1e9),
    };
    let mut bars = HashMap::new();
    bars.insert(days[1], mk(12.0, 14.4, 12.0, 14.4));
    bars.insert(days[2], mk(15.84, 15.84, 15.84, 15.84));
    bars.insert(days[3], mk(17.42, 17.42, 17.42, 17.42));
    bars.insert(days[4], mk(18.50, 19.16, 18.10, 19.16));
    bars.insert(days[5], mk(21.08, 21.08, 21.08, 21.08));

    let ld = Some(days[1]);
    assert!(is_unopened_approval_ipo(
        "001337.SZ",
        "四川黄金",
        ld,
        &days,
        1,
        &bars
    ));
    assert!(is_unopened_approval_ipo(
        "001337.SZ",
        "四川黄金",
        ld,
        &days,
        2,
        &bars
    ));
    assert!(is_unopened_approval_ipo(
        "001337.SZ",
        "四川黄金",
        ld,
        &days,
        3,
        &bars
    ));
    assert!(!is_unopened_approval_ipo(
        "001337.SZ",
        "四川黄金",
        ld,
        &days,
        4,
        &bars
    ));
    assert!(!is_unopened_approval_ipo(
        "001337.SZ",
        "四川黄金",
        ld,
        &days,
        5,
        &bars
    ));
}
