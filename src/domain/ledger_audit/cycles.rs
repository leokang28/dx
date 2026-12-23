//! Trade cycle reconstruction, order aggregation, market scope extraction, and group metrics.
use super::{
    parser::{
        is_bonus_or_split_op, is_buy_op, is_dividend_op, is_sell_op, parse_ledger_rows, to_ts_code,
    },
    types::{
        AuditedTradeItem, CycleEvent, LedgerAuditOptions, LedgerGroupMetrics, LedgerMarketScope,
        OrderAgg, ParsedRow, RawCycle, dec_f64, round2, round4,
    },
};
use crate::domain::error::Result;
use chrono::{NaiveDate, NaiveDateTime};
use rust_decimal::Decimal;
use std::collections::{HashMap, HashSet};

pub(super) fn reconstruct_cycles(
    rows: &[ParsedRow],
) -> (Vec<RawCycle>, Vec<RawCycle>, Vec<(RawCycle, i64)>) {
    let mut trades_by_code: HashMap<&str, Vec<&ParsedRow>> = HashMap::new();
    for r in rows {
        if !r.code.is_empty()
            && (is_buy_op(&r.op) || is_sell_op(&r.op) || is_bonus_or_split_op(&r.op))
        {
            trades_by_code.entry(r.code.as_str()).or_default().push(r);
        }
    }

    let earliest_date = rows.first().map(|r| r.date);
    let mut init_qty_by_code: HashMap<String, i64> = HashMap::new();
    for (&code, trs) in &trades_by_code {
        let mut cum: i64 = 0;
        let mut min_cum: i64 = 0;
        for r in trs {
            if is_buy_op(&r.op) || is_bonus_or_split_op(&r.op) {
                cum += r.qty;
            } else {
                cum -= r.qty;
            }
            min_cum = min_cum.min(cum);
        }
        if min_cum < 0 {
            init_qty_by_code.insert(code.to_string(), -min_cum);
        } else if let Some(first_tr) = trs.first()
            && Some(first_tr.date) == earliest_date
        {
            let first_day = first_tr.date;
            let mut day_delta: i64 = 0;
            let mut last_bal: i64 = 0;
            for x in trs.iter().filter(|x| x.date == first_day) {
                if is_buy_op(&x.op) || is_bonus_or_split_op(&x.op) {
                    day_delta += x.qty;
                } else {
                    day_delta -= x.qty;
                }
                last_bal = x.bal_col;
            }
            if last_bal > day_delta {
                init_qty_by_code.insert(code.to_string(), last_bal - day_delta);
            }
        }
    }

    let mut bal: HashMap<String, i64> = HashMap::new();
    let mut active: HashMap<String, RawCycle> = HashMap::new();
    for (code, q) in &init_qty_by_code {
        if *q > 0 {
            bal.insert(code.clone(), *q);
            let nm = trades_by_code
                .get(code.as_str())
                .and_then(|v| v.first())
                .map(|r| r.name.clone())
                .unwrap_or_default();
            active.insert(
                code.clone(),
                RawCycle {
                    code: code.clone(),
                    name: nm,
                    carried_in: true,
                    buys: Vec::new(),
                    sells: Vec::new(),
                    div_cash: Decimal::ZERO,
                    events: Vec::new(),
                },
            );
        }
    }

    let mut closed = Vec::new();
    let mut carried_closed = Vec::new();
    let mut last_sell_global: Option<(NaiveDateTime, NaiveDate, String)> = None;

    for r in rows {
        if r.code.is_empty() {
            continue;
        }
        if is_dividend_op(&r.op) {
            if let Some(cyc) = active.get_mut(&r.code) {
                cyc.div_cash += r.cash_delta;
            }
            continue;
        }
        if is_bonus_or_split_op(&r.op) && r.qty > 0 {
            let prev_b = *bal.get(&r.code).unwrap_or(&0);
            if prev_b > 0 {
                let new_b = prev_b + r.qty;
                bal.insert(r.code.clone(), new_b);
            }
            continue;
        }
        let buy = is_buy_op(&r.op);
        let sell = is_sell_op(&r.op);
        if (!buy && !sell) || r.qty <= 0 {
            continue;
        }

        let prev_b = *bal.get(&r.code).unwrap_or(&0);
        let new_b = (prev_b + if buy { r.qty } else { -r.qty }).max(0);
        let dt = NaiveDateTime::new(r.date, r.time);

        let cyc = active.entry(r.code.clone()).or_insert_with(|| RawCycle {
            code: r.code.clone(),
            name: r.name.clone(),
            carried_in: false,
            buys: Vec::new(),
            sells: Vec::new(),
            div_cash: Decimal::ZERO,
            events: Vec::new(),
        });
        if !r.name.is_empty() {
            cyc.name = r.name.clone();
        }

        let amt = if r.amt > Decimal::ZERO {
            r.amt
        } else {
            r.price * Decimal::from(r.qty)
        };
        let fee = r.comm + r.stamp + r.other_fee;
        let cash_delta = if r.cash_delta != Decimal::ZERO {
            r.cash_delta
        } else if buy {
            -(amt + fee)
        } else {
            amt - fee
        };

        let ev = CycleEvent {
            date: r.date,
            time_str: r.time_str.clone(),
            dt,
            is_buy: buy,
            qty: r.qty,
            amt,
            cash_delta,
            fee,
            comm: r.comm,
            stamp: r.stamp,
            contract: r.contract.clone(),
            bal_before: prev_b,
            bal_after: new_b,
            prev_global_sell: last_sell_global.clone(),
        };
        cyc.events.push(ev.clone());
        if buy {
            cyc.buys.push(ev);
        } else {
            cyc.sells.push(ev);
            last_sell_global = Some((dt, r.date, r.code.clone()));
        }

        bal.insert(r.code.clone(), new_b);
        if new_b == 0
            && let Some(fin) = active.remove(&r.code)
        {
            if fin.carried_in {
                carried_closed.push(fin);
            } else if !fin.buys.is_empty() && !fin.sells.is_empty() {
                closed.push(fin);
            }
        }
    }

    let mut open_end: Vec<(RawCycle, i64)> = active
        .into_iter()
        .filter_map(|(code, cyc)| {
            let shares = *bal.get(&code).unwrap_or(&0);
            if shares > 0 {
                Some((cyc, shares))
            } else {
                None
            }
        })
        .collect();
    open_end.sort_by(|a, b| a.0.code.cmp(&b.0.code));
    (closed, carried_closed, open_end)
}

/// Fast pre-parse to extract the exact set of TS codes and date span needed from `ifind_db`.
pub fn extract_ledger_market_scope(
    ledger_text: &str,
    opts: &LedgerAuditOptions,
) -> Result<Option<LedgerMarketScope>> {
    let rows = parse_ledger_rows(ledger_text)?;
    let (closed, _, _) = reconstruct_cycles(&rows);
    let mut codes = HashSet::new();
    let mut min_date: Option<NaiveDate> = None;
    let mut max_date: Option<NaiveDate> = None;

    for c in &closed {
        let Some(first_buy) = c.buys.first() else {
            continue;
        };
        let Some(last_sell) = c.sells.last() else {
            continue;
        };
        if opts.since.is_some_and(|s| first_buy.date < s) {
            continue;
        }
        if opts.until.is_some_and(|u| first_buy.date > u) {
            continue;
        }
        codes.insert(to_ts_code(&c.code));
        min_date = Some(min_date.map_or(first_buy.date, |d| d.min(first_buy.date)));
        max_date = Some(max_date.map_or(last_sell.date, |d| d.max(last_sell.date)));
    }

    match (min_date, max_date) {
        (Some(mn), Some(mx)) if !codes.is_empty() => {
            let mut ts_codes: Vec<String> = codes.into_iter().collect();
            ts_codes.sort();
            Ok(Some(LedgerMarketScope {
                ts_codes,
                min_date: mn,
                max_date: mx,
            }))
        }
        _ => Ok(None),
    }
}

pub(super) fn aggregate_orders(events: &[CycleEvent]) -> Vec<OrderAgg> {
    let mut out: Vec<OrderAgg> = Vec::new();
    let mut idx_map: HashMap<(NaiveDate, String), usize> = HashMap::new();
    for e in events {
        let key = (e.date, e.contract.clone());
        if let Some(&pos) = idx_map.get(&key) {
            out[pos].qty += e.qty;
            out[pos].amt += e.amt;
            out[pos].comm += e.comm;
        } else {
            idx_map.insert(key, out.len());
            out.push(OrderAgg {
                date: e.date,
                time_str: e.time_str.clone(),
                dt: e.dt,
                qty: e.qty,
                amt: e.amt,
                comm: e.comm,
                avg_price: 0.0,
            });
        }
    }
    for o in &mut out {
        if o.qty > 0 {
            o.avg_price = dec_f64(o.amt / Decimal::from(o.qty));
        }
    }
    out
}

pub(super) fn finite_mean(vals: &[f64]) -> Option<f64> {
    let mut s = 0.0;
    let mut n = 0usize;
    for &v in vals {
        if v.is_finite() {
            s += v;
            n += 1;
        }
    }
    if n == 0 { None } else { Some(s / (n as f64)) }
}

pub(super) fn finite_median(vals: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = vals.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let m = v.len();
    Some(if m % 2 == 1 {
        v[m / 2]
    } else {
        0.5 * (v[m / 2 - 1] + v[m / 2])
    })
}

pub(super) fn build_group_metrics(
    key: &str,
    label: &str,
    items: &[&AuditedTradeItem],
) -> LedgerGroupMetrics {
    if items.is_empty() {
        return LedgerGroupMetrics {
            key: key.to_string(),
            label: label.to_string(),
            count: 0,
            win_count: 0,
            win_rate: None,
            gross_pnl: 0.0,
            net_pnl: 0.0,
            fees: 0.0,
            avg_ret: None,
            median_ret: None,
            avg_win_ret: None,
            avg_loss_ret: None,
            payoff_ratio: None,
            profit_factor: None,
            t1_close_avg_ret: None,
            avg_hold_days: None,
        };
    }

    let count = items.len();
    let wins: Vec<&AuditedTradeItem> = items.iter().copied().filter(|x| x.net_pnl > 0.0).collect();
    let losses: Vec<&AuditedTradeItem> =
        items.iter().copied().filter(|x| x.net_pnl <= 0.0).collect();
    let win_count = wins.len();
    let gross_pnl = round2(items.iter().map(|x| x.gross_pnl).sum());
    let net_pnl = round2(items.iter().map(|x| x.net_pnl).sum());
    let fees = round2(items.iter().map(|x| x.fees).sum());

    let rets: Vec<f64> = items.iter().map(|x| x.ret).collect();
    let win_rets: Vec<f64> = wins.iter().map(|x| x.ret).collect();
    let loss_rets: Vec<f64> = losses.iter().map(|x| x.ret).collect();
    let avg_win_ret = finite_mean(&win_rets).map(round4);
    let avg_loss_ret = finite_mean(&loss_rets).map(round4);
    let payoff_ratio = match (avg_win_ret, avg_loss_ret) {
        (Some(w), Some(l)) if l < -1e-9 => Some(round2(w / l.abs())),
        _ => None,
    };

    let sum_w: f64 = wins.iter().map(|x| x.net_pnl).sum();
    let sum_l: f64 = losses.iter().map(|x| x.net_pnl).sum::<f64>().abs();
    let profit_factor = if sum_l > 1e-6 {
        Some(round2(sum_w / sum_l))
    } else {
        None
    };

    let t1_vals: Vec<f64> = items.iter().filter_map(|x| x.t1_close_ret).collect();
    let hold_vals: Vec<f64> = items
        .iter()
        .map(|x| x.trading_days_held.unwrap_or(x.calendar_days_held) as f64)
        .collect();

    LedgerGroupMetrics {
        key: key.to_string(),
        label: label.to_string(),
        count,
        win_count,
        win_rate: Some(round4(win_count as f64 / count as f64)),
        gross_pnl,
        net_pnl,
        fees,
        avg_ret: finite_mean(&rets).map(round4),
        median_ret: finite_median(&rets).map(round4),
        avg_win_ret,
        avg_loss_ret,
        payoff_ratio,
        profit_factor,
        t1_close_avg_ret: finite_mean(&t1_vals).map(round4),
        avg_hold_days: finite_mean(&hold_vals).map(round2),
    }
}
