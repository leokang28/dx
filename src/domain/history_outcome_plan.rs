//! Causal outcome schedules and child requests; storage proves the selected rows are sealed.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    history_request::HistoryRunRequest,
    outcome_plan::OutcomePlan,
    outcome_request::{OutcomePreviousRequest, OutcomeRunRequest, OutcomeSourceRequest},
    outcome_version::{OutcomePrevious, OutcomeRevisionKind},
    policy::content_hash,
    time::validate_timestamp,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "history outcome coordinates, frozen plan or predecessor differ",
    )
}

fn validate_plan(
    request: &HistoryRunRequest,
    trigger_day: usize,
    plan: &OutcomePlan,
) -> Result<()> {
    plan.validate(&request.outcome_rules)?;
    let trigger = request
        .sources
        .get(trigger_day)
        .ok_or_else(|| conflict("history_outcome_trigger"))?;
    if plan.candidate.trigger_at != trigger.as_of
        || plan.candidate.session_date
            != trigger
                .as_of
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .date_naive()
        || plan.calendar != request.calendar
    {
        return Err(conflict("history_outcome_plan"));
    }
    Ok(())
}

/// Zero-based range days. The sealed plan, including a delayed anchor or unknown
/// future calendar, determines maturity; the trigger index is never an H0 proxy.
pub fn maturity_days(
    request: &HistoryRunRequest,
    trigger_day: usize,
    plan: &OutcomePlan,
) -> Result<Vec<usize>> {
    request.validate()?;
    validate_plan(request, trigger_day, plan)?;
    let mut days = BTreeSet::from([trigger_day, request.sources.len() - 1]);
    for window in &plan.windows {
        if let Some(end) = window.end_date
            && let Some(day) = request.sources.iter().position(|source| {
                source
                    .as_of
                    .with_timezone(&chrono_tz::Asia::Shanghai)
                    .date_naive()
                    == end
            })
        {
            if day < trigger_day {
                return Err(conflict("history_outcome_schedule"));
            }
            days.insert(day);
        }
    }
    Ok(days.into_iter().collect())
}

/// The application supplies the actual sealed predecessor, never a guessed run id.
pub struct HistoryOutcomePredecessor<'a> {
    pub plan: &'a OutcomePlan,
    pub previous: &'a OutcomePrevious,
}

pub struct HistoryOutcomeSelection<'a> {
    pub parent_id: Uuid,
    pub trigger_day: usize,
    pub day_index: usize,
    pub episode_id: &'a str,
    /// Exactly the resolved range prefix, including days before this trigger.
    pub source_prefix: &'a [OutcomeSourceRequest],
    /// Chosen at the trigger and retained even when it is None.
    pub core_member_run_id: Option<Uuid>,
    pub predecessor: Option<HistoryOutcomePredecessor<'a>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryOutcomeWork {
    pub trigger_day: usize,
    pub day_index: usize,
    pub request: OutcomeRunRequest,
    /// Initial plans do not exist until their child freezes its actual sources.
    pub plan_hash: Option<String>,
    /// Keep both actual result and plan hashes for application/storage binding.
    pub previous: Option<OutcomePrevious>,
}

fn validate_prefix(
    request: &HistoryRunRequest,
    selection: &HistoryOutcomeSelection<'_>,
) -> Result<()> {
    if selection.parent_id.is_nil()
        || !digest(selection.episode_id)
        || selection.trigger_day > selection.day_index
        || selection.day_index >= request.sources.len()
        || selection.source_prefix.len() != selection.day_index + 1
    {
        return Err(conflict("history_outcome_selection"));
    }
    let mut reports = BTreeSet::new();
    let mut episodes = BTreeSet::new();
    for (source, registered) in selection.source_prefix.iter().zip(&request.sources) {
        if source.as_of != registered.as_of
            || source.report_id.is_nil()
            || !reports.insert(source.report_id)
            || source
                .episode_run_id
                .is_none_or(|id| id.is_nil() || !episodes.insert(id))
            || source
                .member_run_id
                .is_some_and(|id| id.is_nil() || !registered.member_run_ids.contains(&id))
            || source.state_run_id.is_some_and(|id| id.is_nil())
        {
            return Err(conflict("history_outcome_sources"));
        }
    }
    if let Some(core) = selection.core_member_run_id
        && (core.is_nil()
            || !(request.prior_member_run_ids.contains(&core)
                || request.sources[..=selection.trigger_day]
                    .iter()
                    .any(|source| source.member_run_ids.contains(&core))))
    {
        return Err(conflict("history_outcome_core"));
    }
    Ok(())
}

/// Plan one initial/completion child without reading future facts or selecting
/// candidates by their mapping, state, price coverage or eventual result.
/// Source branch, member origin, state ownership and sealed status remain the
/// application's responsibility; completion fact retention remains OutcomeVersion's.
pub fn plan_outcome_version(
    request: &HistoryRunRequest,
    selection: HistoryOutcomeSelection<'_>,
) -> Result<HistoryOutcomeWork> {
    request.validate()?;
    validate_prefix(request, &selection)?;
    let trigger = &selection.source_prefix[selection.trigger_day];
    let episode_run_id = trigger
        .episode_run_id
        .ok_or_else(|| conflict("history_outcome_sources"))?;
    let evaluation = request.sources[selection.day_index].as_of;
    let (sources, plan_hash, previous) = match &selection.predecessor {
        None => {
            if selection.day_index != selection.trigger_day {
                return Err(conflict("history_outcome_initial"));
            }
            (vec![trigger.clone()], None, None)
        }
        Some(parent) => {
            let plan = parent.plan;
            let schedule = maturity_days(request, selection.trigger_day, plan)?;
            let position = schedule
                .binary_search(&selection.day_index)
                .ok()
                .filter(|position| *position > 0)
                .ok_or_else(|| conflict("history_outcome_schedule"))?;
            let previous = parent.previous;
            validate_timestamp(previous.evaluation_as_of, "history_outcome_previous_as_of")?;
            validate_timestamp(
                previous.visible_from,
                "history_outcome_previous_visible_from",
            )?;
            if previous.run_id.is_nil()
                || !digest(&previous.result_hash)
                || previous.plan_hash != plan.content_hash
                || previous.evaluation_as_of != request.sources[schedule[position - 1]].as_of
                || previous.visible_from != previous.evaluation_as_of
                || previous.correction_floor.is_some()
                || plan.candidate.episode_id != selection.episode_id
                || plan.candidate.episode_run_id != episode_run_id
                || plan.candidate.report_id != trigger.report_id
                || plan.candidate.core.as_ref().map(|core| core.member_run_id)
                    != selection.core_member_run_id
            {
                return Err(conflict("history_outcome_previous"));
            }
            let path: BTreeSet<_> = plan
                .calendar
                .trading_days()?
                .into_iter()
                .filter(|date| {
                    plan.anchor
                        .session_date
                        .is_some_and(|anchor| *date >= anchor)
                })
                .take(request.outcome_rules.maximum_path_days)
                .collect();
            let sources = selection.source_prefix[selection.trigger_day..]
                .iter()
                .filter(|source| {
                    source.as_of == trigger.as_of
                        || path.contains(
                            &source
                                .as_of
                                .with_timezone(&chrono_tz::Asia::Shanghai)
                                .date_naive(),
                        )
                })
                .cloned()
                .collect::<Vec<_>>();
            if sources.len() > request.outcome_rules.maximum_source_days {
                return Err(DomainError::new(
                    "capacity_exceeded",
                    "history_outcome_sources",
                    "trigger and frozen outcome path exceed the source-day budget",
                ));
            }
            (
                sources,
                Some(plan.content_hash.clone()),
                Some(previous.clone()),
            )
        }
    };
    let key = content_hash(&(
        "history-outcome-work-v1",
        selection.parent_id,
        episode_run_id,
        selection.episode_id,
        trigger.as_of,
        evaluation,
    ))?;
    let child = OutcomeRunRequest {
        intent_key: format!("history-outcome:{key}"),
        episode_run_id,
        episode_id: selection.episode_id.into(),
        trigger_as_of: trigger.as_of,
        core_member_run_id: selection.core_member_run_id,
        sources,
        calendar: request.calendar.clone(),
        evaluation_as_of: evaluation,
        previous: previous.as_ref().map(|prior| OutcomePreviousRequest {
            run_id: prior.run_id,
            kind: OutcomeRevisionKind::Completion,
        }),
        revision_reason: if previous.is_some() {
            "history_scheduled_completion"
        } else {
            "history_trigger_initial"
        }
        .into(),
        rules: request.outcome_rules.clone(),
        retry: request.retry.clone(),
    };
    child.validate()?;
    Ok(HistoryOutcomeWork {
        trigger_day: selection.trigger_day,
        day_index: selection.day_index,
        request: child,
        plan_hash,
        previous,
    })
}

#[cfg(test)]
#[path = "history_outcome_plan_tests.rs"]
mod tests;
