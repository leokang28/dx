//! Endpoint and common-close path outcomes retain distinct missing-data qualifications.
use super::{
    error::Result,
    outcome_clock::{OutcomeCensoring, OutcomeClockStatus, OutcomeWindowClock, outcome_clocks},
    outcome_inputs::OutcomeInputs,
    outcome_measure::OutcomeMeasure,
    outcome_path::{factor_path, path_statistics},
    outcome_plan::session_close,
    outcome_rules::OutcomeRules,
    outcome_valuation::{EvidenceStamp, QualifiedFactor, ValuedOutcomes, value_inputs},
    state_numeric as n,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomePathMeasures {
    pub endpoint_return: OutcomeMeasure,
    pub close_mfe: OutcomeMeasure,
    pub close_mae: OutcomeMeasure,
    pub close_max_drawdown: OutcomeMeasure,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomePriceFrame {
    pub session_date: NaiveDate,
    pub total_return_factor: OutcomeMeasure,
    pub analysis_price_factor: OutcomeMeasure,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeWindowReturns {
    pub clock: OutcomeWindowClock,
    pub total_return: OutcomePathMeasures,
    /// Raw close times source adjustment factor; never an executable total return.
    pub analysis_price: OutcomePathMeasures,
    pub benchmark_return: OutcomeMeasure,
    pub excess_return: OutcomeMeasure,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeReturns {
    pub frames: Vec<OutcomePriceFrame>,
    pub windows: Vec<OutcomeWindowReturns>,
}

fn combined<'a>(values: impl IntoIterator<Item = &'a QualifiedFactor>) -> Option<EvidenceStamp> {
    let mut values = values.into_iter();
    let mut stamp = values.next()?.stamp.clone();
    for value in values {
        stamp.merge(&value.stamp);
    }
    Some(stamp)
}
pub(crate) fn measure(
    value: Option<Decimal>,
    stamp: Option<EvidenceStamp>,
    count: usize,
    denominator: usize,
    clock: &OutcomeWindowClock,
    reason: &str,
) -> Result<OutcomeMeasure> {
    let mut result = if let (Some(value), Some(stamp), Some(end)) = (value, stamp, clock.window_end)
        && clock.status == OutcomeClockStatus::Ended
    {
        let mut result = OutcomeMeasure::observed(
            value,
            end.max(stamp.available_at),
            count,
            denominator,
            clock,
        )?;
        result.required_evidence_available_at = Some(stamp.available_at);
        result.latest_received_at = Some(stamp.received_at);
        result.time_limitations = stamp.limitations.into_iter().collect();
        result
    } else {
        OutcomeMeasure::missing(clock, count, denominator, reason)
    };
    if !result
        .time_limitations
        .iter()
        .any(|s| s == "exploratory_not_research_eligible")
    {
        result
            .time_limitations
            .push("exploratory_not_research_eligible".into());
    }
    result.validate(clock)?;
    Ok(result)
}
fn measures(
    rows: &[Vec<Option<QualifiedFactor>>],
    end: Option<usize>,
    clock: &OutcomeWindowClock,
    n: usize,
    rules: &OutcomeRules,
    reason: &str,
) -> Result<OutcomePathMeasures> {
    let Some(end) = end else {
        let missing = measure(None, None, 0, n, clock, reason)?;
        return Ok(OutcomePathMeasures {
            endpoint_return: missing.clone(),
            close_mfe: missing.clone(),
            close_mae: missing.clone(),
            close_max_drawdown: missing,
        });
    };
    let numbers = rows[..=end]
        .iter()
        .map(|row| row.iter().map(|v| v.as_ref().map(|v| v.value)).collect())
        .collect::<Vec<_>>();
    let path = factor_path(&numbers, rules.maximum_members)?;
    let stats = path_statistics(&path, end)?;
    let endpoint_stamp = combined(rows[end].iter().flatten());
    let endpoint_count = path.points()[end].sample_count;
    let path_stamp = combined(rows[..=end].iter().flat_map(|row| row.iter().flatten()));
    let path_count = (0..n)
        .filter(|i| rows[..=end].iter().all(|row| row[*i].is_some()))
        .count();
    Ok(OutcomePathMeasures {
        endpoint_return: measure(
            stats.endpoint_return,
            endpoint_stamp,
            endpoint_count,
            n,
            clock,
            reason,
        )?,
        close_mfe: measure(
            stats.close_mfe,
            path_stamp.clone(),
            path_count,
            n,
            clock,
            reason,
        )?,
        close_mae: measure(
            stats.close_mae,
            path_stamp.clone(),
            path_count,
            n,
            clock,
            reason,
        )?,
        close_max_drawdown: measure(
            stats.close_max_drawdown,
            path_stamp,
            path_count,
            n,
            clock,
            reason,
        )?,
    })
}
fn aggregate(
    valued: &ValuedOutcomes,
    input: &OutcomeInputs,
    rules: &OutcomeRules,
) -> Result<OutcomeReturns> {
    let n = input.plan.weights.len();
    let mut windows = Vec::with_capacity(rules.horizons.len());
    for clock in outcome_clocks(&input.plan, rules, input.evaluation_as_of)? {
        let end = input
            .plan
            .windows
            .iter()
            .find(|w| w.horizon == clock.horizon)
            .and_then(|w| w.end_date)
            .and_then(|date| valued.dates.binary_search(&date).ok());
        let total_return = measures(
            &valued.total_return,
            end,
            &clock,
            n,
            rules,
            "corporate_action_or_valuation_evidence_incomplete",
        )?;
        let analysis_price = measures(
            &valued.analysis_price,
            end,
            &clock,
            n,
            rules,
            "analysis_coordinate_price_incomplete",
        )?;
        let benchmark = end.and_then(|end| valued.benchmark[end].as_ref());
        let benchmark_value = benchmark
            .map(|value| n::difference(value.value, Decimal::ONE))
            .transpose()?;
        let benchmark_return = measure(
            benchmark_value,
            benchmark.map(|v| v.stamp.clone()),
            usize::from(benchmark.is_some()),
            1,
            &clock,
            "same_window_index_benchmark_missing",
        )?;
        let excess = total_return
            .endpoint_return
            .value
            .as_deref()
            .map(n::number)
            .transpose()?
            .zip(benchmark_value)
            .map(|(portfolio, benchmark)| n::difference(portfolio, benchmark))
            .transpose()?;
        let mut excess_stamp =
            end.and_then(|end| combined(valued.total_return[end].iter().flatten()));
        if let (Some(stamp), Some(benchmark)) = (&mut excess_stamp, benchmark) {
            stamp.merge(&benchmark.stamp);
        }
        let excess_count = if benchmark.is_some() {
            total_return.endpoint_return.sample_count
        } else {
            0
        };
        let excess_return = measure(
            excess,
            excess_stamp,
            excess_count,
            n,
            &clock,
            "portfolio_or_same_window_index_benchmark_missing",
        )?;
        windows.push(OutcomeWindowReturns {
            clock,
            total_return,
            analysis_price,
            benchmark_return,
            excess_return,
        });
    }
    let mut frames = Vec::with_capacity(valued.dates.len());
    for (d, date) in valued.dates.iter().enumerate() {
        let end = session_close(*date)?;
        let ended = end <= input.evaluation_as_of;
        let clock = OutcomeWindowClock {
            horizon: d,
            evaluation_as_of: input.evaluation_as_of,
            planned_anchor_at: input.plan.anchor.planned_close_at,
            window_end: Some(end),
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
            reasons: vec![],
        };
        let factor = |rows: &[Vec<Option<QualifiedFactor>>], reason: &str| {
            let values = rows[d]
                .iter()
                .flatten()
                .map(|v| v.value)
                .collect::<Vec<_>>();
            let value = if n > 0 && values.len() == n {
                Some(n::mean(&values)?)
            } else {
                None
            };
            measure(
                value,
                combined(rows[d].iter().flatten()),
                values.len(),
                n,
                &clock,
                reason,
            )
        };
        frames.push(OutcomePriceFrame {
            session_date: *date,
            total_return_factor: factor(
                &valued.total_return,
                "corporate_action_or_valuation_evidence_incomplete",
            )?,
            analysis_price_factor: factor(
                &valued.analysis_price,
                "analysis_coordinate_price_incomplete",
            )?,
        });
    }
    Ok(OutcomeReturns { frames, windows })
}
pub fn calculate_returns(
    input: &OutcomeInputs,
    rules: &OutcomeRules,
    check: &mut impl FnMut() -> Result<()>,
) -> Result<OutcomeReturns> {
    let valued = value_inputs(input, rules, check)?;
    let result = aggregate(&valued, input, rules)?;
    check()?;
    Ok(result)
}
