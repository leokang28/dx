//! Frozen bounded source identities; source bodies remain in their immutable repositories.
use super::error::Result;
use crate::domain::{
    episode_contract::{EpisodeContext, digest},
    error::DomainError,
    history_request::HistoryRunRequest,
    market_rules::CalendarSnapshot,
    member_rules::MemberRules,
    policy::content_hash,
    record::Provenance,
    state_inputs::bounded_encoding,
    theme_evidence::{MAX_THEME_LINKS, ThemeOrigin},
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryMemberSource {
    pub run_id: Uuid,
    pub content_hash: String,
    pub origin: ThemeOrigin,
    pub theme_id: String,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub input_manifest_id: Uuid,
    pub input_manifest_hash: String,
    pub evidence_run_id: Uuid,
    pub evidence_hash: String,
    pub freeze_report_id: Uuid,
    pub freeze_report_hash: String,
    pub evaluation_report_id: Uuid,
    pub evaluation_report_hash: String,
    pub rule_version: String,
    pub rule_hash: String,
    pub policy_hash: String,
    pub numeric_environment: String,
    pub return_policy_hash: String,
    pub residual_contract_hash: String,
    pub calendar_hash: String,
    pub member_count: usize,
    /// Ordered (security_id, validated complete member-row hash) pairs.
    pub rows_hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryDaySource {
    pub evidence_run_id: Uuid,
    pub evidence_hash: String,
    pub evidence_business_hash: String,
    pub report_id: Uuid,
    pub report_hash: String,
    pub input_manifest_id: Uuid,
    pub input_manifest_hash: String,
    pub as_of: DateTime<Utc>,
    pub session_date: NaiveDate,
    pub mode: Mode,
    pub provenance: Provenance,
    pub policy_hash: String,
    pub numeric_environment: String,
    pub calendar: CalendarSnapshot,
    pub calendar_hash: String,
    pub return_policy_hash: String,
    pub residual_contract_hash: String,
    pub observations: usize,
    pub links: usize,
    pub projected_observations: usize,
    pub projection_hash: String,
    /// Complete sorted sets, including an explicit empty set.
    pub current_event_ids: Vec<String>,
    pub relation_hashes: Vec<String>,
    pub members: Vec<HistoryMemberSource>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryPreviousEpisode {
    pub run_id: Uuid,
    pub context: EpisodeContext,
    pub content_hash: String,
    pub provenance: Provenance,
    pub frontier: usize,
    pub calendar: CalendarSnapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedHistoryInput {
    /// Unlike request.business_hash, this binds the complete frozen source and
    /// relation selections. It excludes frozen_at so equal selections are stable.
    pub business_hash: String,
    pub build_fingerprint: String,
    pub frozen_at: DateTime<Utc>,
    pub input_manifest_id: Uuid,
    pub mode: Mode,
    pub provenance: Provenance,
    pub policy_hash: String,
    pub days: Vec<HistoryDaySource>,
    pub prior_members: Vec<HistoryMemberSource>,
    pub previous: Option<HistoryPreviousEpisode>,
}

pub(crate) fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "frozen history source identity differs",
    )
}
pub(crate) fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "history source exceeds the registered budget",
    )
}

pub(crate) fn merge_calendar(
    known: &mut BTreeMap<NaiveDate, bool>,
    source: &str,
    calendar: &CalendarSnapshot,
) -> Result<()> {
    calendar.validate()?;
    if calendar.source != source {
        return Err(conflict("history_calendar_source").into());
    }
    for (date, open) in &calendar.days {
        if known
            .insert(*date, *open)
            .is_some_and(|previous| previous != *open)
        {
            return Err(conflict("history_calendar_overlap").into());
        }
    }
    Ok(())
}

fn hashes(values: &[String]) -> bool {
    values.iter().all(|value| digest(value)) && values.windows(2).all(|pair| pair[0] < pair[1])
}

impl HistoryMemberSource {
    fn validate(&self, day: &HistoryDaySource, prior: bool, maximum: usize) -> Result<()> {
        self.origin.validate()?;
        validate_timestamp(self.as_of, "history_member_as_of")?;
        let rules = MemberRules::baseline();
        if [
            self.run_id,
            self.input_manifest_id,
            self.evidence_run_id,
            self.freeze_report_id,
            self.evaluation_report_id,
        ]
        .iter()
        .any(Uuid::is_nil)
            || [
                &self.content_hash,
                &self.input_manifest_hash,
                &self.evidence_hash,
                &self.freeze_report_hash,
                &self.evaluation_report_hash,
                &self.rule_hash,
                &self.policy_hash,
                &self.return_policy_hash,
                &self.residual_contract_hash,
                &self.calendar_hash,
                &self.rows_hash,
            ]
            .iter()
            .any(|value| !digest(value))
            || self.theme_id != self.origin.theme_id()?
            || self.rule_version != rules.version
            || self.rule_hash != rules.content_hash()?
            || self.member_count > maximum
            || self.mode != day.mode
            || self.policy_hash != day.policy_hash
            || self.numeric_environment != day.numeric_environment
            || self.return_policy_hash != day.return_policy_hash
            || self.residual_contract_hash != day.residual_contract_hash
            || (prior && self.as_of >= day.as_of)
            || (!prior
                && (self.as_of != day.as_of
                    || self.evaluation_report_id != day.report_id
                    || self.evaluation_report_hash != day.report_hash
                    || self.input_manifest_id != day.input_manifest_id
                    || self.input_manifest_hash != day.input_manifest_hash))
        {
            return Err(conflict("history_member_source").into());
        }
        Ok(())
    }
}

impl PreparedHistoryInput {
    pub(crate) fn fingerprint_business(&self, request: &HistoryRunRequest) -> Result<String> {
        Ok(content_hash(&(
            "history-frozen-business-v1",
            request.business_hash(&self.build_fingerprint)?,
            self.input_manifest_id,
            self.mode,
            self.provenance,
            &self.policy_hash,
            &self.days,
            &self.prior_members,
            &self.previous,
        ))?)
    }

    pub fn validate(&self, request: &HistoryRunRequest) -> Result<()> {
        request.validate()?;
        bounded_encoding(self, request.rules.maximum_metadata_bytes)
            .map_err(|_| capacity("history_metadata_bytes"))?;
        validate_timestamp(self.frozen_at, "history_frozen_at")?;
        if !digest(&self.build_fingerprint)
            || !digest(&self.policy_hash)
            || !digest(&self.business_hash)
            || self.input_manifest_id.is_nil()
            || self.mode != Mode::Exploratory
            || self.provenance != Provenance::Source
            || self.days.len() != request.sources.len()
            || self.previous.as_ref().map(|previous| previous.run_id)
                != request.previous_episode_run_id
        {
            return Err(conflict("history_preparation").into());
        }
        let first = self.days.first().ok_or_else(|| conflict("history_days"))?;
        if first.input_manifest_id != self.input_manifest_id {
            return Err(conflict("history_manifest").into());
        }
        let mut calendar = request.calendar.days.clone();
        let mut total = 0usize;
        let mut reports = BTreeSet::new();
        let mut member_ids = BTreeSet::new();
        let mut origins = BTreeSet::new();
        for (day, selected) in self.days.iter().zip(&request.sources) {
            validate_timestamp(day.as_of, "history_source_as_of")?;
            merge_calendar(&mut calendar, &request.calendar.source, &day.calendar)?;
            if day.evidence_run_id != selected.evidence_run_id
                || day.as_of != selected.as_of
                || day.session_date
                    != day
                        .as_of
                        .with_timezone(&chrono_tz::Asia::Shanghai)
                        .date_naive()
                || day.report_id.is_nil()
                || day.input_manifest_id.is_nil()
                || !reports.insert(day.report_id)
                || day.mode != self.mode
                || day.provenance != self.provenance
                || day.policy_hash != self.policy_hash
                || day.numeric_environment.is_empty()
                || day.numeric_environment != first.numeric_environment
                || day.return_policy_hash != first.return_policy_hash
                || day.residual_contract_hash != first.residual_contract_hash
                || day.calendar_hash != content_hash(&day.calendar)?
                || day.calendar.days.get(&day.session_date) != Some(&true)
                || [
                    &day.evidence_hash,
                    &day.evidence_business_hash,
                    &day.report_hash,
                    &day.input_manifest_hash,
                    &day.policy_hash,
                    &day.calendar_hash,
                    &day.return_policy_hash,
                    &day.residual_contract_hash,
                    &day.projection_hash,
                ]
                .iter()
                .any(|value| !digest(value))
                || day.observations > request.episode_rules.max_observations
                || day.links > MAX_THEME_LINKS
                || day.projected_observations > day.observations
                || day.current_event_ids.len() > day.projected_observations
                || !hashes(&day.current_event_ids)
                || !hashes(&day.relation_hashes)
                || day.relation_hashes.len() > request.episode_rules.max_event_relations
                || (day.current_event_ids.is_empty() && !day.relation_hashes.is_empty())
                || day
                    .members
                    .iter()
                    .map(|member| member.run_id)
                    .collect::<BTreeSet<_>>()
                    != selected.member_run_ids.iter().copied().collect()
                || day
                    .members
                    .windows(2)
                    .any(|pair| pair[0].run_id >= pair[1].run_id)
            {
                return Err(conflict("history_day_source").into());
            }
            total = total
                .checked_add(day.projected_observations)
                .ok_or_else(|| capacity("history_triggers"))?;
            if total > request.rules.maximum_triggers {
                return Err(capacity("history_triggers").into());
            }
            for member in &day.members {
                member.validate(day, false, request.episode_rules.max_members)?;
                if !member_ids.insert(member.run_id)
                    || !origins.insert((member.theme_id.clone(), member.as_of))
                {
                    return Err(conflict("history_member_ambiguity").into());
                }
            }
        }
        if self
            .prior_members
            .iter()
            .map(|member| member.run_id)
            .collect::<BTreeSet<_>>()
            != request.prior_member_run_ids.iter().copied().collect()
            || self
                .prior_members
                .windows(2)
                .any(|pair| pair[0].run_id >= pair[1].run_id)
        {
            return Err(conflict("history_prior_selection").into());
        }
        for member in &self.prior_members {
            member.validate(first, true, request.episode_rules.max_members)?;
            if !member_ids.insert(member.run_id)
                || !origins.insert((member.theme_id.clone(), member.as_of))
            {
                return Err(conflict("history_member_ambiguity").into());
            }
        }
        if let Some(previous) = &self.previous {
            previous.context.validate()?;
            merge_calendar(&mut calendar, &request.calendar.source, &previous.calendar)?;
            let last_open = first
                .calendar
                .days
                .range(..first.session_date)
                .rev()
                .find_map(|(date, open)| open.then_some(*date));
            if previous.run_id.is_nil()
                || !digest(&previous.content_hash)
                || previous.context.build_fingerprint != self.build_fingerprint
                || previous.context.policy_hash != self.policy_hash
                || previous.context.mode != self.mode
                || previous.provenance != self.provenance
                || previous.context.as_of >= first.as_of
                || last_open != Some(previous.context.session_date)
                || previous.calendar.days.get(&previous.context.session_date) != Some(&true)
            {
                return Err(conflict("history_previous").into());
            }
            if previous.frontier > request.episode_rules.max_previous {
                return Err(capacity("history_previous_frontier").into());
            }
        }
        if self.business_hash != self.fingerprint_business(request)? {
            return Err(conflict("history_business_hash").into());
        }
        Ok(())
    }

    /// The persisted wrapper hash also binds the actual server freeze timestamp.
    pub fn content_hash(&self, request: &HistoryRunRequest) -> Result<String> {
        self.validate(request)?;
        Ok(content_hash(self)?)
    }
}

pub trait HistorySourceRepository {
    fn freeze_history_input(
        &self,
        request: &HistoryRunRequest,
    ) -> impl Future<Output = Result<PreparedHistoryInput>> + Send;
}
