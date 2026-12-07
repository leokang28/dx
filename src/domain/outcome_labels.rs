//! Registered descriptive flags are derived only after every prerequisite is observed.
use super::{
    error::Result,
    outcome_measure::{OutcomeMeasure, OutcomeStatus},
    outcome_plan::conflict,
    outcome_returns::OutcomeReturns,
    outcome_rules::OutcomeRules,
    state_numeric as n,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeFlag {
    /// None is unknown, never a negative training label.
    pub value: Option<bool>,
    pub outcome_available_at: Option<DateTime<Utc>>,
    pub required_horizons: Vec<usize>,
    pub time_limitations: Vec<String>,
    pub reasons: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeLabels {
    pub basis: String,
    pub validation_status: String,
    pub one_day_wonder: OutcomeFlag,
    pub startup_failed: OutcomeFlag,
}
fn flag(
    required: &[(usize, &OutcomeMeasure)],
    predicate: impl FnOnce() -> Result<bool>,
) -> Result<OutcomeFlag> {
    let known = required
        .iter()
        .all(|(_, metric)| metric.status == OutcomeStatus::Observed);
    let mut reasons = BTreeSet::new();
    if !known {
        for (horizon, metric) in required
            .iter()
            .filter(|(_, m)| m.status != OutcomeStatus::Observed)
        {
            reasons.insert(format!("horizon_{horizon}_not_observed"));
            reasons.extend(metric.reasons.iter().cloned());
        }
    }
    Ok(OutcomeFlag {
        value: if known { Some(predicate()?) } else { None },
        outcome_available_at: if known {
            required
                .iter()
                .filter_map(|(_, m)| m.outcome_available_at)
                .max()
        } else {
            None
        },
        required_horizons: required.iter().map(|(h, _)| *h).collect(),
        time_limitations: required
            .iter()
            .flat_map(|(_, m)| m.time_limitations.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
        reasons: reasons.into_iter().collect(),
    })
}
pub fn derive_labels(returns: &OutcomeReturns, rules: &OutcomeRules) -> Result<OutcomeLabels> {
    rules.validate()?;
    if returns
        .windows
        .iter()
        .map(|w| w.clock.horizon)
        .collect::<Vec<_>>()
        != rules.horizons
        || returns
            .windows
            .windows(2)
            .any(|w| w[0].clock.evaluation_as_of != w[1].clock.evaluation_as_of)
    {
        return Err(conflict("outcome_label_windows"));
    }
    for window in &returns.windows {
        window
            .analysis_price
            .endpoint_return
            .validate(&window.clock)?;
    }
    let one = &returns.windows[0].analysis_price.endpoint_return;
    let three = &returns.windows[1].analysis_price.endpoint_return;
    let number = |metric: &OutcomeMeasure| {
        metric
            .value
            .as_deref()
            .ok_or_else(|| conflict("outcome_label_value"))
            .and_then(n::number)
    };
    Ok(OutcomeLabels {
        basis: rules.label_basis.clone(),
        validation_status: rules.validation_status.clone(),
        one_day_wonder: flag(&[(1, one), (3, three)], || {
            Ok(number(one)? >= n::number(&rules.one_day_gain)?
                && number(three)? <= n::number(&rules.one_day_reversal)?)
        })?,
        startup_failed: flag(&[(3, three)], || {
            Ok(number(three)? <= n::number(&rules.startup_failed_return)?)
        })?,
    })
}
