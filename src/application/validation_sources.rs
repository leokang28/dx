//! Unverified protocol selections. Shape validation grants no source or holdout eligibility.
use super::{comparison_queries::ComparisonReadContext, error::Result};
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_trigger::ComparisonTriggerPolicy,
    episode_contract::digest,
    error::DomainError,
    replay::RetryPolicy,
    research_request::{ResearchRunRequest, ResearchTarget},
    state_inputs::bounded_encoding,
    validation_rules::ValidationRules,
};
use serde::{Deserialize, Serialize};

/// The original research publication is bound only after the reserved child has finished.
/// No caller-selected replacement research context or supported-model list is accepted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationComparisonTemplate {
    pub intent_key: String,
    pub score_threshold: ComparisonThreshold,
    pub outcome_event: Option<ComparisonThreshold>,
    pub rules: ComparisonRules,
    pub retry: RetryPolicy,
}

impl ValidationComparisonTemplate {
    fn validate(&self, target: &ResearchTarget) -> Result<()> {
        self.rules.validate()?;
        self.retry.validate()?;
        if self.intent_key.trim().is_empty() || self.intent_key.len() > 128 {
            return Err(DomainError::invalid(
                "validation_comparison_intent",
                "nonempty reserved child intent of at most 128 bytes required",
            )
            .into());
        }
        ComparisonTriggerPolicy::new(
            target,
            &self.score_threshold,
            self.outcome_event.as_ref(),
            &self.rules,
        )?;
        Ok(())
    }

    fn normalized(&self, target: &ResearchTarget) -> Result<Self> {
        self.validate(target)?;
        let mut template = self.clone();
        template.score_threshold = self.score_threshold.normalized()?;
        template.outcome_event = self
            .outcome_event
            .as_ref()
            .map(ComparisonThreshold::normalized)
            .transpose()?;
        Ok(template)
    }
}

/// A request declaration, never a verified input or evidence of preregistration.
/// The complete protocol additionally freezes folds, scenarios and publication conditions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum ValidationSourceSelection {
    RegisteredRun {
        research: Box<ResearchRunRequest>,
        research_build_fingerprint: String,
        comparison: Box<ValidationComparisonTemplate>,
        comparison_build_fingerprint: String,
    },
    RetrospectiveReview {
        comparison: ComparisonReadContext,
    },
}

impl ValidationSourceSelection {
    /// Actual publications, original exposure and reserved ownership are repository checks.
    pub fn validate(&self) -> Result<()> {
        // Reject oversized declarations before cloning or constructing trigger identities.
        bounded_encoding(self, ValidationRules::baseline().maximum_request_bytes).map_err(
            |_| {
                DomainError::new(
                    "capacity_exceeded",
                    "validation_source_bytes",
                    "source selection exceeds the complete protocol request budget",
                )
            },
        )?;
        match self {
            Self::RegisteredRun {
                research,
                research_build_fingerprint,
                comparison,
                comparison_build_fingerprint,
            } => {
                research.validate()?;
                comparison.validate(&research.target)?;
                if research.intent_key == comparison.intent_key {
                    return Err(DomainError::invalid(
                        "validation_child_intents",
                        "research and comparison require distinct reserved child intents",
                    )
                    .into());
                }
                if !digest(research_build_fingerprint) || !digest(comparison_build_fingerprint) {
                    return Err(DomainError::invalid(
                        "validation_child_builds",
                        "explicit original research and comparison build fingerprints required",
                    )
                    .into());
                }
            }
            Self::RetrospectiveReview { comparison } => {
                comparison.validate()?;
                // Even an empty population requires its final Summary publication.
                // A positive prefix alone still does not prove completeness.
                if comparison.through_units == 0 {
                    return Err(DomainError::invalid(
                        "validation_original_comparison",
                        "retrospective review requires a published comparison result",
                    )
                    .into());
                }
            }
        }
        Ok(())
    }

    pub fn normalized(&self) -> Result<Self> {
        self.validate()?;
        match self {
            Self::RegisteredRun {
                research,
                research_build_fingerprint,
                comparison,
                comparison_build_fingerprint,
            } => Ok(Self::RegisteredRun {
                research: Box::new(research.normalized()?),
                research_build_fingerprint: research_build_fingerprint.clone(),
                comparison: Box::new(comparison.normalized(&research.target)?),
                comparison_build_fingerprint: comparison_build_fingerprint.clone(),
            }),
            Self::RetrospectiveReview { .. } => Ok(self.clone()),
        }
    }
}

#[cfg(test)]
#[path = "validation_sources_tests.rs"]
mod tests;
