//! Source identities are selected explicitly; clients cannot supply historical member or price facts.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    replay::RetryPolicy,
    state_rules::StateRules,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateSourceRequest {
    pub episode_run_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub member_run_id: Option<Uuid>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatePreviousRequest {
    pub run_id: Uuid,
    pub snapshot_as_of: DateTime<Utc>,
}
fn rules() -> StateRules {
    StateRules::baseline()
}
fn retry() -> RetryPolicy {
    RetryPolicy {
        unit_timeout_seconds: 300,
        progress_timeout_seconds: 360,
        ..Default::default()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateRunRequest {
    pub intent_key: String,
    pub episode_id: String,
    pub sources: Vec<StateSourceRequest>,
    pub prior_member_run_id: Option<Uuid>,
    pub previous: Option<StatePreviousRequest>,
    #[serde(default = "rules")]
    pub rules: StateRules,
    #[serde(default = "retry")]
    pub retry: RetryPolicy,
}
impl StateRunRequest {
    pub fn validate(&self) -> Result<()> {
        self.rules.validate()?;
        self.retry.validate()?;
        if self.intent_key.trim().is_empty()
            || self.intent_key.len() > 128
            || !digest(&self.episode_id)
            || self.sources.is_empty()
            || self.sources.len() > self.rules.maximum_sessions
            || self.prior_member_run_id.is_some_and(|id| id.is_nil())
        {
            return Err(DomainError::invalid(
                "state_request",
                "bounded intent, explicit episode and 1..21 ordered sources required",
            ));
        }
        let mut ids = BTreeSet::new();
        let mut previous = None;
        for source in &self.sources {
            validate_timestamp(source.as_of, "source_as_of")?;
            if source.episode_run_id.is_nil()
                || !ids.insert(source.episode_run_id)
                || source.member_run_id.is_some_and(|id| id.is_nil())
                || previous.is_some_and(|t| t >= source.as_of)
            {
                return Err(DomainError::invalid(
                    "state_sources",
                    "distinct chronological frozen sources required",
                ));
            }
            previous = Some(source.as_of);
        }
        if let Some(prior) = &self.previous {
            validate_timestamp(prior.snapshot_as_of, "previous_as_of")?;
            if prior.run_id.is_nil() || prior.snapshot_as_of >= self.sources[0].as_of {
                return Err(DomainError::invalid(
                    "state_previous",
                    "previous sealed state must precede the window",
                ));
            }
        }
        Ok(())
    }
    pub fn business_hash(&self, build: &str) -> Result<String> {
        self.validate()?;
        if !digest(build) {
            return Err(DomainError::invalid(
                "state_build",
                "explicit build fingerprint required",
            ));
        }
        super::policy::content_hash(&(
            "state-request-v1",
            &self.episode_id,
            &self.sources,
            self.prior_member_run_id,
            &self.previous,
            &self.rules,
            build,
        ))
    }
}
