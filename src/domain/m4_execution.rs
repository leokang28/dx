//! Simplified M4-D Conservative Daily Execution Simulator.
//! Exact `Decimal` cash/shares/fees/equity ledger, long-only finite cash,
//! next-session-open adverse slippage, daily volume participation cap,
//! limit-up/limit-down & single-price-bar rejection, T+1 settlement,
//! and explicit `capability_status` / `capability_gaps` honesty.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
};
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::str::FromStr;
use uuid::Uuid;

pub const M4D_RULE_VERSION: &str = "m4d-conservative-daily-v2";

mod dec_serde {
    use rust_decimal::Decimal;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::str::FromStr;

    pub fn serialize<S>(val: &Decimal, s: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        s.serialize_str(&val.to_string())
    }

    pub fn deserialize<'de, D>(d: D) -> std::result::Result<Decimal, D::Error>
    where
        D: Deserializer<'de>,
    {
        let v = serde_json::Value::deserialize(d)?;
        match v {
            serde_json::Value::String(s) => {
                Decimal::from_str(s.trim()).map_err(serde::de::Error::custom)
            }
            serde_json::Value::Number(n) => {
                Decimal::from_str(&n.to_string()).map_err(serde::de::Error::custom)
            }
            _ => Err(serde::de::Error::custom(
                "expected exact decimal string or number",
            )),
        }
    }
}

mod opt_dec_serde {
    use rust_decimal::Decimal;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::str::FromStr;

    pub fn serialize<S>(val: &Option<Decimal>, s: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match val {
            Some(v) => s.serialize_some(&v.to_string()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(d: D) -> std::result::Result<Option<Decimal>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let opt = Option::<serde_json::Value>::deserialize(d)?;
        match opt {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(serde_json::Value::String(s)) => Decimal::from_str(s.trim())
                .map(Some)
                .map_err(serde::de::Error::custom),
            Some(serde_json::Value::Number(n)) => Decimal::from_str(&n.to_string())
                .map(Some)
                .map_err(serde::de::Error::custom),
            Some(_) => Err(serde::de::Error::custom("expected optional decimal")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityStatus {
    FullSynthetic,
    LimitedRealSource,
    BlockedMissingRules,
}

impl CapabilityStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FullSynthetic => "full_synthetic",
            Self::LimitedRealSource => "limited_real_source",
            Self::BlockedMissingRules => "blocked_missing_rules",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "full_synthetic" => Ok(Self::FullSynthetic),
            "limited_real_source" => Ok(Self::LimitedRealSource),
            "blocked_missing_rules" => Ok(Self::BlockedMissingRules),
            _ => Err(DomainError::invalid(
                "capability_status",
                "unknown capability_status",
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionSourceKind {
    Synthetic,
    RealSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExecutionConfig {
    pub source_kind: ExecutionSourceKind,
    #[serde(with = "dec_serde")]
    pub initial_cash: Decimal,
    /// Lot size in shares (standard A-share buy lot = 100).
    pub lot_size: i64,
    /// Commission in basis points (e.g. `2.5` = 0.025%). `None` -> blocked_missing_rules!
    #[serde(default, with = "opt_dec_serde")]
    pub commission_bps: Option<Decimal>,
    #[serde(default, with = "opt_dec_serde")]
    pub min_commission: Option<Decimal>,
    /// Sell-only stamp duty in basis points (e.g. `5.0` = 0.05%). `None` -> blocked_missing_rules!
    #[serde(default, with = "opt_dec_serde")]
    pub stamp_duty_bps: Option<Decimal>,
    /// Adverse next-open slippage in basis points (e.g. `15.0` = 0.15%). `None` -> blocked_missing_rules!
    #[serde(default, with = "opt_dec_serde")]
    pub slippage_bps: Option<Decimal>,
    /// Maximum participation of daily bar volume in basis points (e.g. `500` = 5% of volume).
    #[serde(default, with = "opt_dec_serde")]
    pub max_participation_bps: Option<Decimal>,
    /// Whether corporate action & intraday limit rules are complete for the source.
    #[serde(default)]
    pub complete_corporate_actions: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DailyBar {
    pub security_id: String,
    pub session_date: NaiveDate,
    #[serde(with = "dec_serde")]
    pub open: Decimal,
    #[serde(with = "dec_serde")]
    pub high: Decimal,
    #[serde(with = "dec_serde")]
    pub low: Decimal,
    #[serde(with = "dec_serde")]
    pub close: Decimal,
    #[serde(default, with = "opt_dec_serde")]
    pub prev_close: Option<Decimal>,
    pub volume_shares: i64,
    #[serde(default)]
    pub suspended: bool,
    #[serde(default)]
    pub limit_up: Option<bool>,
    #[serde(default)]
    pub limit_down: Option<bool>,
    /// Optional explicit price limit ratio (e.g. `0.10` for main board, `0.20` for ChiNext/STAR).
    #[serde(default, with = "opt_dec_serde")]
    pub limit_ratio: Option<Decimal>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderSide {
    Buy,
    Sell,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExecutionSignal {
    /// Post-close signal generation date; executes at NEXT available session open!
    pub signal_date: NaiveDate,
    pub security_id: String,
    pub side: OrderSide,
    /// Target fraction of current portfolio equity for buys (e.g. `0.25`), or fraction of holdings for sells (`1.0`).
    #[serde(with = "dec_serde")]
    pub target_fraction: Decimal,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SimulationRequest {
    pub intent_key: String,
    #[serde(default)]
    pub experiment_id: Option<Uuid>,
    pub config: ExecutionConfig,
    pub bars: Vec<DailyBar>,
    pub signals: Vec<ExecutionSignal>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TradeRecord {
    pub signal_date: NaiveDate,
    pub execution_date: NaiveDate,
    pub security_id: String,
    pub side: OrderSide,
    pub status: String,
    pub reason: Option<String>,
    pub requested_shares: i64,
    pub filled_shares: i64,
    #[serde(with = "opt_dec_serde")]
    pub fill_price: Option<Decimal>,
    #[serde(with = "dec_serde")]
    pub gross_notional: Decimal,
    #[serde(with = "dec_serde")]
    pub commission: Decimal,
    #[serde(with = "dec_serde")]
    pub stamp_duty: Decimal,
    #[serde(with = "dec_serde")]
    pub cash_after: Decimal,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EquityPoint {
    pub session_date: NaiveDate,
    #[serde(with = "dec_serde")]
    pub cash: Decimal,
    #[serde(with = "dec_serde")]
    pub market_value: Decimal,
    #[serde(with = "dec_serde")]
    pub equity: Decimal,
    #[serde(with = "dec_serde")]
    pub drawdown: Decimal,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SimulationSummary {
    pub rule_version: String,
    #[serde(with = "dec_serde")]
    pub initial_cash: Decimal,
    #[serde(with = "dec_serde")]
    pub final_cash: Decimal,
    #[serde(with = "dec_serde")]
    pub final_equity: Decimal,
    #[serde(with = "dec_serde")]
    pub total_return: Decimal,
    #[serde(with = "dec_serde")]
    pub max_drawdown: Decimal,
    #[serde(with = "dec_serde")]
    pub total_commission: Decimal,
    #[serde(with = "dec_serde")]
    pub total_stamp_duty: Decimal,
    pub trade_count: usize,
    pub filled_orders: usize,
    pub rejected_orders: usize,
    pub capped_orders: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExecutionSimulationArtifact {
    pub id: Uuid,
    pub experiment_id: Option<Uuid>,
    pub intent_key: String,
    pub config: ExecutionConfig,
    pub capability_status: CapabilityStatus,
    pub capability_gaps: Vec<String>,
    pub equity_curve: Vec<EquityPoint>,
    pub trades: Vec<TradeRecord>,
    pub summary: SimulationSummary,
    pub content_hash: String,
    pub sealed: bool,
    pub created_at: DateTime<Utc>,
}

impl ExecutionSimulationArtifact {
    pub fn compute_hash(&self) -> Result<String> {
        #[derive(Serialize)]
        struct HashBody<'a> {
            rule_version: &'static str,
            intent_key: &'a str,
            experiment_id: Option<Uuid>,
            capability_status: CapabilityStatus,
            capability_gaps: &'a [String],
            summary: &'a SimulationSummary,
            trades_len: usize,
            equity_len: usize,
        }
        content_hash(&HashBody {
            rule_version: M4D_RULE_VERSION,
            intent_key: &self.intent_key,
            experiment_id: self.experiment_id,
            capability_status: self.capability_status,
            capability_gaps: &self.capability_gaps,
            summary: &self.summary,
            trades_len: self.trades.len(),
            equity_len: self.equity_curve.len(),
        })
    }

    pub fn verify_hash(&self) -> Result<()> {
        if self.content_hash != self.compute_hash()? {
            return Err(DomainError::new(
                "invariant_violation",
                "execution_simulation.content_hash",
                "stored execution_simulation content_hash mismatch",
            ));
        }
        Ok(())
    }
}

struct PositionLot {
    shares: i64,
    acquired_date: NaiveDate,
}

fn decimal_div(num: Decimal, den: Decimal) -> Decimal {
    if den.is_zero() {
        Decimal::ZERO
    } else {
        (num / den).round_dp(6)
    }
}

fn is_single_price_bar(bar: &DailyBar) -> bool {
    bar.open == bar.high && bar.high == bar.low && bar.low == bar.close
}

fn is_limit_up(bar: &DailyBar) -> bool {
    if bar.limit_up == Some(true) {
        return true;
    }
    if let (Some(prev), Some(ratio)) = (bar.prev_close, bar.limit_ratio)
        && prev > Decimal::ZERO
    {
        let limit_price = (prev * (Decimal::ONE + ratio)).round_dp(2);
        return bar.open >= limit_price;
    }
    false
}

fn is_limit_down(bar: &DailyBar) -> bool {
    if bar.limit_down == Some(true) {
        return true;
    }
    if let (Some(prev), Some(ratio)) = (bar.prev_close, bar.limit_ratio)
        && prev > Decimal::ZERO
    {
        let limit_price = (prev * (Decimal::ONE - ratio)).round_dp(2);
        return bar.open <= limit_price;
    }
    false
}

/// Run the conservative daily execution simulator with exact `Decimal` ledger math.
pub fn run_execution_simulation(
    req: &SimulationRequest,
    now: DateTime<Utc>,
) -> Result<ExecutionSimulationArtifact> {
    if req.intent_key.trim().is_empty() || req.intent_key.len() > 128 {
        return Err(DomainError::invalid(
            "intent_key",
            "intent_key must be 1..=128 chars",
        ));
    }
    if req.config.initial_cash <= Decimal::ZERO {
        return Err(DomainError::invalid(
            "initial_cash",
            "initial_cash must be strictly positive",
        ));
    }

    // Check required execution rules honesty first.
    let mut gaps = Vec::new();
    if req.config.lot_size <= 0 {
        gaps.push("missing_valid_lot_size".into());
    }
    if req.config.commission_bps.is_none_or(|v| v < Decimal::ZERO) {
        gaps.push("missing_commission_rule".into());
    }
    if req.config.stamp_duty_bps.is_none_or(|v| v < Decimal::ZERO) {
        gaps.push("missing_stamp_duty_rule".into());
    }
    if req.config.slippage_bps.is_none_or(|v| v < Decimal::ZERO) {
        gaps.push("missing_slippage_rule".into());
    }
    if req
        .config
        .max_participation_bps
        .is_none_or(|v| v <= Decimal::ZERO)
    {
        gaps.push("missing_volume_participation_cap".into());
    }

    if !gaps.is_empty() {
        let summary = SimulationSummary {
            rule_version: M4D_RULE_VERSION.into(),
            initial_cash: req.config.initial_cash,
            final_cash: req.config.initial_cash,
            final_equity: req.config.initial_cash,
            total_return: Decimal::ZERO,
            max_drawdown: Decimal::ZERO,
            total_commission: Decimal::ZERO,
            total_stamp_duty: Decimal::ZERO,
            trade_count: 0,
            filled_orders: 0,
            rejected_orders: 0,
            capped_orders: 0,
        };
        let mut artifact = ExecutionSimulationArtifact {
            id: Uuid::new_v4(),
            experiment_id: req.experiment_id,
            intent_key: req.intent_key.clone(),
            config: req.config.clone(),
            capability_status: CapabilityStatus::BlockedMissingRules,
            capability_gaps: gaps,
            equity_curve: vec![],
            trades: vec![],
            summary,
            content_hash: String::new(),
            sealed: true,
            created_at: now,
        };
        artifact.content_hash = artifact.compute_hash()?;
        return Ok(artifact);
    }

    let capability_status = match req.config.source_kind {
        ExecutionSourceKind::Synthetic => CapabilityStatus::FullSynthetic,
        ExecutionSourceKind::RealSource => {
            gaps.push("daily_ohlcv_only_no_intraday_orderbook".into());
            if !req.config.complete_corporate_actions {
                gaps.push("corporate_action_and_dividend_cashflows_incomplete".into());
            }
            CapabilityStatus::LimitedRealSource
        }
    };

    let bps_div = Decimal::from(10_000);
    let comm_rate = req.config.commission_bps.unwrap() / bps_div;
    let min_comm = req.config.min_commission.unwrap_or(Decimal::ZERO);
    let stamp_rate = req.config.stamp_duty_bps.unwrap() / bps_div;
    let slip_rate = req.config.slippage_bps.unwrap() / bps_div;
    let part_rate = req.config.max_participation_bps.unwrap() / bps_div;
    let lot_size = req.config.lot_size;

    // Organize bars by session_date -> security_id.
    let mut bars_by_date: BTreeMap<NaiveDate, BTreeMap<String, &DailyBar>> = BTreeMap::new();
    for bar in &req.bars {
        if bar.open <= Decimal::ZERO || bar.close <= Decimal::ZERO || bar.volume_shares < 0 {
            return Err(DomainError::invalid(
                "bar",
                "bar prices must be positive and volume >= 0",
            ));
        }
        bars_by_date
            .entry(bar.session_date)
            .or_default()
            .insert(bar.security_id.clone(), bar);
    }
    let session_dates: Vec<NaiveDate> = bars_by_date.keys().copied().collect();

    // Map each signal (generated post-close on signal_date) to the NEXT trading session strictly after signal_date!
    let mut scheduled: BTreeMap<NaiveDate, Vec<&ExecutionSignal>> = BTreeMap::new();
    for sig in &req.signals {
        if sig.target_fraction <= Decimal::ZERO || sig.target_fraction > Decimal::ONE {
            return Err(DomainError::invalid(
                "target_fraction",
                "target_fraction must be in (0, 1]",
            ));
        }
        if let Some(&exec_date) = session_dates.iter().find(|&&d| d > sig.signal_date) {
            scheduled.entry(exec_date).or_default().push(sig);
        }
    }

    let mut cash = req.config.initial_cash;
    let mut positions: BTreeMap<String, Vec<PositionLot>> = BTreeMap::new();
    let mut last_close: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut trades = Vec::new();
    let mut equity_curve = Vec::with_capacity(session_dates.len());
    let mut peak_equity = req.config.initial_cash;
    let mut max_drawdown = Decimal::ZERO;
    let mut total_commission = Decimal::ZERO;
    let mut total_stamp_duty = Decimal::ZERO;
    let mut filled_orders = 0usize;
    let mut rejected_orders = 0usize;
    let mut capped_orders = 0usize;

    for date in session_dates {
        let day_bars = &bars_by_date[&date];

        // Execute scheduled next-session-open orders (Sells first to settle cash, then Buys, deterministically ordered).
        if let Some(day_signals) = scheduled.get(&date) {
            let mut ordered = day_signals.clone();
            ordered.sort_by(|a, b| {
                let side_rank = |s: OrderSide| match s {
                    OrderSide::Sell => 0u8,
                    OrderSide::Buy => 1u8,
                };
                (side_rank(a.side), &a.security_id, a.signal_date).cmp(&(
                    side_rank(b.side),
                    &b.security_id,
                    b.signal_date,
                ))
            });

            // Compute opening mark-to-market equity for buy sizing (finite long-only cash).
            let current_mv = |pos: &BTreeMap<String, Vec<PositionLot>>| -> Decimal {
                pos.iter()
                    .map(|(sec, lots)| {
                        let sh: i64 = lots.iter().map(|l| l.shares).sum();
                        let px = day_bars
                            .get(sec)
                            .map(|b| b.open)
                            .or_else(|| last_close.get(sec).copied())
                            .unwrap_or(Decimal::ZERO);
                        Decimal::from(sh) * px
                    })
                    .sum()
            };

            for sig in ordered {
                let Some(bar) = day_bars.get(&sig.security_id).copied() else {
                    rejected_orders += 1;
                    trades.push(TradeRecord {
                        signal_date: sig.signal_date,
                        execution_date: date,
                        security_id: sig.security_id.clone(),
                        side: sig.side,
                        status: "rejected".into(),
                        reason: Some("missing_execution_bar".into()),
                        requested_shares: 0,
                        filled_shares: 0,
                        fill_price: None,
                        gross_notional: Decimal::ZERO,
                        commission: Decimal::ZERO,
                        stamp_duty: Decimal::ZERO,
                        cash_after: cash,
                    });
                    continue;
                };

                if bar.suspended || bar.volume_shares <= 0 {
                    rejected_orders += 1;
                    trades.push(TradeRecord {
                        signal_date: sig.signal_date,
                        execution_date: date,
                        security_id: sig.security_id.clone(),
                        side: sig.side,
                        status: "rejected".into(),
                        reason: Some("suspended_or_zero_volume".into()),
                        requested_shares: 0,
                        filled_shares: 0,
                        fill_price: None,
                        gross_notional: Decimal::ZERO,
                        commission: Decimal::ZERO,
                        stamp_duty: Decimal::ZERO,
                        cash_after: cash,
                    });
                    continue;
                }

                if is_single_price_bar(bar) {
                    rejected_orders += 1;
                    trades.push(TradeRecord {
                        signal_date: sig.signal_date,
                        execution_date: date,
                        security_id: sig.security_id.clone(),
                        side: sig.side,
                        status: "rejected".into(),
                        reason: Some("single_price_bar_unfillable".into()),
                        requested_shares: 0,
                        filled_shares: 0,
                        fill_price: None,
                        gross_notional: Decimal::ZERO,
                        commission: Decimal::ZERO,
                        stamp_duty: Decimal::ZERO,
                        cash_after: cash,
                    });
                    continue;
                }

                let vol_cap_shares = (Decimal::from(bar.volume_shares) * part_rate)
                    .floor()
                    .to_string()
                    .parse::<i64>()
                    .unwrap_or(0);

                match sig.side {
                    OrderSide::Buy => {
                        if is_limit_up(bar) {
                            rejected_orders += 1;
                            trades.push(TradeRecord {
                                signal_date: sig.signal_date,
                                execution_date: date,
                                security_id: sig.security_id.clone(),
                                side: OrderSide::Buy,
                                status: "rejected".into(),
                                reason: Some("limit_up_unfillable".into()),
                                requested_shares: 0,
                                filled_shares: 0,
                                fill_price: None,
                                gross_notional: Decimal::ZERO,
                                commission: Decimal::ZERO,
                                stamp_duty: Decimal::ZERO,
                                cash_after: cash,
                            });
                            continue;
                        }
                        let fill_px = (bar.open * (Decimal::ONE + slip_rate)).round_dp(4);
                        let equity_now = cash + current_mv(&positions);
                        let target_budget = (equity_now * sig.target_fraction).min(cash);
                        // Account for commission so finite cash NEVER goes negative!
                        let eff_unit = fill_px * (Decimal::ONE + comm_rate);
                        let max_affordable = if eff_unit > Decimal::ZERO {
                            let raw_budget = (target_budget - min_comm).max(Decimal::ZERO);
                            let sh = (raw_budget / eff_unit)
                                .floor()
                                .to_string()
                                .parse::<i64>()
                                .unwrap_or(0);
                            (sh / lot_size) * lot_size
                        } else {
                            0
                        };
                        let vol_cap_lots = (vol_cap_shares / lot_size) * lot_size;
                        let mut fill_shares = max_affordable.min(vol_cap_lots);
                        let mut capped = fill_shares < max_affordable;

                        // Final exact cash guard loop for min_commission edge case.
                        while fill_shares >= lot_size {
                            let gross = (Decimal::from(fill_shares) * fill_px).round_dp(4);
                            let comm = (gross * comm_rate).round_dp(4).max(min_comm);
                            if gross + comm <= cash {
                                break;
                            }
                            fill_shares -= lot_size;
                            capped = false;
                        }

                        if fill_shares < lot_size {
                            rejected_orders += 1;
                            trades.push(TradeRecord {
                                signal_date: sig.signal_date,
                                execution_date: date,
                                security_id: sig.security_id.clone(),
                                side: OrderSide::Buy,
                                status: "rejected".into(),
                                reason: Some(if vol_cap_lots < lot_size {
                                    "volume_cap_below_one_lot".into()
                                } else {
                                    "insufficient_cash_for_one_lot".into()
                                }),
                                requested_shares: max_affordable,
                                filled_shares: 0,
                                fill_price: Some(fill_px),
                                gross_notional: Decimal::ZERO,
                                commission: Decimal::ZERO,
                                stamp_duty: Decimal::ZERO,
                                cash_after: cash,
                            });
                            continue;
                        }

                        let gross = (Decimal::from(fill_shares) * fill_px).round_dp(4);
                        let comm = (gross * comm_rate).round_dp(4).max(min_comm);
                        cash -= gross + comm;
                        total_commission += comm;
                        positions
                            .entry(sig.security_id.clone())
                            .or_default()
                            .push(PositionLot {
                                shares: fill_shares,
                                acquired_date: date,
                            });
                        filled_orders += 1;
                        if capped {
                            capped_orders += 1;
                        }
                        trades.push(TradeRecord {
                            signal_date: sig.signal_date,
                            execution_date: date,
                            security_id: sig.security_id.clone(),
                            side: OrderSide::Buy,
                            status: if capped { "partial_fill" } else { "filled" }.into(),
                            reason: if capped {
                                Some("volume_participation_capped".into())
                            } else {
                                None
                            },
                            requested_shares: max_affordable,
                            filled_shares: fill_shares,
                            fill_price: Some(fill_px),
                            gross_notional: gross,
                            commission: comm,
                            stamp_duty: Decimal::ZERO,
                            cash_after: cash,
                        });
                    }
                    OrderSide::Sell => {
                        if is_limit_down(bar) {
                            rejected_orders += 1;
                            trades.push(TradeRecord {
                                signal_date: sig.signal_date,
                                execution_date: date,
                                security_id: sig.security_id.clone(),
                                side: OrderSide::Sell,
                                status: "rejected".into(),
                                reason: Some("limit_down_unfillable".into()),
                                requested_shares: 0,
                                filled_shares: 0,
                                fill_price: None,
                                gross_notional: Decimal::ZERO,
                                commission: Decimal::ZERO,
                                stamp_duty: Decimal::ZERO,
                                cash_after: cash,
                            });
                            continue;
                        }
                        let lots = positions.entry(sig.security_id.clone()).or_default();
                        let total_held: i64 = lots.iter().map(|l| l.shares).sum();
                        // T+1 rule: ONLY lots acquired strictly BEFORE today (`acquired_date < date`) can be sold!
                        let sellable: i64 = lots
                            .iter()
                            .filter(|l| l.acquired_date < date)
                            .map(|l| l.shares)
                            .sum();
                        if sellable <= 0 {
                            rejected_orders += 1;
                            trades.push(TradeRecord {
                                signal_date: sig.signal_date,
                                execution_date: date,
                                security_id: sig.security_id.clone(),
                                side: OrderSide::Sell,
                                status: "rejected".into(),
                                reason: Some(if total_held > 0 {
                                    "t_plus_1_locked".into()
                                } else {
                                    "no_position".into()
                                }),
                                requested_shares: total_held,
                                filled_shares: 0,
                                fill_price: None,
                                gross_notional: Decimal::ZERO,
                                commission: Decimal::ZERO,
                                stamp_duty: Decimal::ZERO,
                                cash_after: cash,
                            });
                            continue;
                        }
                        let requested = (Decimal::from(sellable) * sig.target_fraction)
                            .floor()
                            .to_string()
                            .parse::<i64>()
                            .unwrap_or(0)
                            .min(sellable);
                        let fill_shares = requested.min(vol_cap_shares);
                        if fill_shares <= 0 {
                            rejected_orders += 1;
                            trades.push(TradeRecord {
                                signal_date: sig.signal_date,
                                execution_date: date,
                                security_id: sig.security_id.clone(),
                                side: OrderSide::Sell,
                                status: "rejected".into(),
                                reason: Some("volume_cap_zero".into()),
                                requested_shares: requested,
                                filled_shares: 0,
                                fill_price: None,
                                gross_notional: Decimal::ZERO,
                                commission: Decimal::ZERO,
                                stamp_duty: Decimal::ZERO,
                                cash_after: cash,
                            });
                            continue;
                        }
                        let capped = fill_shares < requested;
                        let fill_px = (bar.open * (Decimal::ONE - slip_rate))
                            .round_dp(4)
                            .max(Decimal::from_str("0.01").unwrap());
                        let gross = (Decimal::from(fill_shares) * fill_px).round_dp(4);
                        let comm = (gross * comm_rate).round_dp(4).max(min_comm);
                        let duty = (gross * stamp_rate).round_dp(4);

                        // Consume FIFO sellable lots.
                        let mut rem = fill_shares;
                        for lot in lots.iter_mut() {
                            if lot.acquired_date < date && rem > 0 {
                                let take = lot.shares.min(rem);
                                lot.shares -= take;
                                rem -= take;
                            }
                        }
                        lots.retain(|l| l.shares > 0);

                        cash += gross - comm - duty;
                        total_commission += comm;
                        total_stamp_duty += duty;
                        filled_orders += 1;
                        if capped {
                            capped_orders += 1;
                        }
                        trades.push(TradeRecord {
                            signal_date: sig.signal_date,
                            execution_date: date,
                            security_id: sig.security_id.clone(),
                            side: OrderSide::Sell,
                            status: if capped { "partial_fill" } else { "filled" }.into(),
                            reason: if capped {
                                Some("volume_participation_capped".into())
                            } else {
                                None
                            },
                            requested_shares: requested,
                            filled_shares: fill_shares,
                            fill_price: Some(fill_px),
                            gross_notional: gross,
                            commission: comm,
                            stamp_duty: duty,
                            cash_after: cash,
                        });
                    }
                }
            }
        }

        // End-of-day mark-to-market using exact Decimal close prices.
        for (sec, bar) in day_bars {
            last_close.insert(sec.clone(), bar.close);
        }
        let mv: Decimal = positions
            .iter()
            .map(|(sec, lots)| {
                let sh: i64 = lots.iter().map(|l| l.shares).sum();
                let px = last_close.get(sec).copied().unwrap_or(Decimal::ZERO);
                (Decimal::from(sh) * px).round_dp(4)
            })
            .sum();
        let equity = cash + mv;
        if equity > peak_equity {
            peak_equity = equity;
        }
        let dd = if peak_equity > Decimal::ZERO {
            decimal_div(peak_equity - equity, peak_equity)
        } else {
            Decimal::ZERO
        };
        if dd > max_drawdown {
            max_drawdown = dd;
        }
        equity_curve.push(EquityPoint {
            session_date: date,
            cash,
            market_value: mv,
            equity,
            drawdown: dd,
        });
    }

    let final_equity = equity_curve
        .last()
        .map(|p| p.equity)
        .unwrap_or(req.config.initial_cash);
    let total_return = decimal_div(
        final_equity - req.config.initial_cash,
        req.config.initial_cash,
    );

    let summary = SimulationSummary {
        rule_version: M4D_RULE_VERSION.into(),
        initial_cash: req.config.initial_cash,
        final_cash: cash,
        final_equity,
        total_return,
        max_drawdown,
        total_commission,
        total_stamp_duty,
        trade_count: trades.len(),
        filled_orders,
        rejected_orders,
        capped_orders,
    };

    let mut artifact = ExecutionSimulationArtifact {
        id: Uuid::new_v4(),
        experiment_id: req.experiment_id,
        intent_key: req.intent_key.clone(),
        config: req.config.clone(),
        capability_status,
        capability_gaps: gaps,
        equity_curve,
        trades,
        summary,
        content_hash: String::new(),
        sealed: true,
        created_at: now,
    };
    artifact.content_hash = artifact.compute_hash()?;
    Ok(artifact)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    fn base_config() -> ExecutionConfig {
        ExecutionConfig {
            source_kind: ExecutionSourceKind::Synthetic,
            initial_cash: dec("100000"),
            lot_size: 100,
            commission_bps: Some(dec("3")),
            min_commission: Some(dec("5")),
            stamp_duty_bps: Some(dec("5")),
            slippage_bps: Some(dec("10")),
            max_participation_bps: Some(dec("500")),
            complete_corporate_actions: true,
        }
    }

    #[test]
    fn enforces_t_plus_1_limit_up_single_price_volume_cap_slippage_and_exact_decimal_cash() {
        let now: DateTime<Utc> = "2026-10-15T08:00:00Z".parse().unwrap();
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();

        let bars = vec![
            // Day 1: signal day (cannot execute on same day!)
            DailyBar {
                security_id: "000001.SZ".into(),
                session_date: d("2026-10-08"),
                open: dec("10.00"),
                high: dec("10.50"),
                low: dec("9.90"),
                close: dec("10.00"),
                prev_close: Some(dec("10.00")),
                volume_shares: 100_000,
                suspended: false,
                limit_up: None,
                limit_down: None,
                limit_ratio: Some(dec("0.10")),
            },
            // Day 2: limit-up bar -> buy MUST be rejected!
            DailyBar {
                security_id: "000001.SZ".into(),
                session_date: d("2026-10-09"),
                open: dec("11.00"),
                high: dec("11.00"),
                low: dec("10.80"),
                close: dec("11.00"),
                prev_close: Some(dec("10.00")),
                volume_shares: 100_000,
                suspended: false,
                limit_up: Some(true),
                limit_down: None,
                limit_ratio: Some(dec("0.10")),
            },
            // Day 3: normal bar with low volume (20,000 * 5% = 1,000 shares cap!) -> buy capped at 1,000 shares!
            DailyBar {
                security_id: "000001.SZ".into(),
                session_date: d("2026-10-12"),
                open: dec("10.00"),
                high: dec("10.60"),
                low: dec("9.95"),
                close: dec("10.50"),
                prev_close: Some(dec("11.00")),
                volume_shares: 20_000,
                suspended: false,
                limit_up: None,
                limit_down: None,
                limit_ratio: Some(dec("0.10")),
            },
            // Day 4: single-price bar (一字板) -> sell rejected!
            DailyBar {
                security_id: "000001.SZ".into(),
                session_date: d("2026-10-13"),
                open: dec("9.45"),
                high: dec("9.45"),
                low: dec("9.45"),
                close: dec("9.45"),
                prev_close: Some(dec("10.50")),
                volume_shares: 50_000,
                suspended: false,
                limit_up: None,
                limit_down: None,
                limit_ratio: Some(dec("0.10")),
            },
            // Day 5: normal bar -> sell fills with adverse slippage + commission + stamp duty!
            DailyBar {
                security_id: "000001.SZ".into(),
                session_date: d("2026-10-14"),
                open: dec("12.00"),
                high: dec("12.20"),
                low: dec("11.80"),
                close: dec("12.10"),
                prev_close: Some(dec("9.45")),
                volume_shares: 100_000,
                suspended: false,
                limit_up: None,
                limit_down: None,
                limit_ratio: Some(dec("0.10")),
            },
        ];

        let signals = vec![
            // Signal on Day 1 -> executes Day 2 (limit up -> rejected!)
            ExecutionSignal {
                signal_date: d("2026-10-08"),
                security_id: "000001.SZ".into(),
                side: OrderSide::Buy,
                target_fraction: dec("0.50"),
            },
            // Signal on Day 2 -> executes Day 3 (buy capped at 1,000 shares @ 10.01)
            ExecutionSignal {
                signal_date: d("2026-10-09"),
                security_id: "000001.SZ".into(),
                side: OrderSide::Buy,
                target_fraction: dec("0.50"),
            },
            // Same-day sell on Day 3 -> rejected (no position before buy, OR if held today -> t_plus_1_locked)
            ExecutionSignal {
                signal_date: d("2026-10-09"),
                security_id: "000001.SZ".into(),
                side: OrderSide::Sell,
                target_fraction: dec("1.0"),
            },
            // Signal on Day 3 -> executes Day 4 (single-price bar -> rejected!)
            ExecutionSignal {
                signal_date: d("2026-10-12"),
                security_id: "000001.SZ".into(),
                side: OrderSide::Sell,
                target_fraction: dec("1.0"),
            },
            // Signal on Day 4 -> executes Day 5 (fills 1,000 shares @ 11.988)
            ExecutionSignal {
                signal_date: d("2026-10-13"),
                security_id: "000001.SZ".into(),
                side: OrderSide::Sell,
                target_fraction: dec("1.0"),
            },
        ];

        let req = SimulationRequest {
            intent_key: "sim-unit-strict".into(),
            experiment_id: None,
            config: base_config(),
            bars,
            signals,
        };
        let sim = run_execution_simulation(&req, now).unwrap();
        assert_eq!(sim.capability_status, CapabilityStatus::FullSynthetic);
        sim.verify_hash().unwrap();

        // Day 2 buy rejected on limit_up.
        assert_eq!(sim.trades[0].reason.as_deref(), Some("limit_up_unfillable"));
        // Day 3 buy capped at 1,000 shares @ 10.01 (10 bps adverse slippage).
        let buy = sim
            .trades
            .iter()
            .find(|t| t.side == OrderSide::Buy && t.filled_shares > 0)
            .unwrap();
        assert_eq!(buy.filled_shares, 1000);
        assert_eq!(buy.fill_price, Some(dec("10.0100")));
        assert_eq!(buy.reason.as_deref(), Some("volume_participation_capped"));
        // Day 4 sell rejected on single-price bar.
        assert!(
            sim.trades
                .iter()
                .any(|t| t.reason.as_deref() == Some("single_price_bar_unfillable"))
        );
        // Day 5 sell filled 1,000 shares @ 11.988 with exact commission + stamp duty!
        let sell = sim
            .trades
            .iter()
            .find(|t| t.side == OrderSide::Sell && t.filled_shares > 0)
            .unwrap();
        assert_eq!(sell.filled_shares, 1000);
        assert_eq!(sell.fill_price, Some(dec("11.9880")));
        assert!(sell.stamp_duty > Decimal::ZERO);
        // Exact Decimal cash conservation: final_cash == initial_cash - buy_gross + sell_gross - total_commission - total_stamp_duty!
        let expected_cash = dec("100000") - buy.gross_notional + sell.gross_notional
            - sim.summary.total_commission
            - sim.summary.total_stamp_duty;
        assert_eq!(sim.summary.final_cash, expected_cash);
        assert_eq!(sim.summary.final_equity, expected_cash);
    }

    #[test]
    fn missing_cost_rules_blocks_honestly_without_fabricating_trades() {
        let now: DateTime<Utc> = "2026-10-15T08:00:00Z".parse().unwrap();
        let mut cfg = base_config();
        cfg.commission_bps = None;
        cfg.stamp_duty_bps = None;
        let sim = run_execution_simulation(
            &SimulationRequest {
                intent_key: "sim-blocked".into(),
                experiment_id: None,
                config: cfg,
                bars: vec![],
                signals: vec![],
            },
            now,
        )
        .unwrap();
        assert_eq!(sim.capability_status, CapabilityStatus::BlockedMissingRules);
        assert!(
            sim.capability_gaps
                .contains(&"missing_commission_rule".to_string())
        );
        assert!(
            sim.capability_gaps
                .contains(&"missing_stamp_duty_rule".to_string())
        );
        assert!(sim.trades.is_empty());
    }
}
