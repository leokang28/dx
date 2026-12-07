//! Durable child work identities and bounded replay cursors. Sealing is proved by storage.
use super::{
    episode_contract::digest,
    episode_request::EpisodeRunRequest,
    error::{DomainError, Result},
    history_outcome_plan::HistoryOutcomeWork,
    history_request::HistoryRunRequest,
    history_rules::HistoryRules,
    history_state_plan::{HistoryStatePlan, HistoryStateTarget},
    outcome_version::OutcomeRevisionKind,
    policy::content_hash,
    state_inputs::bounded_encoding,
    theme_evidence::ThemeOrigin,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "history work differs from its frozen coordinates or content",
    )
}
fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "history work exceeds its registered budget",
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HistoryChildRequest {
    Episode {
        request: Box<EpisodeRunRequest>,
        relation_hashes: Vec<String>,
    },
    State {
        plan: Box<HistoryStatePlan>,
        target: HistoryStateTarget,
        origin: ThemeOrigin,
    },
    Outcome {
        plan: Box<HistoryOutcomeWork>,
    },
}

impl HistoryChildRequest {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Episode { .. } => "theme_episodes",
            Self::State { .. } => "theme_states",
            Self::Outcome { .. } => "theme_outcomes",
        }
    }

    pub fn intent_key(&self) -> &str {
        match self {
            Self::Episode { request, .. } => &request.intent_key,
            Self::State { plan, .. } => &plan.request.intent_key,
            Self::Outcome { plan } => &plan.request.intent_key,
        }
    }

    pub fn episode_id(&self) -> Option<&str> {
        match self {
            Self::Episode { .. } => None,
            Self::State { target, .. } => Some(&target.episode_id),
            Self::Outcome { plan } => Some(&plan.request.episode_id),
        }
    }

    pub fn trigger_day(&self) -> Option<usize> {
        match self {
            Self::Outcome { plan } => Some(plan.trigger_day),
            _ => None,
        }
    }

    pub fn validate(
        &self,
        history: &HistoryRunRequest,
        parent_id: Uuid,
        day_index: usize,
    ) -> Result<()> {
        history.validate()?;
        bounded_encoding(self, history.rules.maximum_request_bytes)
            .map_err(|_| capacity("history_work_bytes"))?;
        let source = history
            .sources
            .get(day_index)
            .filter(|_| !parent_id.is_nil())
            .ok_or_else(|| conflict("history_work_coordinate"))?;
        match self {
            Self::Episode {
                request,
                relation_hashes,
            } => {
                request.validate()?;
                // The application also binds input_manifest_id to the sealed source.
                if request.evidence_run_id != source.evidence_run_id
                    || request.context.as_of != source.as_of
                    || request.rules != history.episode_rules
                {
                    return Err(conflict("history_work_episode"));
                }
                if relation_hashes.len() > history.episode_rules.max_event_relations {
                    return Err(capacity("history_work_relations"));
                }
                if relation_hashes.iter().any(|hash| !digest(hash))
                    || relation_hashes.windows(2).any(|pair| pair[0] >= pair[1])
                {
                    return Err(conflict("history_work_relations"));
                }
            }
            Self::State {
                plan,
                target,
                origin,
            } => {
                plan.request.validate()?;
                origin.validate()?;
                let window = &plan.window;
                if plan.day_index != day_index
                    || window.parent_id != parent_id
                    || window.episode_id != target.episode_id
                    || plan.request.episode_id != target.episode_id
                    || !digest(&target.episode_id)
                    || !digest(&target.snapshot_id)
                    || plan.request.rules != history.state_rules
                    || window.first_day_index > window.window_start_index
                    || window.window_start_index > day_index
                    || window
                        .window_index
                        .checked_mul(history.state_rules.maximum_sessions)
                        .and_then(|offset| window.first_day_index.checked_add(offset))
                        != Some(window.window_start_index)
                    || window.window_start != history.sources[window.window_start_index].as_of
                    || plan.request.sources.len() != day_index - window.window_start_index + 1
                    || plan.source_prefix_hash != content_hash(&plan.request.sources)?
                    || plan.request.prior_member_run_id != window.prior_member_run_id
                {
                    return Err(conflict("history_work_state"));
                }
                for (child, selected) in plan
                    .request
                    .sources
                    .iter()
                    .zip(&history.sources[window.window_start_index..=day_index])
                {
                    if child.as_of != selected.as_of
                        || child
                            .member_run_id
                            .is_some_and(|id| !selected.member_run_ids.contains(&id))
                    {
                        return Err(conflict("history_work_state_sources"));
                    }
                }
                match (&window.previous_snapshot, &plan.request.previous) {
                    (None, None) if window.window_index == 0 => {}
                    (Some(snapshot), Some(previous))
                        if window.window_index > 0
                            && snapshot.run_id == previous.run_id
                            && snapshot.snapshot_as_of == previous.snapshot_as_of
                            && digest(&snapshot.content_hash)
                            && snapshot.snapshot_as_of
                                == history.sources[window.window_start_index - 1].as_of => {}
                    _ => return Err(conflict("history_work_state_previous")),
                }
            }
            Self::Outcome { plan } => {
                plan.request.validate()?;
                let trigger = history
                    .sources
                    .get(plan.trigger_day)
                    .filter(|_| plan.trigger_day <= day_index)
                    .ok_or_else(|| conflict("history_work_outcome"))?;
                let request = &plan.request;
                if plan.day_index != day_index
                    || request.trigger_as_of != trigger.as_of
                    || request.evaluation_as_of != source.as_of
                    || request.calendar != history.calendar
                    || request.rules != history.outcome_rules
                {
                    return Err(conflict("history_work_outcome"));
                }
                for child in &request.sources {
                    let selected = history.sources[plan.trigger_day..=day_index]
                        .iter()
                        .find(|selected| selected.as_of == child.as_of)
                        .ok_or_else(|| conflict("history_work_outcome_sources"))?;
                    if child.episode_run_id.is_none()
                        || child
                            .member_run_id
                            .is_some_and(|id| !selected.member_run_ids.contains(&id))
                    {
                        return Err(conflict("history_work_outcome_sources"));
                    }
                }
                match (&plan.previous, &request.previous, &plan.plan_hash) {
                    (None, None, None) if plan.trigger_day == day_index => {}
                    (Some(previous), Some(selected), Some(plan_hash))
                        if selected.kind == OutcomeRevisionKind::Completion
                            && previous.run_id == selected.run_id
                            && digest(&previous.result_hash)
                            && digest(plan_hash)
                            && previous.plan_hash == *plan_hash
                            && previous.evaluation_as_of >= trigger.as_of
                            && previous.evaluation_as_of < source.as_of
                            && history.sources[plan.trigger_day..day_index]
                                .iter()
                                .any(|day| day.as_of == previous.evaluation_as_of)
                            && previous.visible_from == previous.evaluation_as_of
                            && previous.correction_floor.is_none() => {}
                    _ => return Err(conflict("history_work_outcome_previous")),
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryWork {
    pub work_key: String,
    pub day_index: usize,
    pub child: HistoryChildRequest,
    pub content_hash: String,
}

impl HistoryWork {
    /// Creates a bounded envelope; validate against the frozen history before storage.
    pub fn new(parent_id: Uuid, day_index: usize, child: HistoryChildRequest) -> Result<Self> {
        let mut work = Self {
            work_key: Self::key(parent_id, day_index, &child)?,
            day_index,
            child,
            content_hash: "0".repeat(64),
        };
        work.content_hash = work.fingerprint(&HistoryRules::baseline())?;
        Ok(work)
    }

    fn key(parent_id: Uuid, day_index: usize, child: &HistoryChildRequest) -> Result<String> {
        if parent_id.is_nil()
            || day_index >= HistoryRules::baseline().maximum_sessions
            || child.episode_id().is_some_and(|id| !digest(id))
            || child.trigger_day().is_some_and(|day| day > day_index)
        {
            return Err(conflict("history_work_coordinate"));
        }
        // Request bodies, retry options and selected hashes never create a new slot.
        content_hash(&(
            "history-work-key-v1",
            parent_id,
            day_index,
            child.kind(),
            child.episode_id(),
            child.trigger_day(),
        ))
    }

    fn fingerprint(&self, rules: &HistoryRules) -> Result<String> {
        bounded_encoding(self, rules.maximum_request_bytes)
            .map_err(|_| capacity("history_work_bytes"))?;
        content_hash(&(
            "history-work-content-v1",
            &self.work_key,
            self.day_index,
            &self.child,
        ))
    }

    pub fn episode_id(&self) -> Option<&str> {
        self.child.episode_id()
    }

    pub fn trigger_day(&self) -> Option<usize> {
        self.child.trigger_day()
    }

    pub fn validate(&self, history: &HistoryRunRequest, parent_id: Uuid) -> Result<()> {
        self.child.validate(history, parent_id, self.day_index)?;
        if self.work_key != Self::key(parent_id, self.day_index, &self.child)?
            || self.content_hash != self.fingerprint(&history.rules)?
        {
            return Err(conflict("history_work_hash"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryPhase {
    Episode,
    States,
    Outcomes,
    Seal,
}

impl HistoryPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Episode => "episode",
            Self::States => "states",
            Self::Outcomes => "outcomes",
            Self::Seal => "seal",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryCursor {
    pub day_index: usize,
    pub phase: HistoryPhase,
    pub after_key: Option<String>,
    pub micro_steps: usize,
    pub trigger_count: usize,
}

impl HistoryCursor {
    pub fn initial() -> Self {
        Self {
            day_index: 0,
            phase: HistoryPhase::Episode,
            after_key: None,
            micro_steps: 0,
            trigger_count: 0,
        }
    }

    pub fn validate(&self, history: &HistoryRunRequest) -> Result<()> {
        history.validate()?;
        if self.micro_steps > history.rules.maximum_micro_steps
            || self.trigger_count > history.rules.maximum_triggers
        {
            return Err(capacity("history_cursor"));
        }
        if self.day_index > history.sources.len()
            || self.after_key.as_ref().is_some_and(|key| key.len() > 128)
            || self.day_index == history.sources.len()
                && (self.phase != HistoryPhase::Seal || self.after_key.is_some())
        {
            return Err(conflict("history_cursor"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryChildReceipt {
    pub child_id: Uuid,
    pub result_hash: String,
    pub snapshot_hash: Option<String>,
    pub plan_hash: Option<String>,
}

impl HistoryChildReceipt {
    pub fn validate(&self, kind: &str) -> Result<()> {
        if self.child_id.is_nil()
            || !digest(&self.result_hash)
            || self
                .snapshot_hash
                .as_ref()
                .is_some_and(|hash| !digest(hash))
            || self.plan_hash.as_ref().is_some_and(|hash| !digest(hash))
            || !match kind {
                "theme_episodes" => self.snapshot_hash.is_none() && self.plan_hash.is_none(),
                "theme_states" => self.snapshot_hash.is_some() && self.plan_hash.is_none(),
                "theme_outcomes" => self.snapshot_hash.is_none() && self.plan_hash.is_some(),
                _ => false,
            }
        {
            return Err(conflict("history_child_receipt"));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "history_work_tests.rs"]
mod tests;
