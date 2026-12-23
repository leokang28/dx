//! Per-cycle Trading Charter v1.0 rule evaluation and market/brief alignment.
use super::{
    cycles::{aggregate_orders, reconstruct_cycles},
    parser::{board_label_for_code, limit_threshold_for_code, parse_ledger_rows, to_ts_code},
    report::{LedgerReportBuildInput, assemble_ledger_report},
    types::{
        AuditedTradeItem, FrictionSummary, LedgerAuditOptions, LedgerAuditReport,
        LedgerMarketContext, OpenPositionReminder, RawCycle, dec_f64, round2, round4, stage_spec,
    },
};
use crate::domain::{
    error::{DomainError, Result},
    policy_config::CharterAuditPolicy,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use std::collections::{HashMap, HashSet};

pub fn audit_broker_ledger(
    ledger_text: &str,
    opts: &LedgerAuditOptions,
    market: Option<&LedgerMarketContext>,
) -> Result<LedgerAuditReport> {
    audit_broker_ledger_with_policy(ledger_text, opts, market, &CharterAuditPolicy::default())
}

/// Policy-parameterized stateless brokerage ledger auditor honoring `dx-policy.toml`
/// (`buy_window`, `forbid_window`, `min_order_amount_cny`, `quick_switch_secs`, `cooldown_secs`,
/// `max_loss_hold_days`, `hard_stop_loss_pct`, and per-stage gate thresholds).
pub fn audit_broker_ledger_with_policy(
    ledger_text: &str,
    opts: &LedgerAuditOptions,
    market: Option<&LedgerMarketContext>,
    charter_policy: &CharterAuditPolicy,
) -> Result<LedgerAuditReport> {
    let stage = opts.stage.unwrap_or(1);
    if !(1..=3).contains(&stage) {
        return Err(DomainError::invalid("stage", "stage 仅支持 1 / 2 / 3"));
    }
    if let Some(cap) = opts.capital
        && (!cap.is_finite() || cap <= 0.0)
    {
        return Err(DomainError::invalid("capital", "参考本金必须为正有限数值"));
    }

    let rows = parse_ledger_rows(ledger_text)?;
    let total_rows_parsed = rows.len();
    let (closed, carried_closed, open_end) = reconstruct_cycles(&rows);

    let filtered: Vec<&RawCycle> = closed
        .iter()
        .filter(|c| {
            let Some(fb) = c.buys.first() else {
                return false;
            };
            if opts.since.is_some_and(|s| fb.date < s) {
                return false;
            }
            if opts.until.is_some_and(|u| fb.date > u) {
                return false;
            }
            true
        })
        .collect();

    let mut spec = stage_spec(stage);
    let policy_stage_name: String;
    if let Some(ps) = charter_policy.stages.iter().find(|s| s.stage == stage) {
        policy_stage_name = format!(
            "{} ({}%进攻 / {}%温度计 / {}%空仓)",
            ps.name, ps.attack_cap_pct, ps.thermo_cap_pct, ps.defense_cap_pct
        );
        spec.min_trades = ps.min_closed_trades;
        spec.min_pf = ps.min_compliant_pf;
        spec.max_severe_rate = ps.max_severe_rate;
        spec.max_dd_pct = ps.max_drawdown_pct * 100.0;
    } else {
        policy_stage_name = spec.name.to_string();
    }
    let stage_name_display = policy_stage_name;
    let open_positions: Vec<OpenPositionReminder> = open_end
        .iter()
        .map(|(c, shares)| OpenPositionReminder {
            security_id: to_ts_code(&c.code),
            code: c.code.clone(),
            security_name: c.name.clone(),
            shares: *shares,
            first_buy_date: c.buys.first().map(|e| e.date),
        })
        .collect();

    if filtered.is_empty() {
        return Ok(LedgerAuditReport {
            stage,
            stage_name: stage_name_display,
            next_stage: spec.next_stage.to_string(),
            market_enriched: market.is_some(),
            range_start: opts.since,
            range_end: opts.until,
            total_rows_parsed,
            closed_trade_count: 0,
            carried_in_count: carried_closed.len(),
            open_position_count: open_positions.len(),
            reference_capital: opts.capital.unwrap_or(0.0),
            capital_is_inferred: opts.capital.is_none(),
            total_net_pnl: 0.0,
            total_gross_pnl: 0.0,
            compliant_net_pnl: 0.0,
            violated_net_pnl: 0.0,
            max_abs_drawdown: 0.0,
            max_drawdown_pct: 0.0,
            profit_cushion_pct: 0.0,
            max_loss_streak: 0,
            auto_demote_triggered: false,
            severe_violation_trades: 0,
            severe_violation_rate: 0.0,
            all_gates_passed: false,
            verdict: "所选时间区间内暂无完整闭环交易".to_string(),
            gate_checks: Vec::new(),
            friction: FrictionSummary {
                total_orders: 0,
                min5_commission_orders: 0,
                min5_commission_rate: None,
                small_5k_orders: 0,
                small_5k_rate: None,
                total_fees: 0.0,
                total_commission: 0.0,
                total_stamp_tax: 0.0,
            },
            compliance_groups: Vec::new(),
            by_board: Vec::new(),
            by_time_window: Vec::new(),
            by_entry_style: Vec::new(),
            by_scale_type: Vec::new(),
            by_focus_pool: Vec::new(),
            violation_counts: Vec::new(),
            equity_curve: Vec::new(),
            trades: Vec::new(),
            open_positions,
            disclosures: vec![
                "纯内存实时评测：交割单数据不会写入任何数据库表或服务器磁盘。".to_string(),
            ],
        });
    }

    let day_idx: HashMap<NaiveDate, usize> = market
        .map(|m| {
            m.open_days
                .iter()
                .enumerate()
                .map(|(i, &d)| (d, i))
                .collect()
        })
        .unwrap_or_default();

    let mut total_orders = 0usize;
    let mut min5_orders = 0usize;
    let mut small_5k_orders = 0usize;
    let mut total_fees_dec = Decimal::ZERO;
    let mut total_comm_dec = Decimal::ZERO;
    let mut total_stamp_dec = Decimal::ZERO;

    let min5_exact = Decimal::from(5);
    let threshold_5k = Decimal::from(charter_policy.min_order_amount_cny.round().max(0.0) as i64);
    let buy_win_start = format!("{}:00", charter_policy.buy_window_start);
    let buy_win_end = format!("{}:00", charter_policy.buy_window_end);
    let forbid_win_start = format!("{}:00", charter_policy.forbid_window_start);
    let forbid_win_end = format!("{}:00", charter_policy.forbid_window_end);
    let quick_secs = charter_policy.quick_switch_secs as i64;
    let cooldown_secs = charter_policy.cooldown_secs as i64;
    let max_loss_td = charter_policy.max_loss_hold_days as i64;
    let hard_stop = -charter_policy.hard_stop_loss_pct.abs();
    let warn_stop = hard_stop * 0.8;

    let mut audited: Vec<AuditedTradeItem> = Vec::with_capacity(filtered.len());

    for c in filtered {
        let buy_amt: Decimal = c.buys.iter().map(|e| e.amt).sum();
        let sell_amt: Decimal = c.sells.iter().map(|e| e.amt).sum();
        let fees: Decimal = c.events.iter().map(|e| e.fee).sum();
        let comm: Decimal = c.events.iter().map(|e| e.comm).sum();
        let stamp: Decimal = c.events.iter().map(|e| e.stamp).sum();
        total_fees_dec += fees;
        total_comm_dec += comm;
        total_stamp_dec += stamp;

        let gross_pnl_dec = sell_amt - buy_amt;
        let net_pnl_dec: Decimal =
            c.events.iter().map(|e| e.cash_delta).sum::<Decimal>() + c.div_cash;

        let mut running_cost = Decimal::ZERO;
        let mut peak_cost = Decimal::ZERO;
        for e in &c.events {
            if e.is_buy {
                running_cost += e.amt;
                if running_cost > peak_cost {
                    peak_cost = running_cost;
                }
            } else if e.bal_before > 0 {
                running_cost =
                    running_cost * Decimal::from(e.bal_after) / Decimal::from(e.bal_before);
            }
        }

        let buy_orders = aggregate_orders(&c.buys);
        let sell_orders = aggregate_orders(&c.sells);
        for o in buy_orders.iter().chain(sell_orders.iter()) {
            total_orders += 1;
            if o.comm == min5_exact {
                min5_orders += 1;
            }
            if o.amt < threshold_5k {
                small_5k_orders += 1;
            }
        }

        let fb = &buy_orders[0];
        let ls = sell_orders.last().expect("nonempty sells");
        let cal_days = (ls.date - fb.date).num_days();
        let td_held = match (day_idx.get(&fb.date), day_idx.get(&ls.date)) {
            (Some(&bi), Some(&si)) => Some((si as i64) - (bi as i64)),
            _ => None,
        };

        let first_sell_dt = sell_orders[0].dt;
        let has_buy_after_sell = buy_orders.iter().any(|b| b.dt > first_sell_dt);
        let distinct_buy_dates: HashSet<NaiveDate> = buy_orders.iter().map(|b| b.date).collect();
        let scale_type = if buy_orders.len() == 1 {
            "单笔一次建仓"
        } else if has_buy_after_sell {
            "持仓做T"
        } else {
            let p0 = fb.avg_price;
            let later = &buy_orders[1..];
            if later.iter().all(|b| b.avg_price < p0 * 0.995) {
                "下跌补仓"
            } else if later.iter().all(|b| b.avg_price > p0 * 1.005) {
                "顺势加仓"
            } else if distinct_buy_dates.len() == 1 {
                "同日分批建仓"
            } else {
                "多日混合加仓"
            }
        };

        let mut same_stock_quick = false;
        let quick_switch_secs = c.buys[0]
            .prev_global_sell
            .as_ref()
            .and_then(|(sdt, sd, sc)| {
                if *sd == fb.date {
                    let diff = (fb.dt - *sdt).num_seconds();
                    if (0..=3600 * 6).contains(&diff) {
                        same_stock_quick = *sc == c.code;
                        Some(diff)
                    } else {
                        None
                    }
                } else {
                    None
                }
            });

        let ts_code = to_ts_code(&c.code);
        let lim = limit_threshold_for_code(&c.code, &c.name);
        let mut buy_pct = None;
        let mut ret_5d = None;
        let mut t1_close_ret = None;
        let mut entry_style = "离线未标定";

        if let Some(mkt) = market
            && let Some(sb) = mkt.bars_by_code.get(&ts_code)
            && let Some(&b_idx) = day_idx.get(&fb.date)
            && b_idx >= 1
            && let Some(bar0) = sb.get(&fb.date)
            && let Some(prev_bar) = sb.get(&mkt.open_days[b_idx - 1])
        {
            let adj0 = if bar0.adj_factor > 0.0 {
                bar0.adj_factor
            } else {
                1.0
            };
            let adjp = if prev_bar.adj_factor > 0.0 {
                prev_bar.adj_factor
            } else {
                1.0
            };
            let pc = prev_bar.close * (adjp / adj0);
            let p0 = fb.avg_price;
            if pc > 0.0 && p0 > 0.0 {
                let bp = (p0 - pc) / pc;
                buy_pct = Some(round4(bp));
                let lim_px = (pc * (1.0 + lim) * 100.0).round() / 100.0;
                let at_limit_buy = p0 >= lim_px - 0.02 || bp >= lim - 0.006;
                entry_style = if at_limit_buy {
                    "打板确认"
                } else if bp >= (if lim >= 0.19 { 0.05 } else { 0.03 }) {
                    "半路追高未封板"
                } else if bp >= -0.02 {
                    "平盘/低位起势"
                } else {
                    "水下抄底"
                };
            }
            if b_idx >= 6
                && let Some(b6) = sb.get(&mkt.open_days[b_idx - 6])
                && b6.close > 0.0
                && b6.adj_factor > 0.0
            {
                ret_5d = Some(round4(
                    (prev_bar.close * adjp) / (b6.close * b6.adj_factor) - 1.0,
                ));
            }
            if b_idx + 1 < mkt.open_days.len()
                && let Some(b1) = sb.get(&mkt.open_days[b_idx + 1])
                && p0 > 0.0
            {
                let f1 = if b1.adj_factor > 0.0 {
                    b1.adj_factor / adj0
                } else {
                    1.0
                };
                t1_close_ret = Some(round4((b1.close * f1 - p0) / p0));
            }
        }

        let peak_f = dec_f64(peak_cost);
        let net_f = round2(dec_f64(net_pnl_dec));
        let gross_f = round2(dec_f64(gross_pnl_dec));
        let ret = if peak_f > 0.0 {
            round4(net_f / peak_f)
        } else {
            0.0
        };

        // Charter v1.0 violation evaluation
        let mut severe_flags = Vec::new();
        let mut moderate_flags = Vec::new();
        let minor_flags = Vec::new();

        if matches!(scale_type, "下跌补仓" | "多日混合加仓") {
            severe_flags.push(scale_type.to_string());
        }
        if scale_type == "持仓做T" {
            severe_flags.push("持仓反复做T".to_string());
        }
        let loss_hold_violation = net_f < 0.0
            && match td_held {
                Some(td) => td > max_loss_td,
                None => cal_days > (max_loss_td * 2),
            };
        if loss_hold_violation {
            let suffix = match td_held {
                Some(td) => format!("{td}T"),
                None => format!("{cal_days}d"),
            };
            severe_flags.push(format!("亏损扛单({suffix})"));
        }
        if ret <= hard_stop {
            severe_flags.push(format!(
                "击穿{:.0}%熔断({:.1}%)",
                hard_stop * 100.0,
                ret * 100.0
            ));
        } else if ret <= warn_stop {
            moderate_flags.push(format!(
                "触及{:.0}%止损红线({:.1}%)",
                warn_stop * 100.0,
                ret * 100.0
            ));
        }
        if let Some(secs) = quick_switch_secs {
            let act_lbl = if same_stock_quick {
                "反手买回"
            } else {
                "换股"
            };
            if secs <= quick_secs {
                severe_flags.push(format!(
                    "卖后{}分钟内急{act_lbl}({secs}秒)",
                    (quick_secs / 60).max(1)
                ));
            } else if secs < cooldown_secs {
                severe_flags.push(format!(
                    "违反{}分冷静期·卖后{}分{act_lbl}",
                    (cooldown_secs / 60).max(1),
                    (secs / 60).max(1)
                ));
            }
        }

        if fb.time_str.as_str() >= forbid_win_start.as_str()
            && fb.time_str.as_str() < forbid_win_end.as_str()
        {
            moderate_flags.push(format!("垃圾时段({})", &fb.time_str[..5]));
        } else if fb.time_str.as_str() >= buy_win_end.as_str()
            || fb.time_str.as_str() < buy_win_start.as_str()
        {
            moderate_flags.push(format!("主买窗口外({})", &fb.time_str[..5]));
        }
        if buy_orders.iter().any(|b| b.amt < threshold_5k) {
            let min_ord = charter_policy.min_order_amount_cny.round() as i64;
            let lbl = if min_ord == 5000 {
                "<5千碎单".to_string()
            } else {
                format!("<{min_ord}元碎单")
            };
            severe_flags.push(lbl);
        }

        let mut prev_day_charter_tier = None;
        let mut in_dx_mainline = None;
        let mut in_dx_watchlist = None;
        if let Some(ctx) = market.and_then(|m| m.brief_by_buy_date.get(&fb.date)) {
            prev_day_charter_tier = Some(ctx.charter_label.clone());
            if ctx.charter_tier_code == "defense" {
                severe_flags.push("0成防守日破戒开新仓".to_string());
            }
            if !ctx.mainline_codes.is_empty() || !ctx.watchlist_codes.is_empty() {
                let in_wl = ctx.watchlist_codes.contains(&ts_code);
                let inside = in_wl || ctx.mainline_codes.contains(&ts_code);
                in_dx_watchlist = Some(in_wl);
                in_dx_mainline = Some(inside);
            }
        }

        let compliant = severe_flags.is_empty() && moderate_flags.is_empty();
        audited.push(AuditedTradeItem {
            security_id: ts_code,
            code: c.code.clone(),
            security_name: c.name.clone(),
            board_label: board_label_for_code(&c.code).to_string(),
            buy_date: fb.date,
            buy_time: fb.time_str.clone(),
            sell_date: ls.date,
            sell_time: ls.time_str.clone(),
            trading_days_held: td_held,
            calendar_days_held: cal_days,
            peak_cost: round2(peak_f),
            gross_pnl: gross_f,
            net_pnl: net_f,
            fees: round2(dec_f64(fees)),
            ret,
            scale_type: scale_type.to_string(),
            entry_style: entry_style.to_string(),
            buy_pct,
            ret_5d,
            t1_close_ret,
            quick_switch_secs,
            compliant,
            severe_flags,
            moderate_flags,
            minor_flags,
            prev_day_charter_tier,
            in_dx_mainline,
            in_dx_watchlist,
        });
    }

    Ok(assemble_ledger_report(LedgerReportBuildInput {
        opts,
        market,
        stage,
        spec,
        stage_name_display,
        total_rows_parsed,
        carried_closed_len: carried_closed.len(),
        open_positions,
        total_orders,
        min5_orders,
        small_5k_orders,
        total_fees_dec,
        total_comm_dec,
        total_stamp_dec,
        audited,
    }))
}
