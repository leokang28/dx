//! Explicit frozen coordinates for a chronological episode chain.
use super::{
    daily_report::ReportReadContext,
    episode_contract::*,
    error::{DomainError, Result},
    replay::RetryPolicy,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

fn rules() -> EpisodeRules {
    EpisodeRules::baseline()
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
pub struct EpisodeRunRequest {
    pub intent_key: String,
    pub evidence_run_id: Uuid,
    pub context: ReportReadContext,
    pub previous_run_id: Option<Uuid>,
    #[serde(default = "rules")]
    pub rules: EpisodeRules,
    #[serde(default = "retry")]
    pub retry: RetryPolicy,
}
impl EpisodeRunRequest {
    pub fn validate(&self) -> Result<()> {
        self.rules.validate()?;
        self.retry.validate()?;
        super::time::validate_timestamp(self.context.as_of, "as_of")?;
        if self.intent_key.trim().is_empty()
            || self.intent_key.len() > 128
            || self.evidence_run_id.is_nil()
            || self.context.input_manifest_id.is_nil()
            || self.previous_run_id.is_some_and(|id| id.is_nil())
        {
            return Err(DomainError::invalid(
                "episode_request",
                "bounded intent and explicit source coordinates required",
            ));
        }
        if self.context.mode != super::time::Mode::Exploratory {
            return Err(DomainError::new(
                "capability_missing",
                "mode",
                "episodes currently support exploratory only",
            ));
        }
        Ok(())
    }
}
