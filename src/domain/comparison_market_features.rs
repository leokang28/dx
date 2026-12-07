//! B2 shared market proxy from the original complete daily roster, including failed returns.
use super::{
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureContext, ComparisonFeatureCoverage,
        ComparisonFeatureDefinition, ComparisonFeatureUnit, ComparisonFeatureValue,
        ComparisonSourceReference, feature_conflict,
    },
    comparison_rules::ComparisonRules,
    error::{DomainError, Result},
    market_rules::{CalendarSnapshot, ReturnPolicy},
    policy::content_hash,
    record::Provenance,
    research_capabilities::ResearchFeatureFamily,
    research_rules::ResearchRules,
    source_read::exchange_for_code,
    state_inputs::bounded_encoding,
    state_numeric as n,
};
use chrono::NaiveDate;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// Registered comparison policy, not request overrides or mutable M1 defaults.
const MINIMUM_RETURNS: usize = 100;
const MINIMUM_COVERAGE_BPS: usize = 9000;
const MAXIMUM_ROSTER: usize = 10000;

pub fn market_feature_definitions() -> Vec<ComparisonFeatureDefinition> {
    [
        (
            "market_proxy_momentum_5",
            ComparisonFeatureUnit::CoordinateReturn,
            "complete_market_proxy_compound_5_v1",
        ),
        (
            "market_proxy_momentum_20",
            ComparisonFeatureUnit::CoordinateReturn,
            "complete_market_proxy_compound_20_v1",
        ),
        (
            "market_proxy_return_variance_20",
            ComparisonFeatureUnit::ReturnVariance,
            "complete_market_proxy_population_variance_20_v1",
        ),
    ]
    .into_iter()
    .map(|(key, unit, formula)| ComparisonFeatureDefinition {
        key: key.into(),
        family: ResearchFeatureFamily::MarketProxy,
        unit,
        formula: formula.into(),
        known_absence_encoding: None,
        not_applicable_encoding: None,
    })
    .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonMarketObservation {
    pub security_id: String,
    /// Actual original M1 status, not a recomputed eligibility claim.
    pub return_status: String,
    pub adjusted_change: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonMarketDay {
    pub session_date: NaiveDate,
    pub previous_session: NaiveDate,
    pub complete_market_scope: bool,
    /// Original current-day coverage counts, not the multi-day feature universe.
    pub observed_rows: usize,
    pub valid_returns: usize,
    pub observations: Vec<ComparisonMarketObservation>,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonMarketInput {
    pub context: ComparisonFeatureContext,
    pub calendar: CalendarSnapshot,
    pub selected_sessions: Vec<NaiveDate>,
    /// At most the last 20 original daily rosters, in ascending date order.
    pub days: Vec<ComparisonMarketDay>,
    pub return_policy: ReturnPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonMarketDayValue {
    pub session_date: NaiveDate,
    pub previous_session: NaiveDate,
    pub complete_market_scope: bool,
    pub observed_rows: usize,
    /// Securities with original qualified returns / original complete daily roster.
    pub coverage: ComparisonFeatureCoverage,
    pub observations_hash: String,
    pub source: String,
    pub value: ComparisonFeatureValue,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonMarketFeatures {
    /// Complete supplied-day evidence, including every failed gate.
    pub days: Vec<ComparisonMarketDayValue>,
    /// Coverage here counts eligible daily proxies, not securities.
    pub cells: Vec<ComparisonFeatureCell>,
}

impl ComparisonMarketInput {
    fn validate(
        &self,
        inventory: &BTreeMap<String, ComparisonSourceReference>,
        rules: &ComparisonRules,
    ) -> Result<(Vec<NaiveDate>, usize)> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_batch_bytes)?;
        bounded_encoding(&inventory, rules.maximum_frozen_bytes)?;
        self.context.validate()?;
        if self.return_policy != ReturnPolicy::source_verified()? {
            return Err(feature_conflict("comparison_market_policy"));
        }
        if self.days.len() > 20
            || self.selected_sessions.len() > ResearchRules::baseline().maximum_sessions
            || self.days.iter().any(|day| {
                day.observed_rows > MAXIMUM_ROSTER || day.observations.len() > MAXIMUM_ROSTER
            })
        {
            return Err(DomainError::new(
                "capacity_exceeded",
                "comparison_market_input",
                "registered 20 daily rosters / 10000 securities per day exceeded",
            ));
        }
        let calendar = self.calendar.trading_days()?;
        let date = self
            .context
            .trigger_at
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        let end = calendar
            .binary_search(&date)
            .map_err(|_| feature_conflict("comparison_market_current_day"))?;
        if self.selected_sessions.windows(2).any(|p| p[0] >= p[1])
            || self
                .selected_sessions
                .iter()
                .any(|d| *d > date || calendar.binary_search(d).is_err())
            || self.selected_sessions.binary_search(&date).is_err()
            || self
                .days
                .windows(2)
                .any(|p| p[0].session_date >= p[1].session_date)
        {
            return Err(feature_conflict("comparison_market_sessions"));
        }
        for day in &self.days {
            let position = calendar
                .binary_search(&day.session_date)
                .map_err(|_| feature_conflict("comparison_market_day"))?;
            if position == 0
                || position > end
                || position < end.saturating_sub(19)
                || calendar[position - 1] != day.previous_session
                || self
                    .selected_sessions
                    .binary_search(&day.session_date)
                    .is_err()
            {
                return Err(feature_conflict("comparison_market_day"));
            }
            let reference = inventory
                .get(&day.source)
                .ok_or_else(|| feature_conflict("comparison_market_reference"))?;
            reference.validate_for(&self.context)?;
            if reference.fingerprint()? != day.source
                || reference.family != ResearchFeatureFamily::MarketProxy
                || reference
                    .source_as_of
                    .with_timezone(&chrono_tz::Asia::Shanghai)
                    .date_naive()
                    != day.session_date
            {
                return Err(feature_conflict("comparison_market_reference"));
            }
            if day.observations.len() != day.observed_rows
                || day
                    .observations
                    .windows(2)
                    .any(|p| p[0].security_id >= p[1].security_id)
                || day.valid_returns
                    != day
                        .observations
                        .iter()
                        .filter(|r| r.adjusted_change.is_some())
                        .count()
            {
                return Err(feature_conflict("comparison_market_roster"));
            }
            for row in &day.observations {
                let code = if self.context.provenance == Provenance::Synthetic {
                    row.security_id
                        .strip_prefix("TEST.")
                        .ok_or_else(|| feature_conflict("comparison_market_security"))?
                } else {
                    &row.security_id
                };
                exchange_for_code(code)?;
                if row.return_status.trim().is_empty()
                    || row.return_status.len() > 128
                    || (row.return_status == "qualified") != row.adjusted_change.is_some()
                {
                    return Err(feature_conflict("comparison_market_return_status"));
                }
                if let Some(value) = &row.adjusted_change {
                    let value = n::number(value)?;
                    if value < -Decimal::ONE || value.normalize().scale() > 12 {
                        return Err(feature_conflict("comparison_market_return_value"));
                    }
                }
            }
        }
        Ok((calendar, end))
    }
}

fn daily_value(
    day: &ComparisonMarketDay,
    input: &ComparisonMarketInput,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
) -> Result<ComparisonMarketDayValue> {
    let reason = if !day.complete_market_scope {
        Some("market_denominator_unknown")
    } else if inventory[&day.source].known_at.at().is_none() {
        Some("market_source_time_unknown")
    } else if input
        .selected_sessions
        .binary_search(&day.previous_session)
        .is_err()
    {
        Some("market_previous_session_not_selected")
    } else if day.valid_returns < MINIMUM_RETURNS {
        Some("market_return_count_insufficient")
    } else if day.valid_returns * 10000 < day.observed_rows * MINIMUM_COVERAGE_BPS {
        Some("market_return_coverage_insufficient")
    } else {
        None
    };
    let value = if let Some(reason) = reason {
        ComparisonFeatureValue::Missing {
            reason: reason.into(),
        }
    } else {
        let total = n::sum(
            day.observations
                .iter()
                .filter_map(|r| r.adjusted_change.as_deref())
                .map(n::number)
                .collect::<Result<Vec<_>>>()?,
        )?;
        ComparisonFeatureValue::Observed {
            value: n::store(n::divide(total, Decimal::from(day.valid_returns))?),
        }
    };
    Ok(ComparisonMarketDayValue {
        session_date: day.session_date,
        previous_session: day.previous_session,
        complete_market_scope: day.complete_market_scope,
        observed_rows: day.observed_rows,
        coverage: ComparisonFeatureCoverage {
            covered: day.valid_returns,
            expected: day.complete_market_scope.then_some(day.observed_rows),
        },
        observations_hash: content_hash(&day.observations)?,
        source: day.source.clone(),
        value,
    })
}

fn aggregate(values: &[Decimal], variance: bool) -> Result<Decimal> {
    if variance {
        let mean = n::mean(values)?;
        let squares = values
            .iter()
            .map(|v| {
                let delta = n::difference(*v, mean)?;
                Ok(n::product(delta, delta)?
                    .round_dp_with_strategy(12, RoundingStrategy::MidpointNearestEven))
            })
            .collect::<Result<Vec<_>>>()?;
        n::mean(&squares)
    } else {
        let mut coordinate = Decimal::ONE;
        for value in values {
            coordinate = n::product(coordinate, n::sum([Decimal::ONE, *value])?)?
                .round_dp_with_strategy(12, RoundingStrategy::MidpointNearestEven);
        }
        n::difference(coordinate, Decimal::ONE)
    }
}

/// Source adapters must verify complete actual roster bodies/counts against the original manifest.
pub fn market_features(
    input: &ComparisonMarketInput,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ComparisonMarketFeatures> {
    let (calendar, end) = input.validate(inventory, rules)?;
    let days = input
        .days
        .iter()
        .map(|d| daily_value(d, input, inventory))
        .collect::<Result<Vec<_>>>()?;
    let mut cells = Vec::with_capacity(3);
    for (ordinal, definition) in market_feature_definitions().iter().enumerate() {
        let count = if ordinal == 0 { 5 } else { 20 };
        let mut reason = None;
        let mut values = Vec::new();
        let mut sources = BTreeSet::new();
        if let Some(start) = end.checked_sub(count) {
            for date in &calendar[start + 1..=end] {
                if let Ok(index) = days.binary_search_by_key(date, |d| d.session_date) {
                    let day = &days[index];
                    sources.insert(day.source.clone());
                    match &day.value {
                        ComparisonFeatureValue::Observed { value } => {
                            values.push(n::number(value)?)
                        }
                        ComparisonFeatureValue::Missing { reason: missing } => {
                            reason.get_or_insert(missing.as_str());
                        }
                        _ => return Err(feature_conflict("comparison_market_day_value")),
                    }
                } else {
                    reason.get_or_insert("market_required_day_missing");
                }
            }
        } else {
            reason = Some("market_lookback_calendar_insufficient");
        }
        let cell = ComparisonFeatureCell {
            key: definition.key.clone(),
            value: if let Some(reason) = reason {
                ComparisonFeatureValue::Missing {
                    reason: reason.into(),
                }
            } else {
                ComparisonFeatureValue::Observed {
                    value: n::store(aggregate(&values, ordinal == 2)?),
                }
            },
            coverage: ComparisonFeatureCoverage {
                covered: values.len(),
                expected: Some(count),
            },
            sources: sources.into_iter().collect(),
        };
        cell.validate(definition, inventory, &input.context, rules)?;
        cells.push(cell);
    }
    Ok(ComparisonMarketFeatures { days, cells })
}

#[cfg(test)]
#[path = "comparison_market_features_tests.rs"]
mod tests;
