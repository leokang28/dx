//! DTOs, internal cycle structs, stage specifications, and numeric rounding helpers.
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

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
pub(super) struct ParsedRow {
    pub(super) orig_idx: usize,
    pub(super) date: NaiveDate,
    pub(super) time: NaiveTime,
    pub(super) time_str: String,
    pub(super) code: String,
    pub(super) name: String,
    pub(super) op: String,
    pub(super) qty: i64,
    pub(super) price: Decimal,
    pub(super) amt: Decimal,
    pub(super) cash_delta: Decimal,
    pub(super) comm: Decimal,
    pub(super) stamp: Decimal,
    pub(super) other_fee: Decimal,
    pub(super) bal_col: i64,
    pub(super) contract: String,
}

#[derive(Clone, Debug)]
pub(super) struct CycleEvent {
    pub(super) date: NaiveDate,
    pub(super) time_str: String,
    pub(super) dt: NaiveDateTime,
    pub(super) is_buy: bool,
    pub(super) qty: i64,
    pub(super) amt: Decimal,
    pub(super) cash_delta: Decimal,
    pub(super) fee: Decimal,
    pub(super) comm: Decimal,
    pub(super) stamp: Decimal,
    pub(super) contract: String,
    pub(super) bal_before: i64,
    pub(super) bal_after: i64,
    pub(super) prev_global_sell: Option<(NaiveDateTime, NaiveDate, String)>,
}

#[derive(Clone, Debug)]
pub(super) struct RawCycle {
    pub(super) code: String,
    pub(super) name: String,
    pub(super) carried_in: bool,
    pub(super) buys: Vec<CycleEvent>,
    pub(super) sells: Vec<CycleEvent>,
    pub(super) div_cash: Decimal,
    pub(super) events: Vec<CycleEvent>,
}

#[derive(Clone, Debug)]
pub(super) struct OrderAgg {
    pub(super) date: NaiveDate,
    pub(super) time_str: String,
    pub(super) dt: NaiveDateTime,
    pub(super) qty: i64,
    pub(super) amt: Decimal,
    pub(super) comm: Decimal,
    pub(super) avg_price: f64,
}

pub(super) struct StageSpec {
    pub(super) name: &'static str,
    pub(super) next_stage: &'static str,
    pub(super) min_trades: usize,
    pub(super) min_pf: f64,
    pub(super) max_severe_rate: f64,
    pub(super) max_dd_pct: f64,
    pub(super) min_cushion_pct: f64,
}

pub(super) fn stage_spec(stage: u8) -> StageSpec {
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

pub(super) fn round2(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 100.0).round() / 100.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

pub(super) fn round4(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 10_000.0).round() / 10_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

pub(super) fn dec_f64(d: Decimal) -> f64 {
    d.to_f64().filter(|v| v.is_finite()).unwrap_or(0.0)
}
