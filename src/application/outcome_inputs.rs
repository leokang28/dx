//! Server-frozen outcome sources, separate from caller selection and storage ancestry checks.
use crate::domain::{
    episode_contract::digest,
    error::Result,
    outcome_plan::{capacity, conflict},
    outcome_request::OutcomeRunRequest,
    outcome_version::{OutcomeData, OutcomeRevisionKind, OutcomeVersion},
    policy::content_hash,
    state_inputs::bounded_encoding,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeSourceLink {
    pub report_id: Uuid,
    pub report_hash: String,
    pub as_of: DateTime<Utc>,
    pub episode_run_id: Option<Uuid>,
    pub member_run_id: Option<Uuid>,
    pub state_run_id: Option<Uuid>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedOutcomeInput {
    pub input_manifest_id: Uuid,
    pub build_fingerprint: String,
    /// Original requested source cutoff, distinct from a correction's later evaluation clock.
    pub source_as_of: DateTime<Utc>,
    pub frozen_at: DateTime<Utc>,
    pub data: OutcomeData,
    pub version: OutcomeVersion,
    pub sources: Vec<OutcomeSourceLink>,
}

impl PreparedOutcomeInput {
    pub fn validate(&self, request: &OutcomeRunRequest) -> Result<()> {
        request.validate()?;
        bounded_encoding(self, request.rules.maximum_input_bytes).map_err(|mut error| {
            error.field = "outcome_prepared_bytes".into();
            error
        })?;
        // Version validation starts by validating the same complete data. Delegate
        // once; a second traversal adds no checks and scales with every frozen row.
        self.version.validate(&self.data, &request.rules)?;
        validate_timestamp(self.frozen_at, "outcome_frozen_at")?;
        let candidate = &self.data.input.plan.candidate;
        let kind = request
            .previous
            .as_ref()
            .map_or(OutcomeRevisionKind::Initial, |previous| previous.kind);
        let correction = kind == OutcomeRevisionKind::Correction;
        let evaluation = if correction {
            request.evaluation_as_of.max(self.frozen_at)
        } else {
            request.evaluation_as_of
        };
        if !digest(&self.build_fingerprint)
            || self.input_manifest_id != candidate.input_manifest_id
            || candidate.episode_run_id != request.episode_run_id
            || candidate.episode_id != request.episode_id
            || candidate.trigger_at != request.trigger_as_of
            || candidate.core.as_ref().map(|core| core.member_run_id) != request.core_member_run_id
            || content_hash(&self.data.input.plan.calendar)? != content_hash(&request.calendar)?
            || self.source_as_of != request.evaluation_as_of
            || self.data.input.evaluation_as_of != evaluation
            || self.version.visible_from != evaluation
            || self.version.kind != kind
            || self
                .version
                .previous
                .as_ref()
                .map(|previous| previous.run_id)
                != request.previous.as_ref().map(|previous| previous.run_id)
            || self.version.reason != request.revision_reason
            || self.version.correction_known_at != correction.then_some(self.frozen_at)
        {
            return Err(conflict("outcome_preparation"));
        }
        self.validate_sources(request)
    }

    fn validate_sources(&self, request: &OutcomeRunRequest) -> Result<()> {
        if self.sources.len() > request.rules.maximum_source_days {
            return Err(capacity("outcome_prepared_sources"));
        }
        let candidate = &self.data.input.plan.candidate;
        let mut reports = BTreeSet::new();
        let mut episodes = BTreeSet::new();
        let mut previous_as_of = None;
        for source in &self.sources {
            validate_timestamp(source.as_of, "outcome_source_as_of")?;
            if source.report_id.is_nil()
                || !digest(&source.report_hash)
                || !reports.insert(source.report_id)
                || source
                    .episode_run_id
                    .is_some_and(|id| id.is_nil() || !episodes.insert(id))
                || source.member_run_id.is_some_and(|id| id.is_nil())
                || source.state_run_id.is_some_and(|id| id.is_nil())
                || (source.episode_run_id.is_none()
                    && (source.member_run_id.is_some() || source.state_run_id.is_some()))
                || source.as_of > self.source_as_of
                || previous_as_of.is_some_and(|at| at >= source.as_of)
                || !self.data.input.days.iter().any(|day| {
                    day.report.as_ref().is_some_and(|report| {
                        report.report_id == source.report_id
                            && report.report_hash == source.report_hash
                            && report.as_of == source.as_of
                    })
                })
            {
                return Err(conflict("outcome_prepared_sources"));
            }
            previous_as_of = Some(source.as_of);
            if let Some(selected) = request
                .sources
                .iter()
                .find(|selected| selected.report_id == source.report_id)
            {
                if source.as_of != selected.as_of
                    || source.episode_run_id != selected.episode_run_id
                    || source.member_run_id != selected.member_run_id
                    || source.state_run_id != selected.state_run_id
                {
                    return Err(conflict("outcome_selected_source"));
                }
            } else if source.report_id != candidate.report_id
                || source.member_run_id.is_some()
                || source.state_run_id.is_some()
            {
                return Err(conflict("outcome_unselected_source"));
            }
        }
        if !self.sources.iter().any(|source| {
            source.report_id == candidate.report_id
                && source.report_hash == candidate.report_hash
                && source.as_of == candidate.trigger_at
                && source.episode_run_id == Some(candidate.episode_run_id)
        }) || request
            .sources
            .iter()
            .any(|selected| !reports.contains(&selected.report_id))
            || self.data.input.days.iter().any(|day| {
                day.report.as_ref().is_some_and(|report| {
                    !self.sources.iter().any(|source| {
                        source.report_id == report.report_id
                            && source.report_hash == report.report_hash
                            && source.as_of == report.as_of
                    })
                })
            })
        {
            return Err(conflict("outcome_source_completeness"));
        }
        self.validate_context_sources(request)
    }

    fn validate_context_sources(&self, request: &OutcomeRunRequest) -> Result<()> {
        let contexts = &self.data.contexts;
        for dynamic in &contexts.dynamic {
            if !self.sources.iter().any(|source| {
                source.as_of == dynamic.as_of
                    && source.episode_run_id == Some(dynamic.episode_run_id)
                    && source.member_run_id == dynamic.member_run_id
            }) {
                return Err(conflict("outcome_dynamic_source"));
            }
        }
        for state in &contexts.states {
            if !self.sources.iter().any(|source| {
                source.as_of == state.snapshot.frame.as_of
                    && source.state_run_id == Some(state.state_run_id)
            }) {
                return Err(conflict("outcome_state_source"));
            }
        }
        let path = self.data.input.path_dates(&request.rules)?;
        for source in &self.sources {
            let date = source
                .as_of
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .date_naive();
            // A trigger before a future anchor is retained as a source, outside the outcome path.
            if !path.contains(&date) {
                continue;
            }
            if source.episode_run_id.is_some()
                && !contexts.dynamic.iter().any(|dynamic| {
                    dynamic.session_date == date
                        && dynamic.as_of == source.as_of
                        && Some(dynamic.episode_run_id) == source.episode_run_id
                        && dynamic.member_run_id == source.member_run_id
                })
            {
                return Err(conflict("outcome_dynamic_source_missing"));
            }
            if source.state_run_id.is_some()
                && !contexts.states.iter().any(|state| {
                    state.snapshot.frame.session_date == date
                        && state.snapshot.frame.as_of == source.as_of
                        && Some(state.state_run_id) == source.state_run_id
                })
            {
                return Err(conflict("outcome_state_source_missing"));
            }
        }
        Ok(())
    }

    /// The actual predecessor result and cumulative correction floor are bound by the store.
    pub fn content_hash(&self, request: &OutcomeRunRequest) -> Result<String> {
        self.validate(request)?;
        content_hash(&(self, request.business_hash(&self.build_fingerprint)?))
    }
}

pub trait OutcomeSourceRepository {
    fn freeze_outcome_input(
        &self,
        request: &OutcomeRunRequest,
    ) -> impl Future<Output = super::error::Result<PreparedOutcomeInput>> + Send;
}
