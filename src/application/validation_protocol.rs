//! Complete immutable declarations. Actual registration, provenance and exposure need storage proof.
use super::{
    error::Result,
    validation_manifest::{ValidationManifest, ValidationModelAlternative, ValidationScenarioKind},
    validation_release_binding::validate_release_binding,
    validation_sources::ValidationSourceSelection,
};
use crate::domain::{
    episode_contract::digest, error::DomainError, policy::content_hash, replay::RetryPolicy,
    state_inputs::bounded_encoding, validation_hypotheses::ValidationHypothesisPlan,
    validation_release::ValidationReleaseConditions, validation_rules::ValidationRules,
};
use serde::{Deserialize, Serialize};

pub const VALIDATION_PROTOCOL_VERSION: &str = "m4-validation-protocol-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationProtocolRequest {
    pub intent_key: String,
    pub protocol_version: String,
    pub manifest: ValidationManifest,
    pub hypotheses: ValidationHypothesisPlan,
    pub release: ValidationReleaseConditions,
    /// Sixteen lowercase hexadecimal digits keep every seed bit across JSON clients.
    pub random_seed: String,
    pub rules: ValidationRules,
    pub retry: RetryPolicy,
}

fn build_fingerprint(build: &str) -> Result<()> {
    if !digest(build) {
        return Err(DomainError::invalid(
            "validation_build",
            "explicit validation build fingerprint required",
        )
        .into());
    }
    Ok(())
}

impl ValidationProtocolRequest {
    pub fn seed(&self) -> Result<u64> {
        if self.random_seed.len() != 16
            || !self
                .random_seed
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(DomainError::invalid(
                "validation_seed",
                "exactly sixteen lowercase hexadecimal digits required",
            )
            .into());
        }
        u64::from_str_radix(&self.random_seed, 16)
            .map_err(|_| DomainError::invalid("validation_seed", "seed exceeds u64").into())
    }

    pub fn validate(&self) -> Result<()> {
        self.rules.validate()?;
        // Include metadata and retry budgets before any normalized copy or identity allocation.
        bounded_encoding(self, self.rules.maximum_request_bytes).map_err(|_| {
            DomainError::new(
                "capacity_exceeded",
                "validation_protocol_bytes",
                "complete protocol exceeds the registered joint request budget",
            )
        })?;
        if self.intent_key.trim().is_empty() || self.intent_key.len() > 128 {
            return Err(DomainError::invalid(
                "validation_intent",
                "nonempty protocol intent of at most 128 bytes required",
            )
            .into());
        }
        if self.protocol_version != VALIDATION_PROTOCOL_VERSION {
            return Err(DomainError::invalid(
                "validation_protocol_version",
                "registered validation protocol version required",
            )
            .into());
        }
        self.seed()?;
        self.retry.validate()?;
        validate_release_binding(&self.release, &self.manifest, &self.hypotheses, &self.rules)?;
        for scenario in &self.manifest.scenarios {
            let source = match &scenario.evaluation {
                ValidationScenarioKind::Main { source }
                | ValidationScenarioKind::TrainingWindow { source, .. } => Some(source),
                ValidationScenarioKind::ModelVersion {
                    alternative: ValidationModelAlternative::Selected { source },
                    ..
                } => Some(source),
                _ => None,
            };
            if let Some(source) = source
                && let ValidationSourceSelection::RegisteredRun {
                    research,
                    comparison,
                    ..
                } = source.as_ref()
                && (self.intent_key == research.intent_key
                    || self.intent_key == comparison.intent_key)
            {
                return Err(DomainError::invalid(
                    "validation_child_intents",
                    "protocol intent cannot also reserve a research or comparison child",
                )
                .into());
            }
        }
        Ok(())
    }

    pub fn normalized(&self) -> Result<Self> {
        self.validate()?;
        Ok(Self {
            manifest: self.manifest.normalized()?,
            hypotheses: self.hypotheses.normalized(&self.rules)?,
            release: self.release.normalized(&self.rules)?,
            ..self.clone()
        })
    }

    /// The application supplies its actual build, never a caller's qualification assertion.
    /// Includes parent/child intents and every retry choice, unlike original child business hashes.
    /// This digest is not a preregistration receipt or a normalized Test-exposure identity.
    pub fn content_hash(&self, build: &str) -> Result<String> {
        build_fingerprint(build)?;
        Ok(content_hash(&(
            "validation-protocol-request-v1",
            self.normalized()?,
            build,
        ))?)
    }

    /// Compare complete original declarations; the repository still verifies ownership and receipts.
    pub fn validate_same_intent(
        &self,
        build: &str,
        original: &Self,
        original_build: &str,
    ) -> Result<()> {
        build_fingerprint(build)?;
        build_fingerprint(original_build)?;
        if self.normalized()? != original.normalized()? || build != original_build {
            return Err(DomainError::new(
                "context_conflict",
                "validation_protocol_identity",
                "same protocol intent requires the complete original normalized request and build",
            )
            .into());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "validation_protocol_tests.rs"]
mod tests;
