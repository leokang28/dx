//! Pure domain engine for Trading Charter v1.0 brokerage ledger auditing.
//!
//! - Uses `rust_decimal::Decimal` for all cash, price, quantity, and fee accounting.
//! - Uses strictly finite `f64` (never `NaN`/`Inf`) for statistical ratios and chart coordinates.
//! - Stateless and read-only: processes uploaded UTF-8 broker TSV/CSV text in memory without
//!   persisting any personal brokerage data to disk or PostgreSQL.
use crate::domain::{
    error::{DomainError, Result},
    policy_config::CharterAuditPolicy,
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    str::FromStr,
};

#[derive(Clone, Debug, Default, Deserialize)]
pub struct LedgerAuditOptions {
    pub since: Option<NaiveDate>,
    pub until: Option<NaiveDate>,
    /// Stage 1 (30%), Stage 2 (60%), or Stage 3 (80-100%). Defaults to 1.
    pub stage: Option<u8>,
    /// Optional explicit initial account capital in CNY for exact drawdown & profit cushion %.
    pub capital: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct LedgerMarketBar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub adj_factor: f64,
}

#[derive(Clone, Debug, Default)]
pub struct BriefDayContext {
    pub charter_tier_code: String,
    pub charter_label: String,
    pub mainline_codes: HashSet<String>,
    pub watchlist_codes: HashSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct LedgerMarketContext {
    pub open_days: Vec<NaiveDate>,
    pub bars_by_code: HashMap<String, HashMap<NaiveDate, LedgerMarketBar>>,
    /// Optional prior-session DX `daily_brief` context keyed by *current* `buy_date`
    /// (maps `buy_date` -> previous trading day's charter tier & mainline/watchlist codes).
    pub brief_by_buy_date: HashMap<NaiveDate, BriefDayContext>,
}

#[derive(Clone, Debug)]
pub struct LedgerMarketScope {
    pub ts_codes: Vec<String>,
    pub min_date: NaiveDate,
    pub max_date: NaiveDate,
}

#[derive(Clone, Debug, Serialize)]
pub struct CharterGateCheck {
    pub code: String,
    pub label: String,
    pub passed: bool,
    pub value_text: String,
    pub threshold_text: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct LedgerGroupMetrics {
    pub key: String,
    pub label: String,
    pub count: usize,
    pub win_count: usize,
    pub win_rate: Option<f64>,
    pub gross_pnl: f64,
    pub net_pnl: f64,
    pub fees: f64,
    pub avg_ret: Option<f64>,
    pub median_ret: Option<f64>,
    pub avg_win_ret: Option<f64>,
    pub avg_loss_ret: Option<f64>,
    pub payoff_ratio: Option<f64>,
    pub profit_factor: Option<f64>,
    pub t1_close_avg_ret: Option<f64>,
    pub avg_hold_days: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ViolationCountItem {
    /// `"severe"` | `"moderate"`
    pub severity: String,
    pub category: String,
    pub count: usize,
    pub total_net_pnl: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct EquityCurvePoint {
    pub seq: usize,
    pub sell_date: NaiveDate,
    pub security_id: String,
    pub security_name: String,
    pub trade_net_pnl: f64,
    pub compliant: bool,
    pub cum_actual_pnl: f64,
    pub cum_compliant_pnl: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct AuditedTradeItem {
    pub security_id: String,
    pub code: String,
    pub security_name: String,
    pub board_label: String,
    pub buy_date: NaiveDate,
    pub buy_time: String,
    pub sell_date: NaiveDate,
    pub sell_time: String,
    pub trading_days_held: Option<i64>,
    pub calendar_days_held: i64,
    pub peak_cost: f64,
    pub gross_pnl: f64,
    pub net_pnl: f64,
    pub fees: f64,
    pub ret: f64,
    pub scale_type: String,
    pub entry_style: String,
    pub buy_pct: Option<f64>,
    pub ret_5d: Option<f64>,
    pub t1_close_ret: Option<f64>,
    pub quick_switch_secs: Option<i64>,
    pub compliant: bool,
    pub severe_flags: Vec<String>,
    pub moderate_flags: Vec<String>,
    pub minor_flags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_day_charter_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_dx_mainline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_dx_watchlist: Option<bool>,
}

#[derive(Clone, Debug, Serialize)]
pub struct OpenPositionReminder {
    pub security_id: String,
    pub code: String,
    pub security_name: String,
    pub shares: i64,
    pub first_buy_date: Option<NaiveDate>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FrictionSummary {
    pub total_orders: usize,
    pub min5_commission_orders: usize,
    pub min5_commission_rate: Option<f64>,
    pub small_5k_orders: usize,
    pub small_5k_rate: Option<f64>,
    pub total_fees: f64,
    pub total_commission: f64,
    pub total_stamp_tax: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct LedgerAuditReport {
    pub stage: u8,
    pub stage_name: String,
    pub next_stage: String,
    pub market_enriched: bool,
    pub range_start: Option<NaiveDate>,
    pub range_end: Option<NaiveDate>,
    pub total_rows_parsed: usize,
    pub closed_trade_count: usize,
    pub carried_in_count: usize,
    pub open_position_count: usize,
    pub reference_capital: f64,
    pub capital_is_inferred: bool,
    pub total_net_pnl: f64,
    pub total_gross_pnl: f64,
    pub compliant_net_pnl: f64,
    pub violated_net_pnl: f64,
    pub max_abs_drawdown: f64,
    pub max_drawdown_pct: f64,
    pub profit_cushion_pct: f64,
    pub max_loss_streak: usize,
    pub auto_demote_triggered: bool,
    pub severe_violation_trades: usize,
    pub severe_violation_rate: f64,
    pub all_gates_passed: bool,
    pub verdict: String,
    pub gate_checks: Vec<CharterGateCheck>,
    pub friction: FrictionSummary,
    pub compliance_groups: Vec<LedgerGroupMetrics>,
    pub by_board: Vec<LedgerGroupMetrics>,
    pub by_time_window: Vec<LedgerGroupMetrics>,
    pub by_entry_style: Vec<LedgerGroupMetrics>,
    pub by_scale_type: Vec<LedgerGroupMetrics>,
    pub by_focus_pool: Vec<LedgerGroupMetrics>,
    pub violation_counts: Vec<ViolationCountItem>,
    pub equity_curve: Vec<EquityCurvePoint>,
    pub trades: Vec<AuditedTradeItem>,
    pub open_positions: Vec<OpenPositionReminder>,
    pub disclosures: Vec<String>,
}

#[derive(Clone, Debug)]
struct ParsedRow {
    orig_idx: usize,
    date: NaiveDate,
    time: NaiveTime,
    time_str: String,
    code: String,
    name: String,
    op: String,
    qty: i64,
    price: Decimal,
    amt: Decimal,
    cash_delta: Decimal,
    comm: Decimal,
    stamp: Decimal,
    other_fee: Decimal,
    bal_col: i64,
    contract: String,
}

#[derive(Clone, Debug)]
struct CycleEvent {
    date: NaiveDate,
    time_str: String,
    dt: NaiveDateTime,
    is_buy: bool,
    qty: i64,
    amt: Decimal,
    cash_delta: Decimal,
    fee: Decimal,
    comm: Decimal,
    stamp: Decimal,
    contract: String,
    bal_before: i64,
    bal_after: i64,
    prev_global_sell: Option<(NaiveDateTime, NaiveDate, String)>,
}

#[derive(Clone, Debug)]
struct RawCycle {
    code: String,
    name: String,
    carried_in: bool,
    buys: Vec<CycleEvent>,
    sells: Vec<CycleEvent>,
    div_cash: Decimal,
    events: Vec<CycleEvent>,
}

#[derive(Clone, Debug)]
struct OrderAgg {
    date: NaiveDate,
    time_str: String,
    dt: NaiveDateTime,
    qty: i64,
    amt: Decimal,
    comm: Decimal,
    avg_price: f64,
}

struct StageSpec {
    name: &'static str,
    next_stage: &'static str,
    min_trades: usize,
    min_pf: f64,
    max_severe_rate: f64,
    max_dd_pct: f64,
    min_cushion_pct: f64,
}

fn stage_spec(stage: u8) -> StageSpec {
    match stage {
        2 => StageSpec {
            name: "Stage 2 · 扩仓期 (60%进攻 / 10%温度计 / 0%空仓)",
            next_stage: "Stage 3 · 成熟进攻期 (主升80~100% / 单票≤50%)",
            min_trades: 30,
            min_pf: 1.40,
            max_severe_rate: 0.03,
            max_dd_pct: 8.0,
            min_cushion_pct: 10.0,
        },
        3 => StageSpec {
            name: "Stage 3 · 成熟进攻期 (80~100% / 单票≤50%)",
            next_stage: "持续稳定复利（守住回撤与零破戒底线）",
            min_trades: 30,
            min_pf: 1.40,
            max_severe_rate: 0.02,
            max_dd_pct: 10.0,
            min_cushion_pct: 0.0,
        },
        _ => StageSpec {
            name: "Stage 1 · 验证期 (30%进攻 / 10%温度计 / 0%空仓)",
            next_stage: "Stage 2 · 扩仓期 (60%进攻 / 单票≤50%)",
            min_trades: 30,
            min_pf: 1.30,
            max_severe_rate: 0.05,
            max_dd_pct: 10.0,
            min_cushion_pct: 0.0,
        },
    }
}

fn round2(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 100.0).round() / 100.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

fn round4(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 10_000.0).round() / 10_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

fn dec_f64(d: Decimal) -> f64 {
    d.to_f64().filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn clean_cell(raw: &str) -> String {
    let mut s = raw.trim().trim_start_matches('\u{feff}').trim();
    if let Some(inner) = s.strip_prefix("=\"") {
        s = inner.trim_end_matches('"');
    } else {
        s = s.trim_matches('"');
    }
    s.trim().to_string()
}

fn normalize_stock_code(raw: &str) -> String {
    let s = clean_cell(raw);
    if s.is_empty() {
        return String::new();
    }
    if s.chars().all(|c| c.is_ascii_digit()) && s.len() < 6 {
        format!("{s:0>6}")
    } else {
        s
    }
}

pub fn to_ts_code(code: &str) -> String {
    if code.contains('.') {
        return code.to_string();
    }
    if code.starts_with('6') || code.starts_with('9') {
        format!("{code}.SH")
    } else if code.starts_with('8') || code.starts_with('4') || code.starts_with("92") {
        format!("{code}.BJ")
    } else {
        format!("{code}.SZ")
    }
}

fn limit_threshold_for_code(code: &str, name: &str) -> f64 {
    if code.starts_with('8') || code.starts_with('4') || code.starts_with("92") {
        0.30
    } else if code.starts_with("30") || code.starts_with("68") {
        0.20
    } else if name.contains("ST") {
        0.05
    } else {
        0.10
    }
}

/// Split a delimited CSV/TSV line while honoring RFC-4180 double-quoted fields containing delimiters.
fn split_delim_line(line: &str, delim: char) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if ch == delim && !in_quotes {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    fields.push(cur);
    fields
}

fn board_label_for_code(code: &str) -> &'static str {
    if code.starts_with("30") {
        "创业板(20cm)"
    } else if code.starts_with("68") {
        "科创板(20cm)"
    } else if code.starts_with("00") {
        "深主板(10cm)"
    } else if code.starts_with("60") {
        "沪主板(10cm)"
    } else if code.starts_with('8') || code.starts_with('4') || code.starts_with("92") {
        "北交所(30cm)"
    } else {
        "其他"
    }
}

fn parse_date(raw: &str) -> Option<NaiveDate> {
    let s = clean_cell(raw);
    NaiveDate::parse_from_str(&s, "%Y%m%d")
        .or_else(|_| NaiveDate::parse_from_str(&s, "%Y-%m-%d"))
        .or_else(|_| NaiveDate::parse_from_str(&s, "%Y/%m/%d"))
        .ok()
}

fn parse_time(raw: &str) -> (NaiveTime, String) {
    let s = clean_cell(raw);
    if let Ok(t) = NaiveTime::parse_from_str(&s, "%H:%M:%S") {
        return (t, t.format("%H:%M:%S").to_string());
    }
    if let Ok(t) = NaiveTime::parse_from_str(&s, "%H:%M") {
        return (t, t.format("%H:%M:%S").to_string());
    }
    if let Ok(t) = NaiveTime::parse_from_str(&s, "%H%M%S") {
        return (t, t.format("%H:%M:%S").to_string());
    }
    let fallback = NaiveTime::from_hms_opt(9, 30, 0).expect("valid");
    (fallback, "09:30:00".to_string())
}

fn parse_dec(raw: &str) -> Decimal {
    let s = clean_cell(raw).replace(',', "");
    if s.is_empty() || s == "--" || s == "-" {
        return Decimal::ZERO;
    }
    Decimal::from_str(&s).unwrap_or(Decimal::ZERO)
}

fn parse_i64_qty(raw: &str) -> i64 {
    parse_dec(raw).trunc().to_i64().unwrap_or(0)
}

fn parse_ledger_rows(ledger_text: &str) -> Result<Vec<ParsedRow>> {
    let lines: Vec<&str> = ledger_text
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty())
        .collect();
    if lines.len() < 2 {
        return Err(DomainError::invalid(
            "ledger_text",
            "交割单为空或缺少数据行（至少需要表头和 1 条成交记录）",
        ));
    }

    let delim = if lines[0].contains('\t') { '\t' } else { ',' };
    let header: Vec<String> = split_delim_line(lines[0], delim)
        .into_iter()
        .map(|s| clean_cell(&s))
        .collect();
    let col_idx = |names: &[&str]| -> Option<usize> {
        for n in names {
            if let Some(pos) = header.iter().position(|h| h == n) {
                return Some(pos);
            }
        }
        None
    };

    let idx_date = col_idx(&["成交日期", "发生日期", "日期"]).ok_or_else(|| {
        DomainError::invalid(
            "ledger_text",
            "无法识别交割单表头：未找到「成交日期」列（请确认导出文件未损坏）",
        )
    })?;
    let idx_op = col_idx(&["操作", "业务名称", "买卖标志"]).ok_or_else(|| {
        DomainError::invalid("ledger_text", "无法识别交割单表头：未找到「操作」列")
    })?;
    let idx_time = col_idx(&["成交时间", "时间"]);
    let idx_code = col_idx(&["证券代码", "股票代码"]);
    let idx_name = col_idx(&["证券名称", "股票名称"]);
    let idx_qty = col_idx(&["成交数量", "发生数量"]);
    let idx_price = col_idx(&["成交均价", "成交价格"]);
    let idx_amt = col_idx(&["成交金额"]);
    let idx_cash = col_idx(&["发生金额", "清算金额"]);
    let idx_comm = col_idx(&["手续费", "佣金"]);
    let idx_stamp = col_idx(&["印花税"]);
    let idx_other = col_idx(&["其他杂费", "过户费"]);
    let idx_bal = col_idx(&["股票余额", "股份余额", "余额"]);
    let idx_contract = col_idx(&["合同编号", "委托编号", "成交编号"]);

    let mut rows = Vec::with_capacity(lines.len() - 1);
    for (orig_idx, line) in lines[1..].iter().enumerate() {
        let cols: Vec<String> = split_delim_line(line, delim);
        let get = |opt: Option<usize>| -> &str {
            opt.and_then(|i| cols.get(i).map(String::as_str))
                .unwrap_or("")
        };
        let Some(date) = parse_date(get(Some(idx_date))) else {
            continue;
        };
        let (time, time_str) = parse_time(get(idx_time));
        let op = clean_cell(get(Some(idx_op)));
        let code = normalize_stock_code(get(idx_code));
        let name = clean_cell(get(idx_name));
        let qty = parse_i64_qty(get(idx_qty)).abs();
        let price = parse_dec(get(idx_price));
        let amt = parse_dec(get(idx_amt)).abs();
        let cash_delta = parse_dec(get(idx_cash));
        let comm = parse_dec(get(idx_comm)).abs();
        let stamp = parse_dec(get(idx_stamp)).abs();
        let other_fee = parse_dec(get(idx_other)).abs();
        let bal_col = parse_i64_qty(get(idx_bal));
        let contract = {
            let c = clean_cell(get(idx_contract));
            if c.is_empty() {
                format!("row-{orig_idx}")
            } else {
                c
            }
        };

        rows.push(ParsedRow {
            orig_idx,
            date,
            time,
            time_str,
            code,
            name,
            op,
            qty,
            price,
            amt,
            cash_delta,
            comm,
            stamp,
            other_fee,
            bal_col,
            contract,
        });
    }

    if rows.is_empty() {
        return Err(DomainError::invalid(
            "ledger_text",
            "未解析到任何有效成交日期记录",
        ));
    }

    // Broker exports list days ascending, intraday executions descending; sort strictly chronologically.
    rows.sort_by(|a, b| {
        a.date
            .cmp(&b.date)
            .then_with(|| a.time.cmp(&b.time))
            .then_with(|| b.orig_idx.cmp(&a.orig_idx))
    });
    Ok(rows)
}

fn is_buy_op(op: &str) -> bool {
    matches!(
        op,
        "证券买入" | "买入" | "担保品买入" | "融资买入" | "买券还券"
    )
}

fn is_sell_op(op: &str) -> bool {
    matches!(
        op,
        "证券卖出" | "卖出" | "担保品卖出" | "卖券还款" | "融券卖出"
    )
}

fn is_bonus_or_split_op(op: &str) -> bool {
    op.contains("红股")
        || op.contains("送股")
        || op.contains("转增")
        || op.contains("配股上市")
        || op.contains("股份转入")
        || op.contains("除权")
}

fn is_dividend_op(op: &str) -> bool {
    (op.contains("红利") || op.contains("股息")) && !op.contains("红股")
}

fn reconstruct_cycles(rows: &[ParsedRow]) -> (Vec<RawCycle>, Vec<RawCycle>, Vec<(RawCycle, i64)>) {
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

fn aggregate_orders(events: &[CycleEvent]) -> Vec<OrderAgg> {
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

fn finite_mean(vals: &[f64]) -> Option<f64> {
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

fn finite_median(vals: &[f64]) -> Option<f64> {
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

fn build_group_metrics(key: &str, label: &str, items: &[&AuditedTradeItem]) -> LedgerGroupMetrics {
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

    Ok(LedgerAuditReport {
        stage,
        stage_name: stage_name_display,
        next_stage: spec.next_stage.to_string(),
        market_enriched: market.is_some(),
        range_start,
        range_end,
        total_rows_parsed,
        closed_trade_count: audited.len(),
        carried_in_count: carried_closed.len(),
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
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
