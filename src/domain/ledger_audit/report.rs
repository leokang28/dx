//! Equity curve, drawdown, stage gate evaluation, breakdown groups, and final report assembly.
use super::{
    cycles::build_group_metrics,
    types::{
        AuditedTradeItem, CharterGateCheck, EquityCurvePoint, FrictionSummary, LedgerAuditOptions,
        LedgerAuditReport, LedgerMarketContext, OpenPositionReminder, StageSpec,
        ViolationCountItem, dec_f64, round2, round4,
    },
};
use rust_decimal::Decimal;
use std::collections::BTreeMap;

pub(super) struct LedgerReportBuildInput<'a> {
    pub opts: &'a LedgerAuditOptions,
    pub market: Option<&'a LedgerMarketContext>,
    pub stage: u8,
    pub spec: StageSpec,
    pub stage_name_display: String,
    pub total_rows_parsed: usize,
    pub carried_closed_len: usize,
    pub open_positions: Vec<OpenPositionReminder>,
    pub total_orders: usize,
    pub min5_orders: usize,
    pub small_5k_orders: usize,
    pub total_fees_dec: Decimal,
    pub total_comm_dec: Decimal,
    pub total_stamp_dec: Decimal,
    pub audited: Vec<AuditedTradeItem>,
}

pub(super) fn assemble_ledger_report(input: LedgerReportBuildInput<'_>) -> LedgerAuditReport {
    let LedgerReportBuildInput {
        opts,
        market,
        stage,
        spec,
        stage_name_display,
        total_rows_parsed,
        carried_closed_len,
        open_positions,
        total_orders,
        min5_orders,
        small_5k_orders,
        total_fees_dec,
        total_comm_dec,
        total_stamp_dec,
        mut audited,
    } = input;

    // Sort chronologically by close date for equity curve & drawdown calculation
    audited.sort_by(|a, b| {
        a.sell_date
            .cmp(&b.sell_date)
            .then_with(|| a.buy_date.cmp(&b.buy_date))
            .then_with(|| a.buy_time.cmp(&b.buy_time))
    });

    let max_single = audited.iter().map(|x| x.peak_cost).fold(0.0_f64, f64::max);
    let (reference_capital, capital_is_inferred) = match opts.capital {
        Some(c) => (round2(c), false),
        None => (round2((max_single / 0.30).max(1.0)), true),
    };

    let mut cum_actual = 0.0;
    let mut cum_compliant = 0.0;
    let mut peak_equity = reference_capital;
    let mut max_abs_dd = 0.0_f64;
    let mut max_dd_pct_peak = 0.0_f64;
    let mut cur_loss_streak = 0usize;
    let mut max_loss_streak = 0usize;
    let mut violated_in_loss_streak = false;
    let mut equity_curve = Vec::with_capacity(audited.len());
    for (idx, x) in audited.iter().enumerate() {
        cum_actual += x.net_pnl;
        if x.compliant {
            cum_compliant += x.net_pnl;
        }
        let equity = reference_capital + cum_actual;
        peak_equity = peak_equity.max(equity);
        let abs_dd = equity - peak_equity;
        max_abs_dd = max_abs_dd.min(abs_dd);
        if peak_equity > 0.0 {
            let dd_p = (peak_equity - equity) / peak_equity * 100.0;
            max_dd_pct_peak = max_dd_pct_peak.max(dd_p);
        }
        if x.net_pnl <= 0.0 {
            cur_loss_streak += 1;
            max_loss_streak = max_loss_streak.max(cur_loss_streak);
            if cur_loss_streak >= 3 && !x.severe_flags.is_empty() {
                violated_in_loss_streak = true;
            }
        } else {
            cur_loss_streak = 0;
        }
        equity_curve.push(EquityCurvePoint {
            seq: idx + 1,
            sell_date: x.sell_date,
            security_id: x.security_id.clone(),
            security_name: x.security_name.clone(),
            trade_net_pnl: x.net_pnl,
            compliant: x.compliant,
            cum_actual_pnl: round2(cum_actual),
            cum_compliant_pnl: round2(cum_compliant),
        });
    }

    let total_net_pnl = round2(audited.iter().map(|x| x.net_pnl).sum());
    let total_gross_pnl = round2(audited.iter().map(|x| x.gross_pnl).sum());
    let max_drawdown_pct = round2(max_dd_pct_peak);
    let profit_cushion_pct = round2(total_net_pnl / reference_capital * 100.0);
    let stage3_add_down_violation = stage == 3
        && audited
            .iter()
            .any(|x| matches!(x.scale_type.as_str(), "下跌补仓" | "多日混合加仓"));
    let auto_demote_triggered = max_drawdown_pct >= spec.max_dd_pct || stage3_add_down_violation;

    let all_refs: Vec<&AuditedTradeItem> = audited.iter().collect();
    let comp_refs: Vec<&AuditedTradeItem> = audited.iter().filter(|x| x.compliant).collect();
    let no_sev_refs: Vec<&AuditedTradeItem> = audited
        .iter()
        .filter(|x| x.severe_flags.is_empty())
        .collect();
    let sev_refs: Vec<&AuditedTradeItem> = audited
        .iter()
        .filter(|x| !x.severe_flags.is_empty())
        .collect();
    let any_vio_refs: Vec<&AuditedTradeItem> = audited.iter().filter(|x| !x.compliant).collect();

    let compliant_net_pnl = round2(comp_refs.iter().map(|x| x.net_pnl).sum());
    let violated_net_pnl = round2(any_vio_refs.iter().map(|x| x.net_pnl).sum());
    let severe_violation_trades = sev_refs.len();
    let severe_violation_rate = round4(severe_violation_trades as f64 / audited.len() as f64);

    let comp_metrics = build_group_metrics("compliant", "完全合规单(零严重+零中度)", &comp_refs);
    let comp_pf_pass = !comp_refs.is_empty()
        && compliant_net_pnl > 0.0
        && comp_metrics
            .profit_factor
            .is_none_or(|pf| pf >= spec.min_pf);
    let comp_pf_txt = match comp_metrics.profit_factor {
        Some(pf) => format!("PF {pf:.2} · 净利 {compliant_net_pnl:+.0}元"),
        None if compliant_net_pnl > 0.0 => format!("全胜(无亏) · 净利 {compliant_net_pnl:+.0}元"),
        None => format!("样本不足 · 净利 {compliant_net_pnl:+.0}元"),
    };

    let mut gate_checks = vec![
        CharterGateCheck {
            code: "sample_count".into(),
            label: "闭环样本量".into(),
            passed: audited.len() >= spec.min_trades,
            value_text: format!("{} / {} 笔", audited.len(), spec.min_trades),
            threshold_text: format!("≥ {} 笔完整闭环", spec.min_trades),
        },
        CharterGateCheck {
            code: "severe_rate".into(),
            label: "严重破戒率".into(),
            passed: severe_violation_rate < spec.max_severe_rate,
            value_text: format!(
                "{}/{} ({:.1}%)",
                severe_violation_trades,
                audited.len(),
                severe_violation_rate * 100.0
            ),
            threshold_text: format!("< {:.0}%（目标 0 破戒）", spec.max_severe_rate * 100.0),
        },
        CharterGateCheck {
            code: "compliant_pf".into(),
            label: "合规单盈亏因子".into(),
            passed: comp_pf_pass,
            value_text: comp_pf_txt,
            threshold_text: format!("PF ≥ {:.2} 且净利为正", spec.min_pf),
        },
        CharterGateCheck {
            code: "max_drawdown".into(),
            label: "阶段最大回撤".into(),
            passed: max_drawdown_pct < spec.max_dd_pct,
            value_text: format!("-{max_drawdown_pct:.1}% ({max_abs_dd:+.0}元)"),
            threshold_text: format!(
                "< {:.0}%（参考本金 {:.1}万{}）",
                spec.max_dd_pct,
                reference_capital / 10_000.0,
                if capital_is_inferred { "·估算" } else { "" }
            ),
        },
    ];
    if spec.min_cushion_pct > 0.0 {
        gate_checks.push(CharterGateCheck {
            code: "profit_cushion".into(),
            label: "安全利润垫".into(),
            passed: profit_cushion_pct >= spec.min_cushion_pct,
            value_text: format!("{profit_cushion_pct:+.1}% ({total_net_pnl:+.0}元)"),
            threshold_text: format!("≥ +{:.0}% 账户利润垫", spec.min_cushion_pct),
        });
    }

    if stage >= 2 {
        gate_checks.push(CharterGateCheck {
            code: "loss_streak_discipline".into(),
            label: "连亏压力纪律".into(),
            passed: max_loss_streak >= 3 && !violated_in_loss_streak,
            value_text: format!(
                "最大连亏 {max_loss_streak} 笔{}",
                if violated_in_loss_streak {
                    "（含破戒）"
                } else {
                    "（零严重破戒）"
                }
            ),
            threshold_text: "经历 ≥3 连亏且零严重破戒".into(),
        });
    }

    let all_gates_passed = !auto_demote_triggered && gate_checks.iter().all(|g| g.passed);
    let verdict = if auto_demote_triggered {
        if stage3_add_down_violation {
            "触发自动降档熔断（Stage 3 出现破戒补仓）→ 立刻砍回 30% 仓位并复盘漏洞".to_string()
        } else {
            format!(
                "触发自动降档熔断（峰值回撤 -{max_drawdown_pct:.1}% ≥ {:.0}%）→ 降档停下来复盘漏洞",
                spec.max_dd_pct
            )
        }
    } else if all_gates_passed {
        format!(
            "已满足当前单文件晋级条件 → 可台阶式升级至 {}",
            spec.next_stage
        )
    } else {
        "暂未满足晋级门槛 → 继续留在当前仓位档位打磨纪律".to_string()
    };

    let compliance_groups = vec![
        build_group_metrics("all", "全部闭环交易", &all_refs),
        comp_metrics,
        build_group_metrics("no_severe", "无严重破戒单", &no_sev_refs),
        build_group_metrics("violated_severe", "触发严重破戒单", &sev_refs),
        build_group_metrics("violated_any", "触发任意破戒(严重/中度)", &any_vio_refs),
    ];

    let by_board = vec![
        build_group_metrics(
            "10cm",
            "10cm 主板 (00/60)",
            &all_refs
                .iter()
                .copied()
                .filter(|x| x.board_label.contains("10cm"))
                .collect::<Vec<_>>(),
        ),
        build_group_metrics(
            "20cm",
            "20cm 创业/科创 (30/68)",
            &all_refs
                .iter()
                .copied()
                .filter(|x| x.board_label.contains("20cm"))
                .collect::<Vec<_>>(),
        ),
    ];

    let by_time_window = vec![
        build_group_metrics(
            "early_10m",
            "09:30-09:40 开盘黄金10分",
            &all_refs
                .iter()
                .copied()
                .filter(|x| x.buy_time.as_str() >= "09:30:00" && x.buy_time.as_str() < "09:40:00")
                .collect::<Vec<_>>(),
        ),
        build_group_metrics(
            "early_30m",
            "09:40-10:00 早盘确认窗",
            &all_refs
                .iter()
                .copied()
                .filter(|x| x.buy_time.as_str() >= "09:40:00" && x.buy_time.as_str() < "10:00:00")
                .collect::<Vec<_>>(),
        ),
        build_group_metrics(
            "morning_ext",
            "10:00-10:30 早盘延展",
            &all_refs
                .iter()
                .copied()
                .filter(|x| x.buy_time.as_str() >= "10:00:00" && x.buy_time.as_str() < "10:30:00")
                .collect::<Vec<_>>(),
        ),
        build_group_metrics(
            "midday_ban",
            "10:30-14:30 盘中禁区",
            &all_refs
                .iter()
                .copied()
                .filter(|x| x.buy_time.as_str() >= "10:30:00" && x.buy_time.as_str() < "14:30:00")
                .collect::<Vec<_>>(),
        ),
        build_group_metrics(
            "tail_30m",
            "14:30-15:00 尾盘半小时",
            &all_refs
                .iter()
                .copied()
                .filter(|x| x.buy_time.as_str() >= "14:30:00")
                .collect::<Vec<_>>(),
        ),
    ];

    let by_entry_style = if market.is_some() {
        vec!["打板确认", "平盘/低位起势", "半路追高未封板", "水下抄底"]
            .into_iter()
            .map(|st| {
                let sub: Vec<&AuditedTradeItem> = all_refs
                    .iter()
                    .copied()
                    .filter(|x| x.entry_style == st)
                    .collect();
                build_group_metrics(st, st, &sub)
            })
            .filter(|g| g.count > 0)
            .collect()
    } else {
        Vec::new()
    };

    let by_scale_type = vec![
        "单笔一次建仓",
        "同日分批建仓",
        "顺势加仓",
        "下跌补仓",
        "多日混合加仓",
        "持仓做T",
    ]
    .into_iter()
    .map(|st| {
        let sub: Vec<&AuditedTradeItem> = all_refs
            .iter()
            .copied()
            .filter(|x| x.scale_type == st)
            .collect();
        build_group_metrics(st, st, &sub)
    })
    .filter(|g| g.count > 0)
    .collect();

    let has_brief_coverage = all_refs
        .iter()
        .any(|x| x.prev_day_charter_tier.is_some() || x.in_dx_mainline.is_some());
    let by_focus_pool = if has_brief_coverage {
        let wl_refs: Vec<&AuditedTradeItem> = all_refs
            .iter()
            .copied()
            .filter(|x| x.in_dx_watchlist == Some(true))
            .collect();
        let ml_refs: Vec<&AuditedTradeItem> = all_refs
            .iter()
            .copied()
            .filter(|x| x.in_dx_watchlist == Some(false) && x.in_dx_mainline == Some(true))
            .collect();
        let out_refs: Vec<&AuditedTradeItem> = all_refs
            .iter()
            .copied()
            .filter(|x| {
                x.in_dx_mainline == Some(false)
                    && x.prev_day_charter_tier.as_deref() != Some("0成空仓")
            })
            .collect();
        let def_refs: Vec<&AuditedTradeItem> = all_refs
            .iter()
            .copied()
            .filter(|x| x.prev_day_charter_tier.as_deref() == Some("0成空仓"))
            .collect();
        vec![
            build_group_metrics("watchlist_core", "昨日DX盯盘池核心", &wl_refs),
            build_group_metrics("mainline_pool", "昨日DX前5主线(非精选)", &ml_refs),
            build_group_metrics("outside_pool", "池外临时杂毛", &out_refs),
            build_group_metrics("defense_day", "0成防守日破戒开仓", &def_refs),
        ]
        .into_iter()
        .filter(|g| g.count > 0)
        .collect()
    } else {
        Vec::new()
    };

    // Aggregate violation counts by normalized category
    let mut vio_agg: BTreeMap<(String, String), (usize, f64)> = BTreeMap::new();
    for x in &audited {
        for f in &x.severe_flags {
            let cat = f.split('(').next().unwrap_or(f).to_string();
            let entry = vio_agg
                .entry(("severe".to_string(), cat))
                .or_insert((0, 0.0));
            entry.0 += 1;
            entry.1 += x.net_pnl;
        }
        for f in &x.moderate_flags {
            let cat = f.split('(').next().unwrap_or(f).to_string();
            let entry = vio_agg
                .entry(("moderate".to_string(), cat))
                .or_insert((0, 0.0));
            entry.0 += 1;
            entry.1 += x.net_pnl;
        }
    }
    let mut violation_counts: Vec<ViolationCountItem> = vio_agg
        .into_iter()
        .map(|((severity, category), (count, pnl))| ViolationCountItem {
            severity,
            category,
            count,
            total_net_pnl: round2(pnl),
        })
        .collect();
    violation_counts.sort_by(|a, b| {
        let sa = if a.severity == "severe" { 0 } else { 1 };
        let sb = if b.severity == "severe" { 0 } else { 1 };
        sa.cmp(&sb)
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.total_net_pnl.total_cmp(&b.total_net_pnl))
    });

    let range_start = audited.iter().map(|x| x.buy_date).min();
    let range_end = audited.iter().map(|x| x.sell_date).max();

    let mut disclosures = vec![
        "纯内存实时评测：交割单流水不会被写入数据库或服务器本地磁盘。".to_string(),
        "仅统计区间内从 0 开仓至 0 清仓的完整闭环交易，期初带入底仓与期末未平仓位单独隔离。"
            .to_string(),
        "单文件审计无法自动核验跨阶段历史连续 PF 或全市场退潮期经历，晋级前请人工确认宪章第七节全部条件。"
            .to_string(),
    ];
    if market.is_none() {
        disclosures.push(
            "当前为离线模式（未连接只读行情库）：仍完整核查补仓/做T/急换/垃圾时段/回撤，K线买点与近5日涨幅待连库后展示。".to_string(),
        );
    }

    LedgerAuditReport {
        stage,
        stage_name: stage_name_display,
        next_stage: spec.next_stage.to_string(),
        market_enriched: market.is_some(),
        range_start,
        range_end,
        total_rows_parsed,
        closed_trade_count: audited.len(),
        carried_in_count: carried_closed_len,
        open_position_count: open_positions.len(),
        reference_capital,
        capital_is_inferred,
        total_net_pnl,
        total_gross_pnl,
        compliant_net_pnl,
        violated_net_pnl,
        max_abs_drawdown: round2(max_abs_dd),
        max_drawdown_pct,
        profit_cushion_pct,
        max_loss_streak,
        auto_demote_triggered,
        severe_violation_trades,
        severe_violation_rate,
        all_gates_passed,
        verdict,
        gate_checks,
        friction: FrictionSummary {
            total_orders,
            min5_commission_orders: min5_orders,
            min5_commission_rate: (total_orders > 0)
                .then(|| round4(min5_orders as f64 / total_orders as f64)),
            small_5k_orders,
            small_5k_rate: (total_orders > 0)
                .then(|| round4(small_5k_orders as f64 / total_orders as f64)),
            total_fees: round2(dec_f64(total_fees_dec)),
            total_commission: round2(dec_f64(total_comm_dec)),
            total_stamp_tax: round2(dec_f64(total_stamp_dec)),
        },
        compliance_groups,
        by_board,
        by_time_window,
        by_entry_style,
        by_scale_type,
        by_focus_pool,
        violation_counts,
        equity_curve,
        trades: audited,
        open_positions,
        disclosures,
    }
}
