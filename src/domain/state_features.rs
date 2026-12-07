//! Fixed-denominator state features; every incomplete path retains the original pool.
use super::{
    error::Result,
    state_inputs::{StateInputs, StateSecurityInput},
    state_numeric as n,
    state_rules::{StateMetric, StateRules},
};
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricStatus {
    Observed,
    Unknown,
    NotApplicable,
    WaitingWindow,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateMeasure {
    pub status: MetricStatus,
    pub value: Option<String>,
    pub sample_count: usize,
    pub denominator: usize,
    pub reasons: Vec<String>,
}
impl StateMeasure {
    pub(super) fn measured(value: Decimal, n: usize, denominator: usize) -> Self {
        Self {
            status: MetricStatus::Observed,
            value: Some(n::store(value)),
            sample_count: n,
            denominator,
            reasons: vec![],
        }
    }
    pub(super) fn unavailable(
        status: MetricStatus,
        n: usize,
        denominator: usize,
        reason: &str,
    ) -> Self {
        Self {
            status,
            value: None,
            sample_count: n,
            denominator,
            reasons: vec![reason.into()],
        }
    }
    pub(super) fn decimal(&self) -> Result<Option<Decimal>> {
        self.value.as_deref().map(n::number).transpose()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diffusion {
    pub frozen_denominator: usize,
    pub active_count: usize,
    pub missing_count: usize,
    pub continuously_active_count: usize,
    pub continuity_known: bool,
    pub discovery_complete: bool,
    pub confirmation_complete: bool,
    pub discovered_count: usize,
    pub confirmed_count: usize,
    pub new_confirmed_count: usize,
    pub confirmed_in_discovery_count: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateFeatureFrame {
    pub session_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub metrics: BTreeMap<StateMetric, StateMeasure>,
    pub diffusion: Diffusion,
    pub activity_distribution: Vec<String>,
    pub price_coordinate: String,
    pub portfolio_value: StateMeasure,
    pub shock_date: Option<NaiveDate>,
    pub shock_pre_value: Option<String>,
    pub shock_low_value: Option<String>,
}
fn price(row: &StateSecurityInput) -> Result<Option<Decimal>> {
    match (&row.raw_close, &row.adj_factor) {
        (Some(p), Some(f)) => Ok(Some(n::product(n::number(p)?, n::number(f)?)?)),
        _ => Ok(None),
    }
}
fn numeric_measure(values: &[Option<Decimal>], reason: &str) -> Result<StateMeasure> {
    let n = values.len();
    let known = values.iter().filter_map(|v| *v).collect::<Vec<_>>();
    if n == 0 || known.len() != n {
        return Ok(StateMeasure::unavailable(
            MetricStatus::Unknown,
            known.len(),
            n,
            reason,
        ));
    }
    Ok(StateMeasure::measured(n::mean(&known)?, n, n))
}
fn flag(value: Option<bool>, reason: &str) -> StateMeasure {
    match value {
        Some(v) => StateMeasure::measured(Decimal::from(u8::from(v)), 1, 1),
        None => StateMeasure::unavailable(MetricStatus::Unknown, 0, 1, reason),
    }
}
fn ratio(count: usize, denominator: usize) -> Result<Decimal> {
    n::divide(Decimal::from(count), Decimal::from(denominator))
}
fn measurement(
    frames: &[StateFeatureFrame],
    day: usize,
    metric: StateMetric,
) -> Result<Option<Decimal>> {
    frames[day].metrics[&metric].decimal()
}

pub fn state_features(input: &StateInputs, rules: &StateRules) -> Result<Vec<StateFeatureFrame>> {
    state_features_cancellable(input, rules, &|| false)
}

pub(crate) fn check_cancelled(cancelled: &impl Fn() -> bool) -> Result<()> {
    if cancelled() {
        return Err(super::error::DomainError::new(
            "cancelled",
            "state_compute",
            "state computation cancelled",
        ));
    }
    Ok(())
}

pub(crate) fn state_features_cancellable(
    input: &StateInputs,
    rules: &StateRules,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<StateFeatureFrame>> {
    state_features_with_prior(input, rules, None, cancelled)
}

pub(crate) fn state_features_with_prior(
    input: &StateInputs,
    rules: &StateRules,
    previous_frame: Option<&StateFeatureFrame>,
    cancelled: &impl Fn() -> bool,
) -> Result<Vec<StateFeatureFrame>> {
    check_cancelled(cancelled)?;
    input.validate(rules)?;
    use StateMetric::*;
    let size = input.pool.len();
    let mut output: Vec<StateFeatureFrame> = Vec::new();
    let fixed_ids = input
        .pool
        .iter()
        .map(|m| m.security_id.as_str())
        .collect::<BTreeSet<_>>();
    let anomaly = n::number(&rules.anomaly_z)?;
    let shock_threshold = n::number(&rules.shock_residual)?;
    let repair_threshold = n::number(&rules.repair_threshold)?;
    let mut paths: Vec<Vec<Option<Decimal>>> = Vec::new();
    let mut portfolios: Vec<Option<Decimal>> = Vec::new();
    let mut shock: Option<usize> = None;
    let mut hold = 0usize;
    let mut active_all = vec![true; size];
    let mut continuity_known = true;
    for (t, day) in input.days.iter().enumerate() {
        check_cancelled(cancelled)?;
        let by_code = day
            .observations
            .iter()
            .map(|o| (o.security_id.as_str(), o))
            .collect::<BTreeMap<_, _>>();
        let rows = input
            .pool
            .iter()
            .map(|m| {
                if m.valid_until.is_some_and(|end| end <= day.as_of) {
                    None
                } else {
                    by_code.get(m.security_id.as_str()).copied()
                }
            })
            .collect::<Vec<_>>();
        let mut prices = Vec::new();
        let mut residuals = Vec::new();
        let mut amounts = Vec::new();
        let mut activities = Vec::new();
        let mut active_count = 0usize;
        let mut missing = 0usize;
        for (i, row) in rows.iter().enumerate() {
            if i % 128 == 0 {
                check_cancelled(cancelled)?;
            }
            prices.push(row.map(price).transpose()?.flatten());
            residuals.push(
                row.and_then(|r| r.residual.as_deref())
                    .map(n::number)
                    .transpose()?,
            );
            amounts.push(
                row.and_then(|r| r.amount_cny.as_deref())
                    .map(n::number)
                    .transpose()?,
            );
            activities.push(
                match row.and_then(|r| r.amount_cny.as_ref().zip(r.amount_baseline_cny.as_ref())) {
                    Some((a, b)) => Some(n::divide(n::number(a)?, n::number(b)?)?),
                    None => None,
                },
            );
            match row
                .and_then(|r| r.z.as_deref())
                .map(n::number)
                .transpose()?
            {
                Some(z) => {
                    let active = z >= anomaly;
                    active_count += usize::from(active);
                    active_all[i] &= active;
                }
                None => {
                    missing += 1;
                    continuity_known = false;
                    active_all[i] = false;
                }
            }
        }
        paths.push(prices);
        let mut metrics = BTreeMap::new();
        metrics.insert(Candidate, flag(day.candidate, "candidate_coverage_unknown"));
        metrics.insert(
            IndependentEvidence,
            flag(day.independent_evidence, "independent_evidence_unknown"),
        );
        metrics.insert(
            Breadth,
            if size > 0 && missing == 0 {
                StateMeasure::measured(ratio(active_count, size)?, size, size)
            } else {
                StateMeasure::unavailable(
                    MetricStatus::Unknown,
                    size - missing,
                    size,
                    "frozen_anomaly_observations_missing",
                )
            },
        );
        let abnormal = numeric_measure(&residuals, "frozen_residuals_missing")?;
        let absolute = match abnormal.decimal()? {
            Some(v) => StateMeasure::measured(v.abs(), size, size),
            None => abnormal.clone(),
        };
        metrics.insert(AbnormalReturn, abnormal);
        metrics.insert(AbsoluteReturn, absolute);
        metrics.insert(
            Activity,
            numeric_measure(&activities, "frozen_activity_missing")?,
        );
        let concentration = if size > 0 && amounts.iter().all(Option::is_some) {
            let amounts = amounts.iter().flatten().copied().collect::<Vec<_>>();
            let total = n::sum(amounts.iter().copied())?;
            if total == Decimal::ZERO {
                StateMeasure::unavailable(
                    MetricStatus::NotApplicable,
                    size,
                    size,
                    "zero_total_amount",
                )
            } else {
                // Divide before squaring: amount^2 can overflow even when every share is safely bounded.
                let squares = amounts
                    .iter()
                    .map(|a| {
                        let share = n::divide(*a, total)?;
                        n::product(share, share)
                    })
                    .collect::<Result<Vec<_>>>()?;
                StateMeasure::measured(n::sum(squares)?, size, size)
            }
        } else {
            StateMeasure::unavailable(
                MetricStatus::Unknown,
                amounts.iter().flatten().count(),
                size,
                "frozen_amount_missing",
            )
        };
        metrics.insert(Concentration, concentration);
        let relatives = paths[t]
            .iter()
            .zip(&paths[0])
            .map(|(p, b)| match (p, b) {
                (Some(p), Some(b)) => Ok(Some(n::divide(*p, *b)?)),
                _ => Ok(None),
            })
            .collect::<Result<Vec<_>>>()?;
        let portfolio = numeric_measure(&relatives, "frozen_price_path_missing")?;
        let value = portfolio.decimal()?;
        portfolios.push(value);
        metrics.insert(
            PriceExtension,
            match value {
                Some(v) => StateMeasure::measured(n::difference(v, Decimal::ONE)?, size, size),
                None => portfolio.clone(),
            },
        );
        for (metric, base) in [(BreadthChange, Breadth), (ActivityChange, Activity)] {
            let change = if t == 0 {
                if let Some(prev) = previous_frame {
                    match (
                        metrics[&base].decimal()?,
                        prev.metrics
                            .get(&base)
                            .and_then(|m| m.decimal().ok())
                            .flatten(),
                    ) {
                        (Some(now), Some(prior)) => {
                            StateMeasure::measured(n::difference(now, prior)?, size, size)
                        }
                        _ => StateMeasure::unavailable(
                            MetricStatus::Unknown,
                            0,
                            size,
                            "consecutive_observations_missing",
                        ),
                    }
                } else {
                    StateMeasure::unavailable(
                        MetricStatus::WaitingWindow,
                        0,
                        size,
                        "previous_session_required",
                    )
                }
            } else {
                match (
                    metrics[&base].decimal()?,
                    measurement(&output, t - 1, base)?,
                ) {
                    (Some(now), Some(prior)) => {
                        StateMeasure::measured(n::difference(now, prior)?, size, size)
                    }
                    _ => StateMeasure::unavailable(
                        MetricStatus::Unknown,
                        0,
                        size,
                        "consecutive_observations_missing",
                    ),
                }
            };
            metrics.insert(metric, change);
        }
        let confirmed = day
            .confirmed
            .iter()
            .map(|m| m.security_id.as_str())
            .collect::<BTreeSet<_>>();
        let new_count = day
            .confirmed
            .iter()
            .filter(|m| {
                !fixed_ids.contains(m.security_id.as_str())
                    && m.confirmed_at > input.days[0].as_of
                    && day.discovery.binary_search(&m.security_id).is_ok()
            })
            .count();
        metrics.insert(
            NewConfirmed,
            if day.discovery_complete && day.confirmation_complete {
                StateMeasure::measured(Decimal::from(new_count), 1, day.discovery.len())
            } else {
                StateMeasure::unavailable(
                    MetricStatus::Unknown,
                    0,
                    day.discovery.len(),
                    "dynamic_coverage_unknown",
                )
            },
        );
        if t > 0
            && metrics[&AbnormalReturn]
                .decimal()?
                .is_some_and(|v| v <= shock_threshold)
        {
            shock = Some(t);
            hold = 0;
        }
        let mut shock_pre = None;
        let mut shock_low = None;
        if let Some(start) = shock {
            metrics.insert(Shock, flag(Some(true), ""));
            let observed = portfolios[start - 1..=t].iter().flatten().count();
            let complete = observed == t - start + 2;
            let mut member_count = None;
            let (price_repair, member_repair) = if complete {
                let pre = portfolios[start - 1].expect("complete");
                let low = portfolios[start..=t]
                    .iter()
                    .flatten()
                    .copied()
                    .min()
                    .expect("current");
                shock_pre = Some(n::store(pre));
                shock_low = Some(n::store(low));
                let deficit = n::difference(pre, low)?;
                let price_repair = if deficit > Decimal::ZERO {
                    StateMeasure::measured(
                        n::divide(n::difference(value.expect("complete"), low)?, deficit)?,
                        size,
                        size,
                    )
                } else {
                    StateMeasure::unavailable(
                        MetricStatus::NotApplicable,
                        size,
                        size,
                        "no_positive_price_loss",
                    )
                };
                let mut repaired = 0usize;
                for i in 0..size {
                    if i % 128 == 0 {
                        check_cancelled(cancelled)?;
                    }
                    let own_pre = paths[start - 1][i].expect("complete");
                    let own_low = paths[start..=t]
                        .iter()
                        .filter_map(|p| p[i])
                        .min()
                        .expect("complete");
                    let now = paths[t][i].expect("complete");
                    let loss = n::difference(own_pre, own_low)?;
                    if (loss > Decimal::ZERO
                        && n::divide(n::difference(now, own_low)?, loss)? >= repair_threshold)
                        || (loss <= Decimal::ZERO && now >= own_pre)
                    {
                        repaired += 1;
                    }
                }
                member_count = Some(repaired);
                (
                    price_repair,
                    StateMeasure::measured(ratio(repaired, size)?, size, size),
                )
            } else {
                (
                    StateMeasure::unavailable(
                        MetricStatus::Unknown,
                        observed,
                        size,
                        "repair_path_missing",
                    ),
                    StateMeasure::unavailable(
                        MetricStatus::Unknown,
                        observed,
                        size,
                        "repair_path_missing",
                    ),
                )
            };
            let good = price_repair
                .decimal()?
                .is_some_and(|v| v >= repair_threshold)
                && member_repair
                    .decimal()?
                    .is_some_and(|v| v >= repair_threshold);
            hold = if good { hold + 1 } else { 0 };
            let hold_measure = if !complete {
                StateMeasure::unavailable(MetricStatus::Unknown, 0, size, "repair_path_missing")
            } else {
                StateMeasure::measured(Decimal::from(hold), hold, size)
            };
            metrics.insert(PriceRepair, price_repair);
            metrics.insert(MemberRepair, member_repair);
            metrics.insert(RepairHold, hold_measure);
            let core = input
                .pool
                .iter()
                .enumerate()
                .filter(|(_, m)| m.core)
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            let resilience = if core.is_empty() {
                StateMeasure::unavailable(MetricStatus::NotApplicable, 0, 0, "no_prior_core")
            } else if !complete
                || member_count.is_none()
                || core.iter().any(|i| {
                    input.pool[*i]
                        .core_valid_until
                        .is_some_and(|end| end <= day.as_of)
                })
            {
                StateMeasure::unavailable(
                    MetricStatus::Unknown,
                    0,
                    core.len(),
                    "core_price_path_missing",
                )
            } else {
                let core_changes = core
                    .iter()
                    .map(|i| {
                        n::difference(
                            n::divide(
                                paths[t][*i].expect("complete"),
                                paths[start - 1][*i].expect("complete"),
                            )?,
                            Decimal::ONE,
                        )
                    })
                    .collect::<Result<Vec<_>>>()?;
                let group_change = n::difference(
                    n::divide(
                        value.expect("complete"),
                        portfolios[start - 1].expect("complete"),
                    )?,
                    Decimal::ONE,
                )?;
                StateMeasure::measured(
                    n::difference(n::mean(&core_changes)?, group_change)?,
                    core.len(),
                    core.len(),
                )
            };
            metrics.insert(CoreResilience, resilience);
        } else {
            let shock_known = t > 0 && metrics[&AbnormalReturn].status == MetricStatus::Observed;
            metrics.insert(
                Shock,
                flag(
                    if shock_known { Some(false) } else { None },
                    "shock_history_unavailable",
                ),
            );
            for m in [PriceRepair, MemberRepair, CoreResilience, RepairHold] {
                metrics.insert(
                    m,
                    StateMeasure::unavailable(
                        if shock_known {
                            MetricStatus::NotApplicable
                        } else {
                            MetricStatus::Unknown
                        },
                        0,
                        size,
                        "no_observed_shock",
                    ),
                );
            }
        }
        let mut activity_distribution = activities.iter().flatten().copied().collect::<Vec<_>>();
        activity_distribution.sort();
        output.push(StateFeatureFrame {
            session_date: day.session_date,
            as_of: day.as_of,
            metrics,
            activity_distribution: activity_distribution.into_iter().map(n::store).collect(),
            diffusion: Diffusion {
                frozen_denominator: size,
                active_count,
                missing_count: missing,
                continuously_active_count: active_all.iter().filter(|v| **v).count(),
                continuity_known,
                discovery_complete: day.discovery_complete,
                confirmation_complete: day.confirmation_complete,
                discovered_count: day.discovery.len(),
                confirmed_count: confirmed.len(),
                new_confirmed_count: new_count,
                confirmed_in_discovery_count: day
                    .discovery
                    .iter()
                    .filter(|c| confirmed.contains(c.as_str()))
                    .count(),
            },
            price_coordinate: "source_raw_close_times_adj_factor_not_total_return".into(),
            portfolio_value: portfolio,
            shock_date: shock.map(|i| input.days[i].session_date),
            shock_pre_value: shock_pre,
            shock_low_value: shock_low,
        });
    }
    Ok(output)
}

#[cfg(test)]
#[path = "state_feature_tests.rs"]
mod tests;
