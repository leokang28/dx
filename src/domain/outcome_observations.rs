//! Frozen-pool activity and turnover concentration; these are not portfolio returns.
use super::{
    error::Result,
    outcome_clock::{OutcomeCensoring, OutcomeClockStatus, OutcomeWindowClock},
    outcome_inputs::{OutcomeInputs, OutcomeSecurityInput},
    outcome_measure::OutcomeMeasure,
    outcome_plan::session_close,
    outcome_returns::measure,
    outcome_rules::OutcomeRules,
    outcome_valuation::EvidenceStamp,
    state_inputs::bounded_encoding,
    state_numeric as n,
};
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeObservationFrame {
    pub session_date: NaiveDate,
    pub fixed_denominator: usize,
    pub active_count: usize,
    /// Securities whose activity z-score is not visible, including absent observations.
    pub missing_count: usize,
    /// Known to meet the threshold on every exchange session since the anchor.
    pub continuously_active_count: usize,
    pub continuity_known: bool,
    pub activity_rate: OutcomeMeasure,
    pub mean_residual: OutcomeMeasure,
    /// Sum of the complete frozen pool's turnover, not a per-security average.
    pub liquidity_amount_cny: OutcomeMeasure,
    pub activity_hhi: OutcomeMeasure,
    pub core_member_run_id: Option<Uuid>,
    pub core_source_hash: Option<String>,
    /// None is unknown qualification; Some(0) is an explicitly empty frozen core.
    pub core_denominator: Option<usize>,
    /// Frozen core turnover / all frozen candidate turnover; not price contribution.
    pub core_amount_share: OutcomeMeasure,
    pub core_concentration_change: OutcomeMeasure,
}

struct VisibleObservation {
    amount: Decimal,
    z: Option<Decimal>,
    residual: Option<Decimal>,
    quote_stamp: EvidenceStamp,
    derived_stamp: EvidenceStamp,
}

fn visible(
    row: &OutcomeSecurityInput,
    report_as_of: DateTime<Utc>,
    input: &OutcomeInputs,
) -> Result<Option<VisibleObservation>> {
    let Some(quote) = &row.quote else {
        return Ok(None);
    };
    let Some(stamp) = EvidenceStamp::visible(
        &quote.evidence,
        input.plan.candidate.mode,
        input.evaluation_as_of,
    )?
    else {
        return Ok(None);
    };
    let mut derived_stamp = stamp.clone();
    derived_stamp.available_at = derived_stamp.available_at.max(report_as_of);
    Ok(Some(VisibleObservation {
        amount: n::number(&quote.amount_cny)?,
        z: row
            .derived
            .as_ref()
            .and_then(|value| value.z.as_deref())
            .map(n::number)
            .transpose()?,
        residual: row
            .derived
            .as_ref()
            .and_then(|value| value.residual.as_deref())
            .map(n::number)
            .transpose()?,
        quote_stamp: stamp,
        derived_stamp,
    }))
}

fn merge(target: &mut Option<EvidenceStamp>, value: &EvidenceStamp) {
    if let Some(target) = target {
        target.merge(value);
    } else {
        *target = Some(value.clone());
    }
}

pub fn calculate_observations(
    input: &OutcomeInputs,
    rules: &OutcomeRules,
    check: &mut impl FnMut() -> Result<()>,
) -> Result<Vec<OutcomeObservationFrame>> {
    check()?;
    input.validate(rules)?;
    let dates = input.path_dates(rules)?;
    let denominator = input.plan.weights.len();
    let threshold = n::number(&rules.anomaly_z)?;
    let core = input.plan.candidate.core.as_ref();
    let mut continuity = vec![Some(true); denominator];
    let mut continuity_known = true;
    let mut anchor_visible = vec![false; denominator];
    let mut anchor_core: Option<(Decimal, EvidenceStamp)> = None;
    let mut frames = Vec::with_capacity(dates.len());
    for (index, date) in dates.into_iter().enumerate() {
        check()?;
        let close = session_close(date)?;
        let ended = close <= input.evaluation_as_of;
        let clock = OutcomeWindowClock {
            horizon: index,
            evaluation_as_of: input.evaluation_as_of,
            planned_anchor_at: input.plan.anchor.planned_close_at,
            window_end: Some(close),
            status: if ended {
                OutcomeClockStatus::Ended
            } else {
                OutcomeClockStatus::Pending
            },
            censoring: if ended {
                OutcomeCensoring::None
            } else {
                OutcomeCensoring::RightCensored
            },
            reasons: if ended {
                vec![]
            } else {
                vec!["observation_session_not_finished".into()]
            },
        };
        let day = input
            .days
            .binary_search_by_key(&date, |day| day.session_date)
            .ok()
            .map(|i| &input.days[i])
            .filter(|day| {
                ended
                    && day
                        .report
                        .as_ref()
                        .is_some_and(|report| report.as_of <= input.evaluation_as_of)
            });
        let mut amounts = Vec::new();
        let mut residuals = Vec::new();
        let mut amount_visible = vec![false; denominator];
        let (mut amount_stamp, mut activity_stamp, mut residual_stamp) = (None, None, None);
        let (mut z_count, mut active_count) = (0, 0);
        for (i, weight) in input.plan.weights.iter().enumerate() {
            if i.is_multiple_of(128) {
                check()?;
            }
            let observation = day
                .and_then(|day| {
                    day.observations
                        .binary_search_by(|row| row.security_id.cmp(&weight.security_id))
                        .ok()
                        .map(|i| {
                            (
                                &day.observations[i],
                                day.report.as_ref().expect("filtered report").as_of,
                            )
                        })
                })
                .map(|(row, at)| visible(row, at, input))
                .transpose()?
                .flatten();
            let mut active = None;
            if let Some(observation) = observation {
                amounts.push((observation.amount, weight.core_at_trigger));
                amount_visible[i] = true;
                merge(&mut amount_stamp, &observation.quote_stamp);
                if let Some(z) = observation.z {
                    z_count += 1;
                    active = Some(z >= threshold);
                    active_count += usize::from(z >= threshold);
                    merge(&mut activity_stamp, &observation.derived_stamp);
                }
                if let Some(residual) = observation.residual {
                    residuals.push(residual);
                    merge(&mut residual_stamp, &observation.derived_stamp);
                }
            }
            continuity[i] = match (continuity[i], active) {
                (Some(false), _) | (_, Some(false)) => Some(false),
                (Some(true), Some(true)) => Some(true),
                _ => None,
            };
        }
        let missing_count = denominator - z_count;
        continuity_known &= missing_count == 0;
        let amount_count = amounts.len();
        let total = if denominator > 0 && amount_count == denominator {
            Some(n::sum(amounts.iter().map(|(amount, _)| *amount))?)
        } else {
            None
        };
        let activity = if denominator > 0 && z_count == denominator {
            Some(n::divide(
                Decimal::from(active_count),
                Decimal::from(denominator),
            )?)
        } else {
            None
        };
        let residual = if denominator > 0 && residuals.len() == denominator {
            Some(n::mean(&residuals)?)
        } else {
            None
        };
        let positive_total = total.filter(|amount| *amount > Decimal::ZERO);
        let hhi = positive_total
            .map(|total| {
                // Divide before squaring so large turnover (>30B CNY) never overflows Decimal.
                let squared = amounts
                    .iter()
                    .map(|(amount, _)| {
                        let share = n::divide(*amount, total)?;
                        n::product(share, share)
                    })
                    .collect::<Result<Vec<_>>>()?;
                n::sum(squared)
            })
            .transpose()?;
        let core_value = if let (Some(core), Some(total), Some(stamp)) =
            (core, positive_total, &amount_stamp)
            && !core.securities.is_empty()
        {
            let amount = n::sum(
                amounts
                    .iter()
                    .filter(|(_, is_core)| *is_core)
                    .map(|(amount, _)| *amount),
            )?;
            let mut stamp = stamp.clone();
            stamp.available_at = stamp.available_at.max(core.as_of);
            Some((n::divide(amount, total)?, stamp))
        } else {
            None
        };
        if index == 0 {
            anchor_visible.clone_from(&amount_visible);
            anchor_core = core_value.clone();
        }
        let core_measure_denominator = match core {
            None => 1,
            Some(core) if core.securities.is_empty() => 0,
            Some(_) => denominator,
        };
        let core_reason = match core {
            None => "frozen_core_evidence_missing",
            Some(core) if core.securities.is_empty() => "frozen_core_empty",
            _ if total == Some(Decimal::ZERO) => "frozen_pool_turnover_zero",
            _ => "frozen_pool_turnover_missing",
        };
        let core_count = if core_measure_denominator > 0
            && core.is_some_and(|core| !core.securities.is_empty())
        {
            amount_count
        } else {
            0
        };
        let change = core_value
            .as_ref()
            .zip(anchor_core.as_ref())
            .map(|((current, stamp), (anchor, anchor_stamp))| {
                let mut stamp = stamp.clone();
                stamp.merge(anchor_stamp);
                Ok::<_, super::error::DomainError>((n::difference(*current, *anchor)?, stamp))
            })
            .transpose()?;
        let change_count = if core_count > 0 {
            anchor_visible
                .iter()
                .zip(&amount_visible)
                .filter(|(a, b)| **a && **b)
                .count()
        } else {
            0
        };
        frames.push(OutcomeObservationFrame {
            session_date: date,
            fixed_denominator: denominator,
            active_count,
            missing_count,
            continuously_active_count: continuity
                .iter()
                .filter(|active| **active == Some(true))
                .count(),
            continuity_known,
            activity_rate: measure(
                activity,
                activity_stamp,
                z_count,
                denominator,
                &clock,
                "frozen_pool_activity_missing",
            )?,
            mean_residual: measure(
                residual,
                residual_stamp,
                residuals.len(),
                denominator,
                &clock,
                "frozen_pool_residual_missing",
            )?,
            liquidity_amount_cny: measure(
                total,
                amount_stamp.clone(),
                amount_count,
                denominator,
                &clock,
                "frozen_pool_turnover_missing",
            )?,
            activity_hhi: measure(
                hhi,
                amount_stamp,
                amount_count,
                denominator,
                &clock,
                if total == Some(Decimal::ZERO) {
                    "frozen_pool_turnover_zero"
                } else {
                    "frozen_pool_turnover_missing"
                },
            )?,
            core_member_run_id: core.map(|core| core.member_run_id),
            core_source_hash: core.map(|core| core.source_hash.clone()),
            core_denominator: core.map(|core| core.securities.len()),
            core_amount_share: measure(
                core_value.as_ref().map(|(value, _)| *value),
                core_value.map(|(_, stamp)| stamp),
                core_count,
                core_measure_denominator,
                &clock,
                core_reason,
            )?,
            core_concentration_change: measure(
                change.as_ref().map(|(value, _)| *value),
                change.map(|(_, stamp)| stamp),
                change_count,
                core_measure_denominator,
                &clock,
                if core.is_none_or(|core| core.securities.is_empty()) {
                    core_reason
                } else {
                    "core_turnover_change_requires_anchor_and_current"
                },
            )?,
        });
    }
    check()?;
    bounded_encoding(&frames, rules.maximum_output_bytes)?;
    Ok(frames)
}

#[cfg(test)]
#[path = "outcome_observation_tests.rs"]
mod tests;
