use super::*;
use crate::domain::policy_config::CharterAuditPolicy;
use chrono::NaiveDate;
use std::collections::{HashMap, HashSet};

#[test]
fn ledger_audit_detects_violations_and_separates_compliant_trades() {
    // Broker export order: days ascending, intraday descending!
    let sample = "\
成交日期\t成交时间\t证券代码\t证券名称\t操作\t成交数量\t成交编号\t成交均价\t成交金额\t余额\t股票余额\t发生金额\t手续费\t印花税\t其他杂费\t资金余额\t合同编号\t市场名称
20261216\t09:33:02\t603728\t鸣志电器\t证券买入\t1000\t1\t60.000\t60000.000\t1000\t1000\t-60006.000\t6.000\t0.000\t0.000\t40000\tC1\t沪Ａ
20261217\t09:38:00\t000001\t急换亏损\t证券买入\t1000\t3\t20.000\t20000.000\t1000\t1000\t-20005.000\t5.000\t0.000\t0.000\t85000\tC3\t深Ａ
20261217\t09:36:00\t603728\t鸣志电器\t证券卖出\t1000\t2\t66.000\t66000.000\t0\t0\t65960.000\t7.000\t33.000\t0.000\t105000\tC2\t沪Ａ
20261218\t10:40:00\t000001\t急换亏损\t证券买入\t1000\t4\t18.000\t18000.000\t2000\t2000\t-18005.000\t5.000\t0.000\t0.000\t67000\tC4\t深Ａ
20261221\t10:15:00\t000001\t急换亏损\t证券卖出\t2000\t5\t17.000\t34000.000\t0\t0\t33978.000\t5.000\t17.000\t0.000\t101000\tC5\t深Ａ
";

    let mut market = LedgerMarketContext {
        open_days: vec![
            NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 16).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 17).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 21).unwrap(),
        ],
        bars_by_code: HashMap::new(),
        brief_by_buy_date: HashMap::new(),
    };
    let mut m_bars = HashMap::new();
    m_bars.insert(
        NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
        LedgerMarketBar {
            open: 54.0,
            high: 55.0,
            low: 53.5,
            close: 54.55,
            adj_factor: 1.0,
        },
    );
    m_bars.insert(
        NaiveDate::from_ymd_opt(2026, 12, 16).unwrap(),
        LedgerMarketBar {
            open: 55.0,
            high: 60.0,
            low: 54.5,
            close: 60.0,
            adj_factor: 1.0,
        },
    );
    m_bars.insert(
        NaiveDate::from_ymd_opt(2026, 12, 17).unwrap(),
        LedgerMarketBar {
            open: 62.0,
            high: 66.0,
            low: 61.5,
            close: 65.5,
            adj_factor: 1.0,
        },
    );
    market.bars_by_code.insert("603728.SH".into(), m_bars);

    let report = audit_broker_ledger(
        sample,
        &LedgerAuditOptions {
            since: None,
            until: None,
            stage: Some(1),
            capital: Some(200_000.0),
        },
        Some(&market),
    )
    .unwrap();

    assert_eq!(report.closed_trade_count, 2);
    assert_eq!(report.severe_violation_trades, 1);
    assert!(report.compliant_net_pnl > 5900.0);
    assert!(report.violated_net_pnl < -4000.0);
    assert!(!report.all_gates_passed);
    assert_eq!(report.equity_curve.len(), 2);

    let mz = report.trades.iter().find(|t| t.code == "603728").unwrap();
    assert!(mz.compliant);
    assert_eq!(mz.entry_style, "打板确认");
    assert_eq!(mz.trading_days_held, Some(1));

    let bad = report.trades.iter().find(|t| t.code == "000001").unwrap();
    assert!(!bad.compliant);
    assert!(bad.severe_flags.iter().any(|f| f.contains("下跌补仓")));
    assert!(
        bad.severe_flags
            .iter()
            .any(|f| f.contains("卖后5分钟内急换"))
    );
    assert!(bad.severe_flags.iter().any(|f| f.contains("击穿-10%熔断")));
}

#[test]
fn ledger_audit_handles_bonus_shares_quoted_csv_charter_rules_and_brief_crosscheck() {
    let csv_sample = "\
成交日期,成交时间,证券代码,证券名称,操作,成交数量,成交编号,成交均价,成交金额,股票余额,发生金额,手续费,印花税,其他杂费,合同编号
2026/12/16,09:35:00,600500,\"中化,国际\",证券买入,1000,1,10.00,10000.00,1000,-10005.00,5.00,0.00,0.00,C1
2026/12/17,09:00:00,600500,\"中化,国际\",红股入账,500,2,0.00,0.00,1500,0.00,0.00,0.00,0.00,C2
2026/12/18,09:35:00,600500,\"中化,国际\",证券卖出,1500,3,8.00,12000.00,0,11989.00,5.00,6.00,0.00,C3
2026/12/18,10:12:00,600500,\"中化,国际\",证券买入,400,4,10.00,4000.00,400,-4005.00,5.00,0.00,0.00,C4
2026/12/19,09:40:00,600500,\"中化,国际\",证券卖出,400,5,9.15,3660.00,0,3653.00,5.00,2.00,0.00,C5
";
    let mut brief_ctx = HashMap::new();
    brief_ctx.insert(
        NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
        BriefDayContext {
            charter_tier_code: "defense".into(),
            charter_label: "0成空仓".into(),
            mainline_codes: HashSet::new(),
            watchlist_codes: HashSet::new(),
        },
    );
    let market = LedgerMarketContext {
        open_days: vec![
            NaiveDate::from_ymd_opt(2026, 12, 16).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 17).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 19).unwrap(),
        ],
        bars_by_code: HashMap::new(),
        brief_by_buy_date: brief_ctx,
    };
    let report = audit_broker_ledger(
        csv_sample,
        &LedgerAuditOptions {
            since: None,
            until: None,
            stage: Some(1),
            capital: Some(100_000.0),
        },
        Some(&market),
    )
    .unwrap();
    // Both closed cycles survive despite bonus share issuance (`红股入账`).
    assert_eq!(report.closed_trade_count, 2);
    assert_eq!(report.carried_in_count, 0);
    let t2 = report
        .trades
        .iter()
        .find(|t| t.buy_date == NaiveDate::from_ymd_opt(2026, 12, 18).unwrap())
        .unwrap();
    assert_eq!(t2.security_name, "中化,国际");
    assert!(t2.severe_flags.iter().any(|f| f.contains("60分冷静期")));
    assert!(t2.severe_flags.iter().any(|f| f.contains("<5千碎单")));
    assert!(t2.severe_flags.iter().any(|f| f.contains("0成防守日")));
    assert!(t2.moderate_flags.iter().any(|f| f.contains("主买窗口外")));
    assert!(t2.moderate_flags.iter().any(|f| f.contains("-8%止损")));
    assert!(
        report
            .by_focus_pool
            .iter()
            .any(|g| g.key == "defense_day" && g.count == 1)
    );
}

#[test]
fn custom_policy_overrides_charter_audit_thresholds_end_to_end() {
    let sample = "成交日期\t成交时间\t证券代码\t证券名称\t操作\t成交数量\t成交编号\t成交均价\t成交金额\t余额\t股票余额\t发生金额\t手续费\t印花税\t其他杂费\t资金余额\t合同编号\t市场名称\n\
20261216\t09:38:00\t603728\t鸣志电器\t证券买入\t1000\t1\t60.000\t60000.000\t1000\t1000\t-60006.000\t6.000\t0.000\t0.000\t40000\tC1\t沪Ａ\n\
20261217\t09:40:00\t603728\t鸣志电器\t证券卖出\t1000\t2\t56.000\t56000.000\t0\t0\t55960.000\t6.000\t28.000\t0.000\t95960\tC2\t沪Ａ\n";
    let opts = LedgerAuditOptions {
        since: None,
        until: None,
        stage: Some(1),
        capital: Some(200_000.0),
    };
    // Under default policy: 09:38 is inside 09:30-10:00, 60k >= 5k, -6.7% loss > -8% -> compliant!
    let default_rep = audit_broker_ledger(sample, &opts, None).unwrap();
    assert_eq!(default_rep.closed_trade_count, 1);
    assert!(default_rep.trades[0].compliant);

    // Under stricter custom policy: buy_window_end=09:35, min_order=80000, hard_stop=0.05 -> violated!
    let custom = CharterAuditPolicy {
        buy_window_end: "09:35".into(),
        min_order_amount_cny: 80_000.0,
        hard_stop_loss_pct: 0.05,
        ..CharterAuditPolicy::default()
    };
    let strict_rep = audit_broker_ledger_with_policy(sample, &opts, None, &custom).unwrap();
    let tr = &strict_rep.trades[0];
    assert!(!tr.compliant);
    assert!(tr.severe_flags.iter().any(|f| f.contains("<80000元碎单")));
    assert!(tr.severe_flags.iter().any(|f| f.contains("击穿-5%熔断")));
    assert!(tr.moderate_flags.iter().any(|f| f.contains("主买窗口外")));
}
