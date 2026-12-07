//! Sealed-source assembly port. Facts are loaded by the server, never accepted in a task request.
use super::error::Result;
use crate::domain::{
    episode_contract::digest, error::DomainError, state_inputs::StateInputs,
    state_request::StateRunRequest, state_tracking::StateSnapshot,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedStateInput {
    pub business_hash: String,
    pub build_fingerprint: String,
    pub rule_hash: String,
    pub input_manifest_id: Uuid,
    pub input: StateInputs,
    pub previous: Option<StateSnapshot>,
    pub pool_exclusions: Vec<crate::domain::state_projection::StatePoolExclusion>,
}
impl PreparedStateInput {
    pub fn validate(&self, request: &StateRunRequest) -> Result<()> {
        self.input.validate(&request.rules)?;
        crate::domain::state_inputs::bounded_encoding(self, request.rules.maximum_input_bytes)?;
        if !digest(&self.build_fingerprint)
            || self.rule_hash != request.rules.content_hash()?
            || self.business_hash != request.business_hash(&self.build_fingerprint)?
            || self.input_manifest_id.is_nil()
            || self.input.episode_id != request.episode_id
            || self.input.days.len() != request.sources.len()
            || self.input.prior_member_hash.is_some() != request.prior_member_run_id.is_some()
            || self
                .input
                .days
                .iter()
                .zip(&request.sources)
                .any(|(day, source)| {
                    day.episode_run_id != source.episode_run_id
                        || day.as_of != source.as_of
                        || day.confirmation_complete != source.member_run_id.is_some()
                        || day.confirmation_source_hash.is_some() != source.member_run_id.is_some()
                })
            || self.previous.is_some() != request.previous.is_some()
        {
            return Err(DomainError::new(
                "context_conflict",
                "state_preparation",
                "frozen state sources differ from the registered request",
            )
            .into());
        }
        if let Some(prior) = &self.previous {
            prior.validate(&request.rules)?;
            if Some(prior.frame.as_of) != request.previous.as_ref().map(|p| p.snapshot_as_of)
                || prior.episode_id != request.episode_id
                || prior.mode != self.input.mode
                || prior.provenance != self.input.provenance
                || prior.policy_hash != self.input.policy_hash
            {
                return Err(DomainError::new(
                    "context_conflict",
                    "state_preparation",
                    "previous state differs",
                )
                .into());
            }
        }
        Ok(())
    }
    pub fn content_hash(&self, request: &StateRunRequest) -> Result<String> {
        self.validate(request)?;
        Ok(crate::domain::policy::content_hash(self)?)
    }
}
pub trait StateSourceRepository {
    fn freeze_state_input(
        &self,
        request: &StateRunRequest,
    ) -> impl Future<Output = Result<PreparedStateInput>> + Send;
}
