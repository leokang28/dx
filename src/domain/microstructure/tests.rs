use super::*;

#[test]
fn computes_early_iron_re_sealed_divergence_and_late_raid_accurately() {
    // Case 1: Early seal at 09:38, opens twice, re-seals at 13:42 -> re_sealed_divergence
    let bars = vec![
        MinuteBar {
            minute_of_day: 575, // 09:35
            open: 10.2,
            high: 10.6,
            low: 9.8,
            close: 10.5,
            amount: 1e8,
        },
        MinuteBar {
            minute_of_day: 578, // 09:38 sealed (+10%)
            open: 10.6,
            high: 11.0,
            low: 10.6,
            close: 11.0,
            amount: 2e8,
        },
        MinuteBar {
            minute_of_day: 585, // 09:45 opened #1
            open: 11.0,
            high: 11.0,
            low: 10.7,
            close: 10.8,
            amount: 1.5e8,
        },
        MinuteBar {
            minute_of_day: 590, // 09:50 re-sealed
            open: 10.8,
            high: 11.0,
            low: 10.8,
            close: 11.0,
            amount: 1e8,
        },
        MinuteBar {
            minute_of_day: 620, // 10:20 opened #2
            open: 10.9,
            high: 10.95,
            low: 10.6,
            close: 10.7,
            amount: 1.5e8,
        },
        MinuteBar {
            minute_of_day: 822, // 13:42 final seal
            open: 10.9,
            high: 11.0,
            low: 10.9,
            close: 11.0,
            amount: 1e8,
        },
        MinuteBar {
            minute_of_day: 870, // 14:30
            open: 11.0,
            high: 11.0,
            low: 11.0,
            close: 11.0,
            amount: 0.5e8,
        },
        MinuteBar {
            minute_of_day: 900, // 15:00
            open: 11.0,
            high: 11.0,
            low: 11.0,
            close: 11.0,
            amount: 0.5e8,
        },
    ];
    let ms = compute_stock_microstructure(&bars, 1.0, 10.0, 0.095, true, false).unwrap();
    assert_eq!(ms.first_seal_time.as_deref(), Some("09:38"));
    assert_eq!(ms.last_seal_time.as_deref(), Some("13:42"));
    assert_eq!(ms.open_board_count, 2);
    assert_eq!(ms.seal_quality.as_deref(), Some("re_sealed_divergence"));
    assert!((ms.intraday_rebound_amp.unwrap() - (11.0 / 9.8 - 1.0)).abs() < 1e-4);

    // Case 2: Late raid at 14:26 -> late_raid + high late_session_amt_ratio
    let raid = vec![
        MinuteBar {
            minute_of_day: 600,
            open: 10.0,
            high: 10.1,
            low: 9.9,
            close: 10.05,
            amount: 1e8,
        },
        MinuteBar {
            minute_of_day: 866, // 14:26
            open: 10.5,
            high: 11.0,
            low: 10.5,
            close: 11.0,
            amount: 1e8,
        },
        MinuteBar {
            minute_of_day: 875, // 14:35
            open: 11.0,
            high: 11.0,
            low: 11.0,
            close: 11.0,
            amount: 1.5e8,
        },
    ];
    let ms_raid = compute_stock_microstructure(&raid, 1.0, 10.0, 0.095, true, false).unwrap();
    assert_eq!(ms_raid.first_seal_time.as_deref(), Some("14:26"));
    assert_eq!(ms_raid.seal_quality.as_deref(), Some("late_raid"));
    assert!(ms_raid.late_session_amt_ratio.unwrap() > 0.40);
}

#[test]
fn classifies_turnover_health_and_hot_money_roles() {
    assert_eq!(
        classify_turnover_health(true, true, Some(2.9), Some(0.5)),
        Some("一字缩量")
    );
    assert_eq!(
        classify_turnover_health(false, true, Some(14.5), Some(1.6)),
        Some("健康换手")
    );
    assert_eq!(
        classify_turnover_health(false, false, Some(38.0), Some(2.1)),
        Some("高位强换手")
    );
    assert_eq!(
        classify_turnover_health(false, false, Some(22.0), Some(3.1)),
        Some("突发爆量")
    );
    assert_eq!(
        classify_stock_role(
            false,
            5,
            5,
            true,
            0.095,
            Some(0.10),
            Some(0.61),
            Some(46.8),
            1.4,
            Some("09:30")
        ),
        Some("空间龙")
    );
    assert_eq!(
        classify_stock_role(
            false,
            0,
            5,
            false,
            0.095,
            Some(0.05),
            Some(0.12),
            Some(280.0),
            31.9,
            None
        ),
        Some("容量中军")
    );
    assert_eq!(
        classify_stock_role(
            false,
            1,
            5,
            true,
            0.095,
            Some(0.10),
            Some(0.10),
            Some(19.2),
            3.5,
            Some("14:26")
        ),
        Some("尾盘偷袭")
    );
}

#[test]
fn early_seal_resealed_after_1415_is_late_raid_and_intramin_open_is_counted() {
    let bars = vec![
        MinuteBar {
            minute_of_day: 580, // 09:40 sealed
            open: 10.5,
            high: 11.0,
            low: 10.5,
            close: 11.0,
            amount: 2e8,
        },
        MinuteBar {
            minute_of_day: 585, // 09:45 intra-minute flash open & re-close at limit!
            open: 11.0,
            high: 11.0,
            low: 10.7,
            close: 11.0,
            amount: 1e8,
        },
        MinuteBar {
            minute_of_day: 600, // 10:00 opened across close
            open: 11.0,
            high: 11.0,
            low: 10.6,
            close: 10.8,
            amount: 1.5e8,
        },
        MinuteBar {
            minute_of_day: 890, // 14:50 final re-seal -> MUST be late_raid!
            open: 10.9,
            high: 11.0,
            low: 10.9,
            close: 11.0,
            amount: 1.5e8,
        },
    ];
    let ms = compute_stock_microstructure(&bars, 1.0, 10.0, 0.095, true, false).unwrap();
    assert_eq!(ms.first_seal_time.as_deref(), Some("09:40"));
    assert_eq!(ms.last_seal_time.as_deref(), Some("14:50"));
    assert_eq!(ms.open_board_count, 2);
    assert_eq!(ms.seal_quality.as_deref(), Some("late_raid"));
    assert!(ms.vwap_support_ratio.unwrap() >= 0.5);
    assert_eq!(ms.underwater_time_ratio, Some(0.0));
}
