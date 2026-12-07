//! Independent total-return and analysis-coordinate paths, with per-value time evidence.
use super::{
    error::Result,
    outcome_holdings::{HoldingAction, HoldingValuation, OutcomeHolding},
    outcome_inputs::{
        OutcomeDailyInput, OutcomeEvidence, OutcomeInputs, OutcomeSecurityInput,
        OutcomeSpecialValuation,
    },
    outcome_plan::session_close,
    outcome_rules::OutcomeRules,
    state_numeric as n,
    time::Mode,
};
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
pub(crate) struct EvidenceStamp {
    pub available_at: DateTime<Utc>,
    pub received_at: DateTime<Utc>,
    pub limitations: BTreeSet<String>,
}
impl EvidenceStamp {
    pub fn visible(e: &OutcomeEvidence, mode: Mode, as_of: DateTime<Utc>) -> Result<Option<Self>> {
        let availability = e.available(mode)?;
        Ok(availability
            .at
            .filter(|at| *at <= as_of)
            .map(|available_at| Self {
                available_at,
                received_at: e.times.ingested_at,
                limitations: availability.reasons.into_iter().collect(),
            }))
    }
    pub fn merge(&mut self, other: &Self) {
        self.available_at = self.available_at.max(other.available_at);
        self.received_at = self.received_at.max(other.received_at);
        self.limitations.extend(other.limitations.iter().cloned());
    }
}
#[derive(Clone, Debug)]
pub(crate) struct QualifiedFactor {
    pub value: Decimal,
    pub stamp: EvidenceStamp,
}
pub(crate) struct ValuedOutcomes {
    pub dates: Vec<NaiveDate>,
    pub total_return: Vec<Vec<Option<QualifiedFactor>>>,
    pub analysis_price: Vec<Vec<Option<QualifiedFactor>>>,
    pub benchmark: Vec<Option<QualifiedFactor>>,
}
fn observation<'a>(
    day: Option<&'a OutcomeDailyInput>,
    security: &str,
) -> Option<&'a OutcomeSecurityInput> {
    day.and_then(|day| {
        day.observations
            .binary_search_by(|r| r.security_id.as_str().cmp(security))
            .ok()
            .map(|i| &day.observations[i])
    })
}
fn qualified_quote(
    row: Option<&OutcomeSecurityInput>,
    input: &OutcomeInputs,
) -> Result<Option<(Decimal, Option<Decimal>, EvidenceStamp)>> {
    let Some(quote) = row.and_then(|r| r.quote.as_ref()) else {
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
    let raw = n::number(&quote.raw_close)?;
    let analysis = quote
        .adj_factor
        .as_deref()
        .map(n::number)
        .transpose()?
        .map(|factor| n::product(raw, factor))
        .transpose()?;
    Ok(Some((raw, analysis, stamp)))
}

pub(crate) fn value_inputs(
    input: &OutcomeInputs,
    rules: &OutcomeRules,
    check: &mut impl FnMut() -> Result<()>,
) -> Result<ValuedOutcomes> {
    input.validate(rules)?;
    let dates = input.path_dates(rules)?;
    let n = input.plan.weights.len();
    let mut result = ValuedOutcomes {
        total_return: vec![vec![None; n]; dates.len()],
        analysis_price: vec![vec![None; n]; dates.len()],
        benchmark: vec![None; dates.len()],
        dates,
    };
    let days = result
        .dates
        .iter()
        .map(|date| {
            input
                .days
                .binary_search_by_key(date, |d| d.session_date)
                .ok()
                .map(|i| &input.days[i])
        })
        .collect::<Vec<_>>();
    if days.is_empty() {
        return Ok(result);
    }
    for (security_index, weight) in input.plan.weights.iter().enumerate() {
        if security_index % 128 == 0 {
            check()?;
        }
        let Some((anchor_raw, anchor_analysis, anchor_stamp)) =
            qualified_quote(observation(days[0], &weight.security_id), input)?
        else {
            continue;
        };
        let mut holding = OutcomeHolding::new(anchor_raw)?;
        let mut ledger_stamp = anchor_stamp.clone();
        result.total_return[0][security_index] = Some(QualifiedFactor {
            value: Decimal::ONE,
            stamp: anchor_stamp.clone(),
        });
        if anchor_analysis.is_some() {
            result.analysis_price[0][security_index] = Some(QualifiedFactor {
                value: Decimal::ONE,
                stamp: anchor_stamp.clone(),
            });
        }
        for (d, day) in days.iter().enumerate().skip(1) {
            if session_close(result.dates[d])? > input.evaluation_as_of {
                break;
            }
            let row = observation(*day, &weight.security_id);
            let quote = qualified_quote(row, input)?;
            if let (Some(anchor), Some((_, Some(current), stamp))) = (anchor_analysis, &quote) {
                let mut proof = anchor_stamp.clone();
                proof.merge(stamp);
                result.analysis_price[d][security_index] = Some(QualifiedFactor {
                    value: n::divide(*current, anchor)?,
                    stamp: proof,
                });
            }
            let mut valuation = HoldingValuation::Missing;
            let mut valuation_stamp = None;
            if let Some((raw, _, stamp)) = quote {
                valuation = HoldingValuation::Traded(raw);
                valuation_stamp = Some(stamp);
            } else if let Some(special) = row.and_then(|r| r.special.as_ref())
                && let Some(stamp) = EvidenceStamp::visible(
                    special.evidence(),
                    input.plan.candidate.mode,
                    input.evaluation_as_of,
                )?
            {
                valuation = match special {
                    OutcomeSpecialValuation::SuspendedMarked { raw_mark, .. } => {
                        HoldingValuation::SuspendedMarked(n::number(raw_mark)?)
                    }
                    OutcomeSpecialValuation::CashSettled {
                        cash_per_current_share,
                        ..
                    } => HoldingValuation::CashSettled(n::number(cash_per_current_share)?),
                };
                valuation_stamp = Some(stamp);
            }
            let actions = row.and_then(|r| r.actions.as_ref()).filter(|a| a.complete);
            let coverage_stamp = actions
                .map(|actions| {
                    EvidenceStamp::visible(
                        &actions.evidence,
                        input.plan.candidate.mode,
                        input.evaluation_as_of,
                    )
                })
                .transpose()?
                .flatten();
            let factor = if let (Some(actions), Some(stamp)) = (actions, coverage_stamp) {
                ledger_stamp.merge(&stamp);
                // Ordered events are applied before the common-close valuation.
                for event in &actions.events {
                    holding.advance(
                        Some(&HoldingAction {
                            share_multiplier: n::number(&event.share_multiplier)?,
                            cash_per_pre_action_share: n::number(&event.cash_per_pre_action_share)?,
                        }),
                        &HoldingValuation::Missing,
                    )?;
                }
                holding.advance(
                    Some(&HoldingAction {
                        share_multiplier: Decimal::ONE,
                        cash_per_pre_action_share: Decimal::ZERO,
                    }),
                    &valuation,
                )?
            } else {
                holding.advance(None, &valuation)?
            };
            if let Some(value) = factor {
                let mut stamp = ledger_stamp.clone();
                if let Some(valuation_stamp) = &valuation_stamp {
                    stamp.merge(valuation_stamp);
                }
                // Terminal settlement remains part of every later cash valuation.
                if matches!(valuation, HoldingValuation::CashSettled(_)) {
                    ledger_stamp = stamp.clone();
                }
                result.total_return[d][security_index] = Some(QualifiedFactor { value, stamp });
            }
        }
    }
    let anchor_benchmark = days[0].and_then(|day| day.benchmark.as_ref());
    if let Some(anchor) = anchor_benchmark
        && let Some(anchor_stamp) = EvidenceStamp::visible(
            &anchor.evidence,
            input.plan.candidate.mode,
            input.evaluation_as_of,
        )?
    {
        let anchor_level = n::number(&anchor.total_return_level)?;
        for (d, day) in days.iter().enumerate() {
            if let Some(point) = day.and_then(|day| day.benchmark.as_ref())
                && let Some(stamp) = EvidenceStamp::visible(
                    &point.evidence,
                    input.plan.candidate.mode,
                    input.evaluation_as_of,
                )?
            {
                let mut proof = anchor_stamp.clone();
                proof.merge(&stamp);
                result.benchmark[d] = Some(QualifiedFactor {
                    value: n::divide(n::number(&point.total_return_level)?, anchor_level)?,
                    stamp: proof,
                });
            }
        }
    }
    check()?;
    Ok(result)
}
