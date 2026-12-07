//! Exact labels from the selected immutable version, never from a later query.
use super::{
    error::{DomainError, Result},
    outcome_clock::{OutcomeClockStatus, OutcomeWindowClock, outcome_clocks},
    outcome_measure::{OutcomeMeasure, OutcomeStatus},
    outcome_plan::session_close,
    outcome_result::OutcomeResult,
    outcome_rules::OutcomeRules,
    policy::content_hash,
    research_label_versions::{ResearchLabelSelection, ResearchOutcomeVersion},
    research_request::{
        FrozenPoolMetric, ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget,
    },
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    state_numeric as number,
};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "selected research label differs from its frozen evidence",
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResearchLabelValue {
    Continuous { value: String },
    Binary { measurement: String, positive: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchLabel {
    pub selection: ResearchLabelSelection,
    pub target: ResearchTarget,
    pub actual_label_end: Option<DateTime<Utc>>,
    pub status: Option<OutcomeStatus>,
    pub value: Option<ResearchLabelValue>,
    /// Unknown for continuity when aggregate frames cannot identify every member's path.
    pub sample_count: Option<usize>,
    pub denominator: Option<usize>,
    pub required_evidence_available_at: Option<DateTime<Utc>>,
    pub outcome_available_at: Option<DateTime<Utc>>,
    pub latest_received_at: Option<DateTime<Utc>>,
    pub temporal_eligible: bool,
    pub research_eligible: bool,
    pub reasons: Vec<String>,
    pub content_hash: String,
}
impl ResearchLabel {
    pub fn fingerprint(&self) -> Result<String> {
        bounded_encoding(self, ResearchRules::baseline().maximum_sample_bytes)?;
        let mut value = self.clone();
        value.content_hash.clear();
        content_hash(&("research-label-v1", &value))
    }
}

struct TargetMeasure {
    measure: OutcomeMeasure,
    sample_count_known: bool,
}

fn pool_measure(
    result: &OutcomeResult,
    metric: FrozenPoolMetric,
    clock: &OutcomeWindowClock,
) -> Result<TargetMeasure> {
    let denominator = result.plan.weights.len();
    let Some(end) = clock.window_end else {
        return Ok(TargetMeasure {
            measure: OutcomeMeasure::missing(
                clock,
                0,
                denominator,
                "frozen_pool_window_calendar_pending",
            ),
            sample_count_known: false,
        });
    };
    let end_date = end.with_timezone(&chrono_tz::Asia::Shanghai).date_naive();
    let frame = result
        .observations
        .iter()
        .find(|frame| frame.session_date == end_date)
        .ok_or_else(|| conflict("research_observation_endpoint"))?;
    if result
        .observations
        .windows(2)
        .any(|pair| pair[0].session_date >= pair[1].session_date)
        || frame.fixed_denominator != denominator
    {
        return Err(conflict("research_observation_inventory"));
    }
    if metric != FrozenPoolMetric::ContinuousActiveRate {
        let measure = match metric {
            FrozenPoolMetric::ActivityRate => &frame.activity_rate,
            FrozenPoolMetric::MeanResidual => &frame.mean_residual,
            FrozenPoolMetric::ContinuousActiveRate => unreachable!(),
        };
        measure.validate(clock)?;
        if measure.denominator != denominator {
            return Err(conflict("research_observation_denominator"));
        }
        return Ok(TargetMeasure {
            measure: measure.clone(),
            sample_count_known: true,
        });
    }
    let anchor = result
        .plan
        .anchor
        .session_date
        .ok_or_else(|| conflict("research_observation_anchor"))?;
    let dates = result
        .plan
        .calendar
        .trading_days()?
        .into_iter()
        .filter(|date| *date >= anchor && *date <= end_date)
        .collect::<Vec<_>>();
    let frames = result
        .observations
        .iter()
        .filter(|frame| frame.session_date >= anchor && frame.session_date <= end_date)
        .collect::<Vec<_>>();
    if dates.is_empty() || frames.len() != dates.len() {
        return Err(conflict("research_continuity_inventory"));
    }
    let mut complete = true;
    let mut required = None;
    let mut available = None;
    let mut received = None;
    let mut limitations = Vec::new();
    let mut minimum_active = denominator;
    for (date, frame) in dates.iter().zip(&frames) {
        if *date != frame.session_date
            || frame.fixed_denominator != denominator
            || frame.active_count > denominator
            || frame.missing_count > denominator
            || frame.active_count > denominator - frame.missing_count
            || frame.continuously_active_count > frame.active_count
        {
            return Err(conflict("research_continuity_counts"));
        }
        let close = session_close(*date)?;
        let frame_clock = OutcomeWindowClock {
            window_end: Some(close),
            status: if close <= result.evaluation_as_of {
                OutcomeClockStatus::Ended
            } else {
                OutcomeClockStatus::Pending
            },
            ..clock.clone()
        };
        frame.activity_rate.validate(&frame_clock)?;
        if frame.activity_rate.denominator != denominator
            || frame.activity_rate.sample_count != denominator - frame.missing_count
        {
            return Err(conflict("research_continuity_denominator"));
        }
        complete &= frame.missing_count == 0;
        if frame.continuity_known != complete {
            return Err(conflict("research_continuity_knowledge"));
        }
        minimum_active = minimum_active.min(frame.active_count);
        if frame.continuously_active_count > minimum_active {
            return Err(conflict("research_continuity_counts"));
        }
        required = required.max(frame.activity_rate.required_evidence_available_at);
        available = available.max(frame.activity_rate.outcome_available_at);
        received = received.max(frame.activity_rate.latest_received_at);
        limitations.extend(frame.activity_rate.time_limitations.iter().cloned());
    }
    let mut measure = if complete && denominator > 0 && clock.status == OutcomeClockStatus::Ended {
        let available = available.ok_or_else(|| conflict("research_continuity_available"))?;
        let value = number::divide(
            Decimal::from(frame.continuously_active_count),
            Decimal::from(denominator),
        )?;
        let mut measure =
            OutcomeMeasure::observed(value, end.max(available), denominator, denominator, clock)?;
        measure.required_evidence_available_at = required;
        measure.latest_received_at = received;
        measure
    } else {
        // No exact count of individually complete paths is recoverable from the
        // aggregate frames. The public sample_count below is explicitly null.
        OutcomeMeasure::missing(clock, 0, denominator, "frozen_pool_continuity_incomplete")
    };
    limitations.sort();
    limitations.dedup();
    measure.time_limitations = limitations;
    measure.validate(clock)?;
    Ok(TargetMeasure {
        measure,
        sample_count_known: complete,
    })
}

pub fn project_label(
    selection: &ResearchLabelSelection,
    result: Option<&OutcomeResult>,
    target: &ResearchTarget,
) -> Result<ResearchLabel> {
    selection.validate()?;
    target.validate()?;
    let mut target = target.clone();
    if let ResearchResponse::Binary { threshold, .. } = &mut target.response {
        *threshold = number::number(threshold)?.normalize().to_string();
    }
    let mut label = ResearchLabel {
        selection: selection.clone(),
        target,
        actual_label_end: None,
        status: None,
        value: None,
        sample_count: None,
        denominator: None,
        required_evidence_available_at: None,
        outcome_available_at: None,
        latest_received_at: None,
        temporal_eligible: false,
        research_eligible: false,
        reasons: vec!["exploratory_not_research_eligible".into()],
        content_hash: String::new(),
    };
    match (&selection.selected, result) {
        (None, None) => label.reasons.push(
            match selection.absence {
                Some(super::research_label_versions::ResearchVersionAbsence::NoFrozenVersions) => {
                    "no_frozen_outcome_versions"
                }
                _ => "no_outcome_version_visible_at_partition_cutoff",
            }
            .into(),
        ),
        (Some(selected), Some(result)) => {
            if ResearchOutcomeVersion::from_result(selected.run_id, result)? != *selected {
                return Err(conflict("research_selected_result"));
            }
            let clocks = outcome_clocks(
                &result.plan,
                &OutcomeRules::baseline(),
                result.evaluation_as_of,
            )?;
            if result.returns.windows.len() != clocks.len()
                || result
                    .returns
                    .windows
                    .iter()
                    .zip(&clocks)
                    .any(|(window, clock)| window.clock != *clock)
            {
                return Err(conflict("research_label_clocks"));
            }
            let window = result
                .returns
                .windows
                .iter()
                .find(|window| window.clock.horizon == label.target.horizon)
                .ok_or_else(|| conflict("research_label_horizon"))?;
            let projected = match label.target.metric {
                ResearchMetric::Outcome { target } => {
                    let measure = target.measure(window);
                    measure.validate(&window.clock)?;
                    TargetMeasure {
                        measure: measure.clone(),
                        sample_count_known: true,
                    }
                }
                ResearchMetric::FrozenPool { metric } => {
                    pool_measure(result, metric, &window.clock)?
                }
            };
            let measure = projected.measure;
            label.actual_label_end = window.clock.window_end;
            label.status = Some(measure.status);
            label.sample_count = projected.sample_count_known.then_some(measure.sample_count);
            label.denominator = Some(measure.denominator);
            label.required_evidence_available_at = measure.required_evidence_available_at;
            label.outcome_available_at = measure.outcome_available_at;
            label.latest_received_at = measure.latest_received_at;
            label.reasons.extend(measure.reasons);
            label.reasons.extend(measure.time_limitations);
            label.temporal_eligible = measure.status == OutcomeStatus::Observed
                && label
                    .actual_label_end
                    .is_some_and(|end| end <= selection.label_read_as_of)
                && label
                    .required_evidence_available_at
                    .is_some_and(|at| at <= selection.label_read_as_of)
                && label
                    .outcome_available_at
                    .is_some_and(|at| at <= selection.label_read_as_of);
            if label.temporal_eligible {
                let measurement = measure
                    .value
                    .ok_or_else(|| conflict("research_observed_value"))?;
                let value = number::number(&measurement)?;
                label.value = Some(match &label.target.response {
                    ResearchResponse::Continuous {} => {
                        ResearchLabelValue::Continuous { value: measurement }
                    }
                    ResearchResponse::Binary {
                        comparison,
                        threshold,
                    } => {
                        let threshold = number::number(threshold)?;
                        let positive = match comparison {
                            ResearchComparison::Gt => value > threshold,
                            ResearchComparison::Ge => value >= threshold,
                            ResearchComparison::Lt => value < threshold,
                            ResearchComparison::Le => value <= threshold,
                        };
                        ResearchLabelValue::Binary {
                            measurement,
                            positive,
                        }
                    }
                });
            } else {
                label
                    .reasons
                    .push("mature_visible_numeric_label_required".into());
            }
        }
        _ => return Err(conflict("research_selected_result_missing_or_unrequested")),
    }
    label.reasons.sort();
    label.reasons.dedup();
    bounded_encoding(&label, ResearchRules::baseline().maximum_sample_bytes)?;
    label.content_hash = label.fingerprint()?;
    Ok(label)
}
