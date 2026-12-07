//! Comparison requests reuse the original frozen research context without redefining it.
use super::{
    error::Result,
    research_queries::{ResearchReadContext, ResearchView},
};
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_trigger::ComparisonTriggerPolicy,
    episode_contract::digest,
    error::DomainError,
    policy::content_hash,
    replay::RetryPolicy,
    state_inputs::bounded_encoding,
};
use serde::{Deserialize, Serialize};

fn retry() -> RetryPolicy {
    RetryPolicy {
        unit_timeout_seconds: 300,
        progress_timeout_seconds: 360,
        total_timeout_seconds: 86400,
        ..Default::default()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonRequest {
    pub intent_key: String,
    /// Includes the original target/partition roots and the full result root.
    pub original: ResearchReadContext,
    pub score_threshold: ComparisonThreshold,
    /// Only continuous original responses may declare a new binary scoring event.
    /// Binary responses already freeze their event definition in the original target.
    pub outcome_event: Option<ComparisonThreshold>,
    #[serde(default = "ComparisonRules::baseline")]
    pub rules: ComparisonRules,
    #[serde(default = "retry")]
    pub retry: RetryPolicy,
}

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "comparison requires the exact complete sealed original experiment",
    )
}

impl ComparisonRequest {
    /// Shape validation is not proof that the original exists or has completed.
    pub fn validate(&self) -> Result<()> {
        self.rules.validate()?;
        bounded_encoding(self, self.rules.maximum_request_bytes).map_err(|_| {
            DomainError::new(
                "capacity_exceeded",
                "comparison_request_bytes",
                "comparison request exceeds registered budget",
            )
        })?;
        self.retry.validate()?;
        if self.intent_key.trim().is_empty() || self.intent_key.len() > 128 {
            return Err(DomainError::invalid(
                "comparison_intent",
                "nonempty intent of at most 128 bytes required",
            )
            .into());
        }
        self.original.validate()?;
        if self.original.result_hash.is_none() {
            return Err(conflict("comparison_original_result").into());
        }
        self.score_threshold.value()?;
        if let Some(event) = &self.outcome_event {
            event.value()?;
        }
        Ok(())
    }

    /// Invoke after the repository has verified actual immutable publication/body roots.
    /// A caller-created self-consistent view does not establish database provenance.
    pub fn validate_original(&self, view: &ResearchView) -> Result<()> {
        self.validate()?;
        view.validate()?;
        if view.context != self.original
            || view.partial
            || view.result.is_none()
            || view.context.through_batches != view.expected_batches
            || view.committed_samples != view.counts.registered
        {
            return Err(conflict("comparison_original").into());
        }
        if view.counts.registered > self.rules.maximum_samples {
            return Err(DomainError::new(
                "capacity_exceeded",
                "comparison_samples",
                "complete original population exceeds registered capacity",
            )
            .into());
        }
        ComparisonTriggerPolicy::new(
            &view.configuration.target,
            &self.score_threshold,
            self.outcome_event.as_ref(),
            &self.rules,
        )?;
        Ok(())
    }

    pub fn normalized(&self) -> Result<Self> {
        self.validate()?;
        let mut request = self.clone();
        request.score_threshold = self.score_threshold.normalized()?;
        request.outcome_event = self
            .outcome_event
            .as_ref()
            .map(ComparisonThreshold::normalized)
            .transpose()?;
        Ok(request)
    }

    pub fn business_hash(&self, build: &str) -> Result<String> {
        let request = self.normalized()?;
        if !digest(build) {
            return Err(DomainError::invalid(
                "comparison_build",
                "explicit comparison build fingerprint required",
            )
            .into());
        }
        // Operational intent/retries may differ without changing the fixed experiment.
        Ok(content_hash(&(
            "comparison-request-v1",
            request.original,
            request.score_threshold,
            request.outcome_event,
            request.rules,
            build,
        ))?)
    }
}

#[cfg(test)]
#[path = "comparison_request_tests.rs"]
mod tests;
