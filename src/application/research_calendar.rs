//! Original calendar bodies and the explicit interval needed by the registered research.
use super::{
    error::Result,
    history_inputs::{HistoryDaySource, merge_calendar},
    research_outcomes::ResearchOutcomeInventory,
};
use crate::domain::{
    error::DomainError,
    market_rules::CalendarSnapshot,
    policy::content_hash,
    research_partitions::ResearchStage,
    research_request::ResearchRunRequest,
    state_inputs::{bounded_encoding, conflict},
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchOutcomeCalendarSource {
    pub run_id: Uuid,
    pub result_hash: String,
    pub calendar_hash: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchOutcomeCalendars {
    /// Only selected results contribute additional calendars. No latest-result lookup.
    pub sources: Vec<ResearchOutcomeCalendarSource>,
    pub calendars: BTreeMap<String, CalendarSnapshot>,
}

fn missing(field: &str) -> DomainError {
    DomainError::new(
        "capability_missing",
        field,
        "original calendars do not cover the required research interval",
    )
}

impl ResearchOutcomeCalendars {
    pub fn validate(
        &self,
        outcomes: &ResearchOutcomeInventory,
        request: &ResearchRunRequest,
    ) -> Result<()> {
        bounded_encoding(self, request.rules.maximum_frozen_bytes)?;
        let expected: BTreeMap<_, _> = outcomes
            .labels
            .iter()
            .filter_map(|l| l.label.as_ref()?.selection.selected.as_ref())
            .map(|v| (v.run_id, v.result_hash.as_str()))
            .collect();
        if self.sources.len() != expected.len()
            || self.sources.windows(2).any(|p| p[0].run_id >= p[1].run_id)
            || self.calendars.len() > self.sources.len()
        {
            return Err(conflict("research_outcome_calendars").into());
        }
        let mut used = BTreeSet::new();
        for source in &self.sources {
            let calendar = self
                .calendars
                .get(&source.calendar_hash)
                .ok_or_else(|| conflict("research_outcome_calendar_body"))?;
            calendar.validate()?;
            if expected.get(&source.run_id).copied() != Some(source.result_hash.as_str())
                || content_hash(calendar)? != source.calendar_hash
            {
                return Err(conflict("research_outcome_calendar_binding").into());
            }
            used.insert(&source.calendar_hash);
        }
        if used.len() != self.calendars.len() {
            return Err(conflict("research_outcome_calendar_extra").into());
        }
        Ok(())
    }
}

/// Preserve source calendars separately; crop only the derived calendar, never fill gaps.
/// Its first date is the first selected trigger (or an earlier explicit embargo boundary),
/// providing a stable, request-bound anchor for time blocks.
pub fn research_calendar(
    days: &[HistoryDaySource],
    outcomes: &ResearchOutcomeInventory,
    additional: &ResearchOutcomeCalendars,
    request: &ResearchRunRequest,
) -> Result<CalendarSnapshot> {
    additional.validate(outcomes, request)?;
    let first = days
        .first()
        .ok_or_else(|| missing("research_calendar_empty"))?;
    let mut from = first.session_date;
    let mut last = days.last().unwrap().session_date;
    let mut known = BTreeMap::<NaiveDate, bool>::new();
    let mut observed_at = first.calendar.observed_at;
    for calendar in days
        .iter()
        .map(|d| &d.calendar)
        .chain(additional.calendars.values())
    {
        merge_calendar(&mut known, &first.calendar.source, calendar)?;
        observed_at = observed_at.max(calendar.observed_at);
    }
    for label in &outcomes.labels {
        if let Some(end) = label.label.as_ref().and_then(|l| l.actual_label_end) {
            last = last.max(end.with_timezone(&chrono_tz::Asia::Shanghai).date_naive());
        }
    }
    if request.isolation.embargo_sessions > 0 {
        for stage in ResearchStage::ALL {
            let start = request
                .partitions
                .partition(stage)
                .start
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .date_naive();
            from = from.min(start);
            let end = known
                .range(start..)
                .filter_map(|(date, open)| open.then_some(*date))
                .nth(request.isolation.embargo_sessions - 1)
                .ok_or_else(|| missing("research_embargo_calendar"))?;
            last = last.max(end);
        }
    }
    let to = last
        .succ_opt()
        .ok_or_else(|| missing("research_calendar_range"))?;
    if (to - from).num_days() > 400 {
        return Err(DomainError::new(
            "capacity_exceeded",
            "research_calendar_range",
            "required continuous research interval exceeds the registered calendar bound",
        )
        .into());
    }
    let selected: BTreeMap<_, _> = known.range(from..to).map(|(d, o)| (*d, *o)).collect();
    if selected.len() != (to - from).num_days() as usize {
        return Err(missing("research_calendar_gap").into());
    }
    if days
        .iter()
        .any(|d| selected.get(&d.session_date) != Some(&true))
    {
        return Err(missing("research_trigger_calendar").into());
    }
    let result = CalendarSnapshot {
        version: "m4-research-calendar-v1".into(),
        source: first.calendar.source.clone(),
        observed_at,
        from,
        to,
        source_content_hash: content_hash(&selected)?,
        days: selected,
    };
    result.validate()?;
    Ok(result)
}
