//! Exact threshold sensitivity over frozen component scores; never predicts or refits.
use super::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_trigger::{
        ComparisonTriggerComponent, ComparisonTriggerPolicy, ComparisonTriggerRow,
        ComparisonTriggerState,
    },
    error::Result,
    policy::content_hash,
    state_inputs::conflict,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-threshold-rule-v1";

#[derive(Clone, Debug, Serialize)]
pub struct ValidationThresholdRule {
    version: &'static str,
    original_policy: ComparisonTriggerPolicy,
    policy: ComparisonTriggerPolicy,
    content_hash: String,
}
impl ValidationThresholdRule {
    pub fn new(
        original: &ComparisonTriggerPolicy,
        threshold: &ComparisonThreshold,
        rules: &ComparisonRules,
    ) -> Result<Self> {
        let expected = ComparisonTriggerPolicy::new(
            original.target(),
            original.score_threshold(),
            original.outcome_event(),
            rules,
        )?;
        let threshold = threshold.normalized()?;
        if &expected != original
            || threshold.comparison != original.score_threshold().comparison
            || threshold.value()? == original.score_threshold().value()?
        {
            return Err(conflict("validation_threshold_original_policy"));
        }
        let policy = ComparisonTriggerPolicy::new(
            original.target(),
            &threshold,
            original.outcome_event(),
            rules,
        )?;
        let content_hash = content_hash(&(VERSION, original, &policy))?;
        Ok(Self {
            version: VERSION,
            original_policy: original.clone(),
            policy,
            content_hash,
        })
    }
    pub fn original_policy(&self) -> &ComparisonTriggerPolicy {
        &self.original_policy
    }
    pub fn policy(&self) -> &ComparisonTriggerPolicy {
        &self.policy
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    /// The original immutable row retains prediction, tuning, outcome and all failure bodies.
    pub fn evaluate(&self, original: &ComparisonTriggerRow) -> Result<Vec<ComparisonTriggerState>> {
        if original.policy_hash() != self.original_policy.content_hash() {
            return Err(conflict("validation_threshold_model_policy"));
        }
        original
            .components()
            .iter()
            .map(|c| self.component(c))
            .collect()
    }
    fn component(&self, original: &ComparisonTriggerComponent) -> Result<ComparisonTriggerState> {
        use ComparisonTriggerState::*;
        match (&original.score, original.unknown_reason, original.state) {
            (None, Some(_), Unknown) => Ok(Unknown),
            (Some(score), None, Triggered | NotTriggered) if original.error.is_none() => {
                if self.original_policy.score_threshold().matches(score)?
                    != (original.state == Triggered)
                {
                    return Err(conflict("validation_threshold_original_decision"));
                }
                Ok(if self.policy.score_threshold().matches(score)? {
                    Triggered
                } else {
                    NotTriggered
                })
            }
            _ => Err(conflict("validation_threshold_original_component")),
        }
    }
}

#[cfg(test)]
#[path = "validation_threshold_tests.rs"]
mod tests;
