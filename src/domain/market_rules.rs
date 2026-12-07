//! Registered M1 parameters. Missing fields never silently choose a model.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    time::validate_timestamp,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReturnPolicy {
    pub version: String,
    pub formula: String,
    pub currency: String,
    pub factor_unit: String,
    pub evidence: String,
    pub evidence_hash: String,
    pub missing_rule: String,
    pub rounding: String,
}
impl ReturnPolicy {
    pub fn source_verified() -> Result<Self> {
        Ok(Self {
            version:"stock-daily-back-adjusted-change-v1".into(),
            formula:"source_back_adjusted_close_change".into(),currency:"CNY".into(),factor_unit:"dimensionless_positive".into(),
            evidence:"touyan-be mapDailyPrice/mapWideMetricPricePoint: raw OHLC times same-day positive adj_factor; 19 source factor changes checked against 80-digit Decimal; source-adjusted price change only, no independent corporate-action ledger".into(),
            evidence_hash:content_hash(&("b06cab7398602321b7ea9842ff6e312cf9061d1edf987d0f52a5dd514508fb5a","ca8938e1df2f42219ba7067a66bd6fe24f48e6ec600b794affbd250fd3dc8d43"))?,
            missing_rule:"reject_missing_or_nonconsecutive".into(),rounding:"checked_decimal_products_division_then_12dp_half_even".into(),
        })
    }
    pub fn validate(&self) -> Result<()> {
        if self.version.is_empty()
            || self.version.len() > 128
            || self.formula != "source_back_adjusted_close_change"
            || self.currency != "CNY"
            || self.factor_unit != "dimensionless_positive"
            || self.missing_rule != "reject_missing_or_nonconsecutive"
            || self.rounding != "checked_decimal_products_division_then_12dp_half_even"
            || self.evidence.is_empty()
            || self.evidence.len() > 4096
            || !sha256(&self.evidence_hash)
        {
            return Err(DomainError::invalid(
                "return_policy",
                "explicit verified raw-times-daily-factor contract required",
            ));
        }
        Ok(())
    }
}
fn sha256(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MarketCapabilities {
    pub activity: String,
    pub return_series: String,
    pub factor_level: String,
    pub industry: String,
    pub style: String,
    pub research_eligibility: String,
    pub limitations: Vec<String>,
}
impl MarketCapabilities {
    pub fn observed_daily(return_verified: bool) -> Self {
        Self {
            activity: "supported".into(),
            return_series: if return_verified {
                "source_adjusted_price_change"
            } else {
                "unsupported_unverified_policy"
            }
            .into(),
            factor_level: "market_only".into(),
            industry: "unsupported_no_historical_membership".into(),
            style: "unsupported_unverified_historical_units".into(),
            research_eligibility: "blocked_exploratory_only".into(),
            limitations: vec![
                "current_names_are_hints".into(),
                "observed_daily_is_not_historical_listing_status".into(),
                "daily_publication_time_unverified".into(),
                "adjusted_price_change_is_not_executable_total_return".into(),
                "market_only_does_not_control_industry_or_style".into(),
            ],
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MarketRules {
    pub version: String,
    pub amount_lookback: usize,
    pub minimum_median_amount: String,
    pub amount_ratio_cutoff: String,
    pub fit_days: usize,
    pub fit_min_obs: usize,
    pub residual_z_cutoff: String,
    pub residual_scale_floor: String,
    pub mad_multiplier: String,
    pub graph_window: usize,
    pub graph_min_overlap: usize,
    pub correlation_cutoff: String,
    pub min_group: usize,
    pub graph_candidate_cap: usize,
    pub factor_level: String,
    pub market_min_members: usize,
    pub market_min_coverage_bps: u16,
    pub null_replicates: usize,
    pub block_length: usize,
    pub null_seed: u64,
    pub null_max_tail_cutoff: String,
    pub null_pair_product_budget: u64,
    pub null_seconds_budget: u64,
    pub null_missing_rule: String,
    pub numeric_profile: String,
    pub boundary_epsilon: String,
}
pub const MAX_GRAPH_CANDIDATES: usize = 1024;
pub const MAX_GRAPH_EDGES: usize = MAX_GRAPH_CANDIDATES * (MAX_GRAPH_CANDIDATES - 1) / 2;
impl MarketRules {
    pub fn baseline() -> Self {
        Self {
            version: "m1-capacity-v2".into(),
            amount_lookback: 20,
            minimum_median_amount: "1000000".into(),
            amount_ratio_cutoff: "2".into(),
            fit_days: 60,
            fit_min_obs: 50,
            residual_z_cutoff: "3".into(),
            residual_scale_floor: "0.001".into(),
            mad_multiplier: "1.4826".into(),
            graph_window: 20,
            graph_min_overlap: 15,
            correlation_cutoff: "0.6".into(),
            min_group: 3,
            graph_candidate_cap: MAX_GRAPH_CANDIDATES,
            factor_level: "observed_daily_equal_weight_market_leave_one_out".into(),
            market_min_members: 100,
            market_min_coverage_bps: 9000,
            null_replicates: 999,
            block_length: 5,
            null_seed: 0x4d315f6261736531,
            null_max_tail_cutoff: "0.05".into(),
            null_pair_product_budget: 12_000_000_000,
            null_seconds_budget: 120,
            null_missing_rule: "permute_equal_mask_full_blocks_tail_fixed".into(),
            numeric_profile: "scalar_f64_ordered_kahan_qr_v1_12dp_half_even".into(),
            boundary_epsilon: "0.0000000001".into(),
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.version.is_empty()
            || self.version.len() > 128
            || !(2..=120).contains(&self.amount_lookback)
            || !(3..=200).contains(&self.fit_days)
            || self.fit_min_obs < 3
            || self.fit_min_obs > self.fit_days
            || !(3..=60).contains(&self.graph_window)
            || self.graph_min_overlap < 3
            || self.graph_min_overlap > self.graph_window
            || !(3..=MAX_GRAPH_CANDIDATES).contains(&self.graph_candidate_cap)
            || self.min_group < 3
            || self.min_group > self.graph_candidate_cap
            || self.market_min_members < 3
            || self.market_min_members > 10000
            || self.market_min_coverage_bps == 0
            || self.market_min_coverage_bps > 10000
            || !(19..=9999).contains(&self.null_replicates)
            || self.block_length < 2
            || self.block_length > self.graph_window / 2
            || self.null_pair_product_budget == 0
            || self.null_pair_product_budget > 12_000_000_000
            || self.null_seconds_budget == 0
            || self.null_seconds_budget > 300
            || self.factor_level != "observed_daily_equal_weight_market_leave_one_out"
            || self.null_missing_rule != "permute_equal_mask_full_blocks_tail_fixed"
            || self.numeric_profile != "scalar_f64_ordered_kahan_qr_v1_12dp_half_even"
        {
            return Err(DomainError::invalid(
                "market_rules",
                "unsupported or out-of-bounds registered model",
            ));
        }
        for s in [
            &self.minimum_median_amount,
            &self.amount_ratio_cutoff,
            &self.residual_z_cutoff,
            &self.residual_scale_floor,
            &self.mad_multiplier,
            &self.correlation_cutoff,
            &self.null_max_tail_cutoff,
            &self.boundary_epsilon,
        ] {
            let value = super::value::Exact::parse(s)?;
            value.nonnegative("parameter")?;
            if s.parse::<f64>()
                .ok()
                .is_none_or(|v| !v.is_finite() || v <= 0.)
            {
                return Err(DomainError::invalid(
                    "parameter",
                    "positive finite parameter required",
                ));
            }
        }
        if self.correlation_cutoff.parse::<f64>().unwrap() > 1.
            || self.null_max_tail_cutoff.parse::<f64>().unwrap() >= 1.
            || self.boundary_epsilon.parse::<f64>().unwrap() >= 0.001
        {
            return Err(DomainError::invalid(
                "parameter",
                "invalid correlation, tail or boundary threshold",
            ));
        }
        Ok(())
    }
    pub fn fingerprint(&self) -> Result<String> {
        self.validate()?;
        content_hash(self)
    }
    pub fn required_prices(&self) -> usize {
        self.amount_lookback.max(self.fit_days + self.graph_window) + 1
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CalendarSnapshot {
    pub version: String,
    pub source: String,
    pub observed_at: DateTime<Utc>,
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Every natural date appears; true is a shared SH/SZ/BJ trading day.
    pub days: std::collections::BTreeMap<NaiveDate, bool>,
    pub source_content_hash: String,
}
impl CalendarSnapshot {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.observed_at, "calendar.observed_at")?;
        if self.version.is_empty()
            || self.version.len() > 128
            || self.source.is_empty()
            || !sha256(&self.source_content_hash)
            || self.to <= self.from
            || (self.to - self.from).num_days() > 400
            || self.days.len() != (self.to - self.from).num_days() as usize
            || self.days.keys().next() != Some(&self.from)
            || self.days.keys().next_back().copied() != self.to.pred_opt()
        {
            return Err(DomainError::invalid(
                "calendar",
                "complete bounded natural-date calendar required",
            ));
        }
        if content_hash(&self.days)? != self.source_content_hash {
            return Err(DomainError::new(
                "context_conflict",
                "calendar",
                "calendar days differ from source content hash",
            ));
        }
        Ok(())
    }
    pub fn trading_days(&self) -> Result<Vec<NaiveDate>> {
        self.validate()?;
        Ok(self
            .days
            .iter()
            .filter_map(|(d, open)| open.then_some(*d))
            .collect())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn baseline_is_explicit_bounded_and_requires_81_prices() {
        let r = MarketRules::baseline();
        r.validate().unwrap();
        assert_eq!(r.required_prices(), 81);
        assert!(serde_json::from_str::<MarketRules>("{}").is_err());
        let mut bad = r.clone();
        bad.fit_min_obs = 61;
        assert!(bad.validate().is_err());
        assert_eq!(
            r.fingerprint().unwrap(),
            MarketRules::baseline().fingerprint().unwrap()
        );
    }
    #[test]
    fn capacity_version_preserves_legacy_rules_and_does_not_relax_screens() {
        let r = MarketRules::baseline();
        assert_eq!(r.graph_candidate_cap, 1024);
        assert_eq!(r.null_pair_product_budget, 12_000_000_000);
        assert_eq!(r.amount_ratio_cutoff, "2");
        assert_eq!(r.residual_z_cutoff, "3");
        assert_eq!(r.correlation_cutoff, "0.6");
        assert_eq!(r.null_replicates, 999);
        let mut old = r.clone();
        old.version = "m1-baseline-v1".into();
        old.graph_candidate_cap = 256;
        old.null_pair_product_budget = 700_000_000;
        old.validate().unwrap();
        assert_ne!(old.fingerprint().unwrap(), r.fingerprint().unwrap());
        let mut invalid = r;
        invalid.graph_candidate_cap = 1025;
        assert!(invalid.validate().is_err());
    }
}
