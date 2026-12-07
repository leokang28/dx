//! Durable history coordination ports. One mutation is one bounded, fenced step.
use super::{
    error::Result,
    history_inputs::{HistorySourceRepository, PreparedHistoryInput},
};
use crate::domain::{
    episode_contract::{EpisodeRules, digest},
    error::DomainError,
    history_request::HistoryRunRequest,
    history_rules::HistoryRules,
    history_state_plan::{HistoryStateTargets, HistoryStateWindow},
    history_work::{HistoryChildReceipt, HistoryCursor, HistoryWork},
    m1_job::{M1Job, M1Lease},
    policy::content_hash,
    state_inputs::bounded_encoding,
    state_rules::StateRules,
    time::validate_timestamp,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "history day content differs from its frozen coordinates or hash",
    )
}

fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete history day exceeds its registered budget",
    )
}

fn bounded_day(value: &impl Serialize) -> Result<()> {
    bounded_encoding(value, HistoryRules::baseline().maximum_day_output_bytes)
        .map_err(|_| capacity("history_day_bytes").into())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryDayPlan {
    pub day_index: usize,
    pub episode_run_id: Uuid,
    pub episode_hash: String,
    pub targets: HistoryStateTargets,
    pub content_hash: String,
}

impl HistoryDayPlan {
    pub fn new(
        day_index: usize,
        episode_run_id: Uuid,
        episode_hash: String,
        targets: HistoryStateTargets,
    ) -> Result<Self> {
        let mut plan = Self {
            day_index,
            episode_run_id,
            episode_hash,
            targets,
            content_hash: "0".repeat(64),
        };
        plan.content_hash = plan.fingerprint()?;
        Ok(plan)
    }

    fn validate_shape(&self) -> Result<()> {
        bounded_day(self)?;
        let rules = EpisodeRules::baseline();
        if self.targets.targets.len() > rules.max_observations + rules.max_previous
            || self.targets.retirements.len() > rules.max_previous
        {
            return Err(capacity("history_day_plan_targets").into());
        }
        if self.day_index >= HistoryRules::baseline().maximum_sessions
            || self.episode_run_id.is_nil()
            || !digest(&self.episode_hash)
            || self
                .targets
                .targets
                .windows(2)
                .any(|pair| pair[0].episode_id >= pair[1].episode_id)
            || self
                .targets
                .retirements
                .windows(2)
                .any(|pair| pair[0].episode_id >= pair[1].episode_id)
        {
            return Err(conflict("history_day_plan").into());
        }
        let mut snapshots = BTreeSet::new();
        for target in &self.targets.targets {
            if !digest(&target.episode_id)
                || !digest(&target.snapshot_id)
                || !snapshots.insert(&target.snapshot_id)
            {
                return Err(conflict("history_day_plan_targets").into());
            }
        }
        if self
            .targets
            .retirements
            .iter()
            .any(|retirement| !digest(&retirement.episode_id))
        {
            return Err(conflict("history_day_plan_retirements").into());
        }
        Ok(())
    }

    /// Storage compares the targets with the complete sealed episode output.
    pub fn fingerprint(&self) -> Result<String> {
        self.validate_shape()?;
        Ok(content_hash(&(
            "history-day-plan-v1",
            self.day_index,
            self.episode_run_id,
            &self.episode_hash,
            &self.targets,
        ))?)
    }

    pub fn validate(&self) -> Result<()> {
        if !digest(&self.content_hash) || self.content_hash != self.fingerprint()? {
            return Err(conflict("history_day_plan_hash").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryChildReference {
    pub work_key: String,
    pub episode_id: Option<String>,
    pub trigger_day: Option<usize>,
    pub receipt: HistoryChildReceipt,
    pub state_window: Option<HistoryStateWindow>,
}

impl HistoryChildReference {
    pub fn validate(&self, kind: &str, parent_id: Uuid, day_index: usize) -> Result<()> {
        bounded_day(self)?;
        self.validate_with_window_limit(
            kind,
            parent_id,
            day_index,
            StateRules::history_compatible().maximum_sessions,
        )
    }

    fn validate_with_window_limit(
        &self,
        kind: &str,
        parent_id: Uuid,
        day_index: usize,
        maximum_window_sessions: usize,
    ) -> Result<()> {
        self.receipt.validate(kind)?;
        if parent_id.is_nil()
            || day_index >= HistoryRules::baseline().maximum_sessions
            || !digest(&self.work_key)
            || self.episode_id.as_ref().is_some_and(|id| !digest(id))
        {
            return Err(conflict("history_child_reference").into());
        }
        match kind {
            "theme_episodes"
                if self.episode_id.is_none()
                    && self.trigger_day.is_none()
                    && self.state_window.is_none() => {}
            "theme_states" if self.episode_id.is_some() && self.trigger_day.is_none() => {
                let window = self
                    .state_window
                    .as_ref()
                    .ok_or_else(|| conflict("history_child_window"))?;
                validate_timestamp(window.window_start, "history_window_start")?;
                if window.parent_id != parent_id
                    || self.episode_id.as_ref() != Some(&window.episode_id)
                    || window.first_day_index > window.window_start_index
                    || window.window_start_index > day_index
                    || day_index - window.window_start_index >= maximum_window_sessions
                    || window
                        .window_index
                        .checked_mul(maximum_window_sessions)
                        .and_then(|offset| window.first_day_index.checked_add(offset))
                        != Some(window.window_start_index)
                    || window.prior_member_run_id.is_some_and(|id| id.is_nil())
                {
                    return Err(conflict("history_child_window").into());
                }
                match &window.previous_snapshot {
                    None if window.window_index == 0 => {}
                    Some(previous)
                        if window.window_index > 0
                            && !previous.run_id.is_nil()
                            && digest(&previous.content_hash)
                            && previous.snapshot_as_of < window.window_start =>
                    {
                        validate_timestamp(previous.snapshot_as_of, "history_previous_as_of")?;
                    }
                    _ => return Err(conflict("history_child_window_previous").into()),
                }
            }
            "theme_outcomes"
                if self.episode_id.is_some()
                    && self.trigger_day.is_some_and(|trigger| trigger <= day_index)
                    && self.state_window.is_none() => {}
            _ => return Err(conflict("history_child_reference_kind").into()),
        }
        let expected_key = content_hash(&(
            "history-work-key-v1",
            parent_id,
            day_index,
            kind,
            self.episode_id.as_deref(),
            self.trigger_day,
        ))?;
        if self.work_key != expected_key {
            return Err(conflict("history_child_work_key").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryDayResult {
    pub parent_id: Uuid,
    pub day_index: usize,
    pub source_hash: String,
    pub day_plan_hash: String,
    pub episode: HistoryChildReference,
    pub states: Vec<HistoryChildReference>,
    pub outcomes: Vec<HistoryChildReference>,
    pub limitations: Vec<String>,
    pub content_hash: String,
}

impl HistoryDayResult {
    fn validate_shape(&self) -> Result<()> {
        bounded_day(self)?;
        let rules = HistoryRules::baseline();
        let episode_rules = EpisodeRules::baseline();
        if self.states.len() > episode_rules.max_observations + episode_rules.max_previous
            || self.outcomes.len() > rules.maximum_triggers
        {
            return Err(capacity("history_day_references").into());
        }
        if self.parent_id.is_nil()
            || self.day_index >= rules.maximum_sessions
            || !digest(&self.source_hash)
            || !digest(&self.day_plan_hash)
        {
            return Err(conflict("history_day_result").into());
        }
        // Check the persisted semantic order, not the unrelated hash order of work keys.
        if self
            .states
            .windows(2)
            .any(|pair| pair[0].episode_id >= pair[1].episode_id)
            || self.outcomes.windows(2).any(|pair| {
                (pair[0].trigger_day, &pair[0].episode_id)
                    >= (pair[1].trigger_day, &pair[1].episode_id)
            })
        {
            return Err(conflict("history_day_reference_order").into());
        }
        let maximum_window_sessions = StateRules::history_compatible().maximum_sessions;
        let mut work_keys = BTreeSet::new();
        for (kind, reference) in std::iter::once(("theme_episodes", &self.episode))
            .chain(
                self.states
                    .iter()
                    .map(|reference| ("theme_states", reference)),
            )
            .chain(
                self.outcomes
                    .iter()
                    .map(|reference| ("theme_outcomes", reference)),
            )
        {
            reference.validate_with_window_limit(
                kind,
                self.parent_id,
                self.day_index,
                maximum_window_sessions,
            )?;
            if !work_keys.insert(&reference.work_key) {
                return Err(conflict("history_day_duplicate_work").into());
            }
        }
        Ok(())
    }

    /// Counts and actual sealed child hashes are verified by the repository.
    pub fn fingerprint(&self) -> Result<String> {
        self.validate_shape()?;
        Ok(content_hash(&(
            "history-day-result-v1",
            self.parent_id,
            self.day_index,
            &self.source_hash,
            &self.day_plan_hash,
            &self.episode,
            &self.states,
            &self.outcomes,
            &self.limitations,
        ))?)
    }

    pub fn validate(&self) -> Result<()> {
        if !digest(&self.content_hash) || self.content_hash != self.fingerprint()? {
            return Err(conflict("history_day_result_hash").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryWorkStatus {
    pub work: HistoryWork,
    pub child_id: Option<Uuid>,
    pub receipt: Option<HistoryChildReceipt>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryProgress {
    pub job: M1Job,
    pub cursor: HistoryCursor,
    pub waiting_child_id: Option<Uuid>,
    pub completed_work: usize,
    pub registered_work: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum HistoryMutation {
    Plan {
        works: Vec<HistoryWork>,
    },
    Register {
        work_key: String,
        child_id: Uuid,
    },
    Confirm {
        work_key: String,
        receipt: HistoryChildReceipt,
        day_plan: Option<Box<HistoryDayPlan>>,
    },
    FinishDay {
        result: Box<HistoryDayResult>,
    },
}

pub trait HistoryRepository: HistorySourceRepository {
    fn history_next_plan(
        &self,
        id: Uuid,
        cursor: &HistoryCursor,
    ) -> impl Future<Output = Result<(HistoryCursor, HistoryMutation)>> + Send;
    fn history_create_child(
        &self,
        id: Uuid,
        work_key: &str,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn history_confirm_child(
        &self,
        id: Uuid,
        status: &HistoryWorkStatus,
    ) -> impl Future<Output = Result<HistoryMutation>> + Send;
    fn create_history_job(
        &self,
        request: &HistoryRunRequest,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn history_request(&self, id: Uuid) -> impl Future<Output = Result<HistoryRunRequest>> + Send;
    fn history_input(&self, id: Uuid) -> impl Future<Output = Result<PreparedHistoryInput>> + Send;
    fn history_progress(&self, id: Uuid) -> impl Future<Output = Result<HistoryProgress>> + Send;
    fn history_cursor(&self, id: Uuid) -> impl Future<Output = Result<HistoryCursor>> + Send;
    /// At most one unresolved work item is executed; planned pages remain immutable.
    fn history_pending_work(
        &self,
        id: Uuid,
        day: usize,
    ) -> impl Future<Output = Result<Option<HistoryWorkStatus>>> + Send;
    fn history_work(
        &self,
        id: Uuid,
        key: &str,
    ) -> impl Future<Output = Result<HistoryWorkStatus>> + Send;
    fn history_day_plan(
        &self,
        id: Uuid,
        day: usize,
    ) -> impl Future<Output = Result<HistoryDayPlan>> + Send;
    fn history_day(
        &self,
        id: Uuid,
        day: usize,
    ) -> impl Future<Output = Result<HistoryDayResult>> + Send;
    /// Compare the complete cursor as well as owner/generation, never only the day.
    fn commit_history(
        &self,
        lease: &M1Lease,
        before: &HistoryCursor,
        after: &HistoryCursor,
        mutation: &HistoryMutation,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn wait_history(
        &self,
        lease: &M1Lease,
        before: &HistoryCursor,
        child: Uuid,
    ) -> impl Future<Output = Result<M1Job>> + Send;
}

#[cfg(test)]
#[path = "history_run_contract_tests.rs"]
mod tests;
