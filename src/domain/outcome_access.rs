//! Explicit version and metric clocks are independent of research qualification.
use super::{
    error::Result,
    outcome_measure::{OutcomeMeasure, OutcomeStatus},
    outcome_plan::conflict,
    outcome_result::OutcomeResult,
    outcome_returns::OutcomeWindowReturns,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeTarget {
    TotalReturn,
    TotalReturnCloseMfe,
    TotalReturnCloseMae,
    TotalReturnCloseMaxDrawdown,
    AnalysisPriceReturn,
    AnalysisPriceCloseMfe,
    AnalysisPriceCloseMae,
    AnalysisPriceCloseMaxDrawdown,
    BenchmarkReturn,
    ExcessReturn,
}
impl OutcomeTarget {
    pub const ALL: [Self; 10] = [
        Self::TotalReturn,
        Self::TotalReturnCloseMfe,
        Self::TotalReturnCloseMae,
        Self::TotalReturnCloseMaxDrawdown,
        Self::AnalysisPriceReturn,
        Self::AnalysisPriceCloseMfe,
        Self::AnalysisPriceCloseMae,
        Self::AnalysisPriceCloseMaxDrawdown,
        Self::BenchmarkReturn,
        Self::ExcessReturn,
    ];
    pub fn measure(self, window: &OutcomeWindowReturns) -> &OutcomeMeasure {
        match self {
            Self::TotalReturn => &window.total_return.endpoint_return,
            Self::TotalReturnCloseMfe => &window.total_return.close_mfe,
            Self::TotalReturnCloseMae => &window.total_return.close_mae,
            Self::TotalReturnCloseMaxDrawdown => &window.total_return.close_max_drawdown,
            Self::AnalysisPriceReturn => &window.analysis_price.endpoint_return,
            Self::AnalysisPriceCloseMfe => &window.analysis_price.close_mfe,
            Self::AnalysisPriceCloseMae => &window.analysis_price.close_mae,
            Self::AnalysisPriceCloseMaxDrawdown => &window.analysis_price.close_max_drawdown,
            Self::BenchmarkReturn => &window.benchmark_return,
            Self::ExcessReturn => &window.excess_return,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeEligibility {
    pub temporal_eligible: bool,
    /// The current exploratory input contract does not establish research validity.
    pub research_eligible: bool,
    pub reasons: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeWindowRead {
    pub result_hash: String,
    pub plan_hash: String,
    pub query_as_of: DateTime<Utc>,
    pub window: OutcomeWindowReturns,
    pub eligibility: BTreeMap<OutcomeTarget, OutcomeEligibility>,
}

/// Calculates qualification for the supplied frozen window only. The caller must
/// separately establish sealed source identity, content hashes and version
/// visibility; this does not validate a complete `OutcomeResult`.
pub fn window_eligibility(
    window: &OutcomeWindowReturns,
    as_of: DateTime<Utc>,
) -> Result<BTreeMap<OutcomeTarget, OutcomeEligibility>> {
    validate_timestamp(as_of, "outcome_read_as_of")?;
    let mut eligibility = BTreeMap::new();
    for target in OutcomeTarget::ALL {
        let measure = target.measure(window);
        measure.validate(&window.clock)?;
        let temporal_eligible = measure.status == OutcomeStatus::Observed
            && measure.outcome_available_at.is_some_and(|at| at <= as_of);
        let mut reasons = measure.reasons.clone();
        reasons.extend(measure.time_limitations.clone());
        reasons.push("exploratory_not_research_eligible".into());
        if !temporal_eligible {
            reasons.push("mature_visible_numeric_label_required".into());
        }
        reasons.sort();
        reasons.dedup();
        eligibility.insert(
            target,
            OutcomeEligibility {
                temporal_eligible,
                research_eligible: false,
                reasons,
            },
        );
    }
    Ok(eligibility)
}

impl OutcomeResult {
    pub fn window_at(&self, horizon: usize, as_of: DateTime<Utc>) -> Result<OutcomeWindowRead> {
        self.check_visible(as_of)?;
        let window = self
            .returns
            .windows
            .iter()
            .find(|window| window.clock.horizon == horizon)
            .ok_or_else(|| conflict("outcome_horizon"))?;
        let eligibility = window_eligibility(window, as_of)?;
        Ok(OutcomeWindowRead {
            result_hash: self.content_hash.clone(),
            plan_hash: self.plan.content_hash.clone(),
            query_as_of: as_of,
            window: window.clone(),
            eligibility,
        })
    }
}

#[cfg(test)]
#[path = "outcome_access_tests.rs"]
mod tests;
