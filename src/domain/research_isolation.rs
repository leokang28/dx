//! Information intervals and exchange-session embargo, independent of label values.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    market_rules::CalendarSnapshot,
    policy::content_hash,
    research_labels::ResearchLabel,
    research_partitions::{
        ResearchPartitionAssignment, ResearchPartitionMembership, ResearchStage,
    },
    research_request::{ResearchIsolation, ResearchPartitions},
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    time::validate_timestamp,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "registered trigger, label interval or partition differs",
    )
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchInformationInterval {
    pub sample_id: String,
    pub trigger_at: DateTime<Utc>,
    pub population_member: bool,
    pub label_hash: Option<String>,
    pub label_read_as_of: Option<DateTime<Utc>>,
    pub actual_label_end: Option<DateTime<Utc>>,
    pub temporal_eligible: bool,
}
impl ResearchInformationInterval {
    /// The source adapter separately binds population membership to the full candidate ledger.
    pub fn from_label(
        assignment: &ResearchPartitionAssignment,
        population_member: bool,
        label: Option<&ResearchLabel>,
    ) -> Result<Self> {
        match (&assignment.membership, label) {
            (
                ResearchPartitionMembership::Assigned {
                    label_read_as_of, ..
                },
                Some(label),
            ) => {
                label.selection.validate()?;
                if label.content_hash != label.fingerprint()?
                    || label.selection.coordinate.trigger_at != assignment.trigger.trigger_at
                    || label.selection.label_read_as_of != *label_read_as_of
                {
                    return Err(conflict("research_interval_label"));
                }
            }
            (ResearchPartitionMembership::OutsideRegisteredIntervals {}, None) => {}
            _ => return Err(conflict("research_interval_label_presence")),
        }
        Ok(Self {
            sample_id: assignment.trigger.sample_id.clone(),
            trigger_at: assignment.trigger.trigger_at,
            population_member,
            label_hash: label.map(|l| l.content_hash.clone()),
            label_read_as_of: label.map(|l| l.selection.label_read_as_of),
            actual_label_end: label.and_then(|l| l.actual_label_end),
            temporal_eligible: label.is_some_and(|l| l.temporal_eligible),
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchIsolationReason {
    OutsidePopulation,
    OutsidePartitions,
    UnknownLabelEnd,
    LabelNotTemporal,
    PurgedNextPartition,
    EmbargoSession,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchIsolatedSample {
    pub interval: ResearchInformationInterval,
    pub stage: Option<ResearchStage>,
    pub purged_at: Option<DateTime<Utc>>,
    pub embargo_date: Option<NaiveDate>,
    /// Temporal/policy eligibility for exploratory fitting, not research validity or sample sufficiency.
    pub partition_eligible: bool,
    pub reasons: Vec<ResearchIsolationReason>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchIsolationLedger {
    pub partitions: ResearchPartitions,
    pub policy: ResearchIsolation,
    pub calendar_hash: String,
    pub rule_hash: String,
    pub embargo_dates: BTreeMap<ResearchStage, Vec<NaiveDate>>,
    pub samples: Vec<ResearchIsolatedSample>,
    pub content_hash: String,
}
pub fn isolate_samples(
    partitions: &ResearchPartitions,
    policy: &ResearchIsolation,
    calendar: &CalendarSnapshot,
    intervals: &[ResearchInformationInterval],
    rules: &ResearchRules,
) -> Result<ResearchIsolationLedger> {
    rules.validate()?;
    partitions.validate()?;
    policy.validate(rules)?;
    if intervals.len() > rules.maximum_samples
        || bounded_encoding(&intervals, rules.maximum_frozen_bytes).is_err()
    {
        return Err(DomainError::new(
            "capacity_exceeded",
            "research_isolation_samples",
            "full isolation ledger exceeds registered capacity",
        ));
    }
    let days = calendar.trading_days()?;
    let mut embargo_dates = BTreeMap::new();
    for stage in ResearchStage::ALL {
        let start = partitions
            .partition(stage)
            .start
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        let dates: Vec<_> = days
            .iter()
            .copied()
            .filter(|day| *day >= start)
            .take(policy.embargo_sessions)
            .collect();
        if policy.embargo_sessions > 0
            && (start < calendar.from
                || start >= calendar.to
                || dates.len() != policy.embargo_sessions)
        {
            return Err(DomainError::new(
                "capability_missing",
                "research_embargo_calendar",
                "calendar must cover each boundary and its explicit exchange-session embargo",
            ));
        }
        embargo_dates.insert(stage, dates);
    }
    let mut ids = BTreeSet::new();
    let mut sessions = BTreeSet::new();
    let mut samples = Vec::with_capacity(intervals.len());
    for interval in intervals {
        validate_timestamp(interval.trigger_at, "research_interval_start")?;
        if let Some(end) = interval.actual_label_end {
            validate_timestamp(end, "research_interval_end")?;
            if end < interval.trigger_at {
                return Err(conflict("research_interval_order"));
            }
        }
        if let Some(at) = interval.label_read_as_of {
            validate_timestamp(at, "research_interval_read_as_of")?;
        }
        if !digest(&interval.sample_id) || !ids.insert(&interval.sample_id) {
            return Err(conflict("research_interval_identity"));
        }
        let date = interval
            .trigger_at
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        if calendar.days.get(&date) != Some(&true) {
            return Err(DomainError::new(
                "capability_missing",
                "research_trigger_calendar",
                "registered trigger must have an explicit open exchange date",
            ));
        }
        sessions.insert(date);
        let stage = partitions.stage_at(interval.trigger_at)?;
        if let Some(stage) = stage {
            if interval.label_read_as_of != Some(partitions.partition(stage).label_read_as_of)
                || interval
                    .label_hash
                    .as_ref()
                    .is_none_or(|hash| !digest(hash))
                || (interval.temporal_eligible
                    && interval
                        .actual_label_end
                        .is_none_or(|end| end > partitions.partition(stage).label_read_as_of))
            {
                return Err(conflict("research_interval_partition"));
            }
        } else if interval.label_read_as_of.is_some()
            || interval.label_hash.is_some()
            || interval.actual_label_end.is_some()
            || interval.temporal_eligible
        {
            return Err(conflict("research_outside_interval"));
        }
        let mut reasons = Vec::new();
        if !interval.population_member {
            reasons.push(ResearchIsolationReason::OutsidePopulation);
        }
        let mut purged_at = None;
        let mut embargo_date = None;
        if let Some(stage) = stage {
            if interval.actual_label_end.is_none() {
                reasons.push(ResearchIsolationReason::UnknownLabelEnd);
            }
            if !interval.temporal_eligible {
                reasons.push(ResearchIsolationReason::LabelNotTemporal);
            }
            if let Some(next) = ResearchStage::ALL.into_iter().find(|next| *next > stage) {
                let boundary = partitions.partition(next).start;
                // Information intervals are closed; touching the next stage is already overlap.
                if interval.actual_label_end.is_some_and(|end| end >= boundary) {
                    purged_at = Some(boundary);
                    reasons.push(ResearchIsolationReason::PurgedNextPartition);
                }
            }
            if embargo_dates[&stage].contains(&date) {
                embargo_date = Some(date);
                reasons.push(ResearchIsolationReason::EmbargoSession);
            }
        } else {
            reasons.push(ResearchIsolationReason::OutsidePartitions);
        }
        samples.push(ResearchIsolatedSample {
            interval: interval.clone(),
            stage,
            purged_at,
            embargo_date,
            partition_eligible: reasons.is_empty(),
            reasons,
        });
    }
    if sessions.len() > rules.maximum_sessions {
        return Err(DomainError::new(
            "capacity_exceeded",
            "research_isolation_sessions",
            "registered exchange-session budget exceeded",
        ));
    }
    samples.sort_by(|a, b| {
        (a.interval.trigger_at, &a.interval.sample_id)
            .cmp(&(b.interval.trigger_at, &b.interval.sample_id))
    });
    let mut ledger = ResearchIsolationLedger {
        partitions: partitions.clone(),
        policy: policy.clone(),
        calendar_hash: content_hash(calendar)?,
        rule_hash: rules.content_hash()?,
        embargo_dates,
        samples,
        content_hash: String::new(),
    };
    bounded_encoding(&ledger, rules.maximum_frozen_bytes)?;
    ledger.content_hash = content_hash(&("research-isolation-v1", &ledger))?;
    Ok(ledger)
}
#[cfg(test)]
#[path = "research_isolation_tests.rs"]
mod tests;
