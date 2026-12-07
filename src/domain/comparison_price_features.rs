//! B1 uses complete original members and selected exchange sessions in the verified price coordinate.
use super::{
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureContext, ComparisonFeatureCoverage,
        ComparisonFeatureDefinition, ComparisonFeatureUnit, ComparisonFeatureValue,
        ComparisonSourceReference, feature_conflict,
    },
    comparison_rules::ComparisonRules,
    episode_contract::EpisodeRules,
    error::{DomainError, Result},
    market_rules::{CalendarSnapshot, ReturnPolicy},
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

pub fn price_feature_definitions() -> Vec<ComparisonFeatureDefinition> {
    [
        (
            "price_momentum_5",
            ComparisonFeatureUnit::CoordinateReturn,
            "complete_member_coordinate_momentum_5_v1",
            ResearchFeatureFamily::PriceHistory,
        ),
        (
            "price_momentum_20",
            ComparisonFeatureUnit::CoordinateReturn,
            "complete_member_coordinate_momentum_20_v1",
            ResearchFeatureFamily::PriceHistory,
        ),
        (
            "return_variance_20",
            ComparisonFeatureUnit::ReturnVariance,
            "complete_member_population_return_variance_20_v1",
            ResearchFeatureFamily::PriceHistory,
        ),
        (
            "amount_ratio_20",
            ComparisonFeatureUnit::Ratio,
            "complete_member_amount_over_prior_20_mean_v1",
            ResearchFeatureFamily::TurnoverHistory,
        ),
    ]
    .into_iter()
    .map(|(key, unit, formula, family)| ComparisonFeatureDefinition {
        key: key.into(),
        family,
        unit,
        formula: formula.into(),
        known_absence_encoding: None,
        not_applicable_encoding: None,
    })
    .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonPriceObservation {
    pub session_date: NaiveDate,
    pub raw_close: Option<String>,
    pub adj_factor: Option<String>,
    pub amount_cny: Option<String>,
    pub price_source: Option<String>,
    pub amount_source: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonSecurityPrices {
    pub security_id: String,
    pub observations: Vec<ComparisonPriceObservation>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonPriceInput {
    pub context: ComparisonFeatureContext,
    /// Exact sorted original snapshot membership, never a successful-price subset.
    pub members: Vec<String>,
    pub calendar: CalendarSnapshot,
    /// Only explicitly selected original days at or before this candidate.
    pub selected_sessions: Vec<NaiveDate>,
    pub securities: Vec<ComparisonSecurityPrices>,
    pub return_policy: ReturnPolicy,
}

fn source<'a>(
    identity: Option<&str>,
    family: ResearchFeatureFamily,
    date: NaiveDate,
    context: &ComparisonFeatureContext,
    inventory: &'a BTreeMap<String, ComparisonSourceReference>,
) -> Result<Option<&'a ComparisonSourceReference>> {
    let Some(identity) = identity else {
        return Ok(None);
    };
    let reference = inventory
        .get(identity)
        .ok_or_else(|| feature_conflict("comparison_price_reference"))?;
    reference.validate_for(context)?;
    if reference.family != family
        || reference.fingerprint()? != identity
        || reference
            .source_as_of
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive()
            != date
    {
        return Err(feature_conflict("comparison_price_reference"));
    }
    Ok(Some(reference))
}

impl ComparisonPriceInput {
    fn validate(
        &self,
        inventory: &BTreeMap<String, ComparisonSourceReference>,
        rules: &ComparisonRules,
    ) -> Result<Vec<NaiveDate>> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_batch_bytes)?;
        bounded_encoding(&inventory, rules.maximum_frozen_bytes)?;
        self.context.validate()?;
        self.return_policy.validate()?;
        if self.return_policy != ReturnPolicy::source_verified()? {
            return Err(feature_conflict("comparison_price_policy"));
        }
        if self.members.len() > EpisodeRules::baseline().max_members
            || self.selected_sessions.len() > ResearchRules::baseline().maximum_sessions
            || self.securities.len() > self.members.len()
        {
            return Err(DomainError::new(
                "capacity_exceeded",
                "comparison_price_input",
                "registered member/session inventory exceeded",
            ));
        }
        let days = self.calendar.trading_days()?;
        let date = self
            .context
            .trigger_at
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        if days.binary_search(&date).is_err()
            || self.members.windows(2).any(|p| p[0] >= p[1])
            || self.selected_sessions.windows(2).any(|p| p[0] >= p[1])
            || self
                .selected_sessions
                .iter()
                .any(|d| *d > date || days.binary_search(d).is_err())
            || self.selected_sessions.binary_search(&date).is_err()
            || self
                .securities
                .windows(2)
                .any(|p| p[0].security_id >= p[1].security_id)
        {
            return Err(feature_conflict("comparison_price_inventory"));
        }
        for member in &self.members {
            let code = if self.context.provenance == Provenance::Synthetic {
                member
                    .strip_prefix("TEST.")
                    .ok_or_else(|| feature_conflict("comparison_price_member"))?
            } else {
                member
            };
            exchange_for_code(code)?;
        }
        for security in &self.securities {
            if security.observations.len() > rules.variance_sessions + 1 {
                return Err(DomainError::new(
                    "capacity_exceeded",
                    "comparison_price_observations",
                    "at most 21 selected observations per original member",
                ));
            }
            if self.members.binary_search(&security.security_id).is_err()
                || security
                    .observations
                    .windows(2)
                    .any(|p| p[0].session_date >= p[1].session_date)
            {
                return Err(feature_conflict("comparison_price_security"));
            }
            for row in &security.observations {
                if self
                    .selected_sessions
                    .binary_search(&row.session_date)
                    .is_err()
                {
                    return Err(feature_conflict("comparison_price_unselected_day"));
                }
                for text in [&row.raw_close, &row.adj_factor, &row.amount_cny]
                    .into_iter()
                    .flatten()
                {
                    n::number(text)?;
                }
                source(
                    row.price_source.as_deref(),
                    ResearchFeatureFamily::PriceHistory,
                    row.session_date,
                    &self.context,
                    inventory,
                )?;
                source(
                    row.amount_source.as_deref(),
                    ResearchFeatureFamily::TurnoverHistory,
                    row.session_date,
                    &self.context,
                    inventory,
                )?;
            }
        }
        Ok(days)
    }
}

#[derive(Clone, Copy)]
enum Metric {
    Momentum(usize),
    Variance,
    Amount,
}
impl Metric {
    fn sessions(self) -> usize {
        match self {
            Self::Momentum(n) => n,
            Self::Variance | Self::Amount => 20,
        }
    }
    fn family(self) -> ResearchFeatureFamily {
        match self {
            Self::Amount => ResearchFeatureFamily::TurnoverHistory,
            _ => ResearchFeatureFamily::PriceHistory,
        }
    }
}

struct MemberValue {
    value: Option<Decimal>,
    reason: Option<&'static str>,
    sources: BTreeSet<String>,
}

fn member_value(
    metric: Metric,
    security: Option<&ComparisonSecurityPrices>,
    dates: &[NaiveDate],
    input: &ComparisonPriceInput,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
) -> Result<MemberValue> {
    let mut result = MemberValue {
        value: None,
        reason: None,
        sources: BTreeSet::new(),
    };
    let Some(security) = security else {
        result.reason = Some("original_member_series_missing");
        return Ok(result);
    };
    let mut values = Vec::with_capacity(dates.len());
    for date in dates {
        if input.selected_sessions.binary_search(date).is_err() {
            result.reason.get_or_insert("required_session_not_selected");
            continue;
        }
        let Some(row) = security
            .observations
            .binary_search_by_key(date, |r| r.session_date)
            .ok()
            .map(|i| &security.observations[i])
        else {
            result.reason.get_or_insert("member_session_missing");
            continue;
        };
        let identity = match metric {
            Metric::Amount => &row.amount_source,
            _ => &row.price_source,
        };
        if let Some(identity) = identity {
            result.sources.insert(identity.clone());
        }
        let reference = source(
            identity.as_deref(),
            metric.family(),
            *date,
            &input.context,
            inventory,
        )?;
        if reference.is_none_or(|r| r.known_at.at().is_none()) {
            result
                .reason
                .get_or_insert("member_source_time_or_reference_missing");
            continue;
        }
        let value = match metric {
            Metric::Amount => match row.amount_cny.as_deref().map(n::number).transpose()? {
                Some(amount) if amount >= Decimal::ZERO => Some(amount),
                _ => {
                    result
                        .reason
                        .get_or_insert("member_amount_missing_or_negative");
                    None
                }
            },
            _ => {
                let close = row.raw_close.as_deref().map(n::number).transpose()?;
                let factor = row.adj_factor.as_deref().map(n::number).transpose()?;
                match (close, factor) {
                    (Some(close), Some(factor))
                        if close > Decimal::ZERO && factor > Decimal::ZERO =>
                    {
                        Some(n::product(close, factor)?)
                    }
                    _ => {
                        result
                            .reason
                            .get_or_insert("member_price_or_factor_missing_or_nonpositive");
                        None
                    }
                }
            }
        };
        if let Some(value) = value {
            values.push(value);
        }
    }
    if result.reason.is_some() {
        return Ok(result);
    }
    let last = *values
        .last()
        .ok_or_else(|| feature_conflict("comparison_price_window"))?;
    result.value = Some(match metric {
        Metric::Momentum(_) => n::difference(n::divide(last, values[0])?, Decimal::ONE)?,
        Metric::Amount => {
            let denominator = n::sum(values[..values.len() - 1].iter().copied())?;
            if denominator <= Decimal::ZERO {
                result.reason = Some("member_amount_baseline_not_positive");
                return Ok(result);
            }
            n::divide(n::product(last, Decimal::from(20))?, denominator)?
        }
        Metric::Variance => {
            let returns = values
                .windows(2)
                .map(|p| n::difference(n::divide(p[1], p[0])?, Decimal::ONE))
                .collect::<Result<Vec<_>>>()?;
            let mean = n::mean(&returns)?;
            let squares = returns
                .iter()
                .map(|value| {
                    let delta = n::difference(*value, mean)?;
                    Ok(n::product(delta, delta)?
                        .round_dp_with_strategy(12, RoundingStrategy::MidpointNearestEven))
                })
                .collect::<Result<Vec<_>>>()?;
            n::mean(&squares)?
        }
    });
    Ok(result)
}

pub fn price_features(
    input: &ComparisonPriceInput,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<Vec<ComparisonFeatureCell>> {
    let calendar = input.validate(inventory, rules)?;
    let date = input
        .context
        .trigger_at
        .with_timezone(&chrono_tz::Asia::Shanghai)
        .date_naive();
    let end = calendar
        .binary_search(&date)
        .map_err(|_| feature_conflict("comparison_price_current_day"))?;
    let definitions = price_feature_definitions();
    let metrics = [
        Metric::Momentum(5),
        Metric::Momentum(20),
        Metric::Variance,
        Metric::Amount,
    ];
    let mut cells = Vec::with_capacity(4);
    for (definition, metric) in definitions.iter().zip(metrics) {
        let mut covered = Vec::new();
        let mut references = BTreeSet::new();
        let mut reason = input.members.is_empty().then_some("no_original_members");
        if let Some(start) = end.checked_sub(metric.sessions()) {
            for member in &input.members {
                let security = input
                    .securities
                    .binary_search_by(|s| s.security_id.cmp(member))
                    .ok()
                    .map(|i| &input.securities[i]);
                let value =
                    member_value(metric, security, &calendar[start..=end], input, inventory)?;
                references.extend(value.sources);
                if let Some(value) = value.value {
                    covered.push(value);
                }
                if let Some(missing) = value.reason {
                    reason.get_or_insert(missing);
                }
            }
        } else {
            reason.get_or_insert("lookback_calendar_insufficient");
        }
        let cell = ComparisonFeatureCell {
            key: definition.key.clone(),
            value: if let Some(reason) = reason {
                ComparisonFeatureValue::Missing {
                    reason: reason.into(),
                }
            } else {
                ComparisonFeatureValue::Observed {
                    value: n::store(n::mean(&covered)?),
                }
            },
            coverage: ComparisonFeatureCoverage {
                covered: covered.len(),
                expected: Some(input.members.len()),
            },
            sources: references.into_iter().collect(),
        };
        cell.validate(definition, inventory, &input.context, rules)?;
        cells.push(cell);
    }
    Ok(cells)
}

#[cfg(test)]
#[path = "comparison_price_features_tests.rs"]
mod tests;
