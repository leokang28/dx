//! Exact feature cells and point-in-time references. Source adapters still prove body existence.
use super::{
    comparison_rules::ComparisonRules,
    episode_contract::digest,
    error::{DomainError, Result},
    policy::content_hash,
    record::Provenance,
    research_capabilities::ResearchFeatureFamily,
    state_inputs::bounded_encoding,
    state_numeric::number,
    time::{Mode, TimeEvidence, validate_timestamp},
};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const COMPARISON_FEATURE_VERSION: &str = "m4-baseline-features-v1";

pub(super) fn feature_conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "comparison feature differs from its registered definition or frozen source",
    )
}

fn code(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn bounded(value: &impl Serialize, rules: &ComparisonRules) -> Result<()> {
    bounded_encoding(value, rules.maximum_sample_bytes).map_err(|_| {
        DomainError::new(
            "capacity_exceeded",
            "comparison_feature_bytes",
            "feature material exceeds sample budget",
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonFeatureUnit {
    Count,
    Ratio,
    Fraction,
    CoordinateReturn,
    ReturnVariance,
    Seconds,
    SignedScore,
    Flag,
}
impl ComparisonFeatureUnit {
    fn validate_number(self, value: &str) -> Result<Decimal> {
        let n = number(value)
            .map_err(|e| DomainError::new(&e.code, "comparison_feature_value", &e.reason))?;
        let valid = match self {
            Self::Count => n >= Decimal::ZERO && n.fract().is_zero(),
            Self::Ratio | Self::ReturnVariance | Self::Seconds => n >= Decimal::ZERO,
            Self::Fraction => (Decimal::ZERO..=Decimal::ONE).contains(&n),
            Self::Flag => n == Decimal::ZERO || n == Decimal::ONE,
            Self::CoordinateReturn | Self::SignedScore => true,
        };
        if !valid {
            return Err(feature_conflict("comparison_feature_unit"));
        }
        Ok(n)
    }
}

/// Constructed from the server's registered per-family field table, never caller JSON features.
/// Shape checks do not authorize an arbitrary formula or grant source capability.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonFeatureDefinition {
    pub key: String,
    pub family: ResearchFeatureFamily,
    pub unit: ComparisonFeatureUnit,
    pub formula: String,
    /// None retains a known absence without manufacturing a model input.
    pub known_absence_encoding: Option<String>,
    /// Any numeric sentinel must be registered together with the appropriate presence fields.
    pub not_applicable_encoding: Option<String>,
}
impl ComparisonFeatureDefinition {
    pub fn validate(&self) -> Result<()> {
        if !code(&self.key) || !code(&self.formula) {
            return Err(feature_conflict("comparison_feature_definition"));
        }
        for value in [&self.known_absence_encoding, &self.not_applicable_encoding]
            .into_iter()
            .flatten()
        {
            self.unit.validate_number(value)?;
        }
        Ok(())
    }
}

pub fn validate_feature_definitions(
    definitions: &[ComparisonFeatureDefinition],
    rules: &ComparisonRules,
) -> Result<()> {
    rules.validate()?;
    if definitions.len() > rules.maximum_feature_columns {
        return Err(DomainError::new(
            "capacity_exceeded",
            "comparison_feature_columns",
            "registered shared feature inventory exceeded",
        ));
    }
    bounded(&definitions, rules)?;
    let mut keys = BTreeSet::new();
    for definition in definitions {
        definition.validate()?;
        if !keys.insert(&definition.key) {
            return Err(feature_conflict("comparison_feature_duplicate_key"));
        }
    }
    Ok(())
}

/// A model selects its own ordered subset of the complete shared inventory.
/// The shared allowance must never become permission to increase the learner dimension.
pub fn validate_model_feature_definitions(
    definitions: &[ComparisonFeatureDefinition],
    rules: &ComparisonRules,
) -> Result<()> {
    validate_feature_definitions(definitions, rules)?;
    if definitions.len() > rules.maximum_features {
        return Err(DomainError::new(
            "capacity_exceeded",
            "comparison_model_feature_columns",
            "registered single-model feature dimension exceeded",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonFeatureContext {
    pub trigger_at: DateTime<Utc>,
    pub mode: Mode,
    pub provenance: Provenance,
}
impl ComparisonFeatureContext {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.trigger_at, "comparison_feature_trigger")?;
        if self.mode != Mode::Exploratory {
            return Err(DomainError::new(
                "capability_missing",
                "comparison_feature_mode",
                "current sealed research features support exploratory only",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonSourceReference {
    pub family: ResearchFeatureFamily,
    /// Actual source key within its immutable root, not a mutable latest selector.
    pub source_key: String,
    pub root_hash: String,
    pub content_hash: String,
    pub source_as_of: DateTime<Utc>,
    pub known_at: TimeEvidence,
    /// Retained even when later than trigger under the original exploratory policy.
    pub received_at: DateTime<Utc>,
    pub provenance: Provenance,
}
impl ComparisonSourceReference {
    pub fn validate_for(&self, context: &ComparisonFeatureContext) -> Result<()> {
        context.validate()?;
        self.known_at.validate("comparison_feature_known_at")?;
        validate_timestamp(self.source_as_of, "comparison_feature_source_as_of")?;
        validate_timestamp(self.received_at, "comparison_feature_received_at")?;
        if self.source_key.trim().is_empty()
            || self.source_key.len() > 256
            || !digest(&self.root_hash)
            || !digest(&self.content_hash)
            || self.provenance != context.provenance
            || self.source_as_of > context.trigger_at
            || self.known_at.at().is_some_and(|at| at > context.trigger_at)
        {
            return Err(feature_conflict("comparison_feature_source"));
        }
        Ok(())
    }

    pub fn fingerprint(&self) -> Result<String> {
        bounded(self, &ComparisonRules::baseline())?;
        content_hash(&("comparison-feature-source-v1", self))
    }
}

/// Counts refer to the complete declared evaluation inventory, not positive feature values.
/// A full scan finding no event may still cover a nonempty inventory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonFeatureCoverage {
    pub covered: usize,
    /// Unknown inventory size is not zero.
    pub expected: Option<usize>,
}
impl ComparisonFeatureCoverage {
    pub fn complete(&self) -> bool {
        self.expected == Some(self.covered)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum ComparisonFeatureValue {
    Observed { value: String },
    KnownAbsence { reason: String },
    NotApplicable { reason: String },
    Missing { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonFeatureCell {
    pub key: String,
    pub value: ComparisonFeatureValue,
    pub coverage: ComparisonFeatureCoverage,
    /// Sorted unique identities into the verified shared source inventory.
    pub sources: Vec<String>,
}
impl ComparisonFeatureCell {
    /// Pure encoding only; consumers must first validate the cell and actual source inventory.
    pub fn encoded_value(
        &self,
        definition: &ComparisonFeatureDefinition,
    ) -> Result<Option<Decimal>> {
        definition.validate()?;
        if self.key != definition.key {
            return Err(feature_conflict("comparison_feature_key"));
        }
        let value = match &self.value {
            ComparisonFeatureValue::Observed { value } => Some(value),
            ComparisonFeatureValue::KnownAbsence { .. } => {
                definition.known_absence_encoding.as_ref()
            }
            ComparisonFeatureValue::NotApplicable { .. } => {
                definition.not_applicable_encoding.as_ref()
            }
            ComparisonFeatureValue::Missing { .. } => None,
        };
        value
            .map(|v| definition.unit.validate_number(v))
            .transpose()
    }

    pub fn validate(
        &self,
        definition: &ComparisonFeatureDefinition,
        inventory: &BTreeMap<String, ComparisonSourceReference>,
        context: &ComparisonFeatureContext,
        rules: &ComparisonRules,
    ) -> Result<()> {
        rules.validate()?;
        context.validate()?;
        bounded(self, rules)?;
        self.encoded_value(definition)?;
        if self
            .coverage
            .expected
            .is_some_and(|expected| self.coverage.covered > expected)
            || self.sources.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(feature_conflict("comparison_feature_coverage"));
        }
        let missing = matches!(self.value, ComparisonFeatureValue::Missing { .. });
        if !missing && (!self.coverage.complete() || self.sources.is_empty()) {
            return Err(feature_conflict("comparison_feature_incomplete"));
        }
        match &self.value {
            ComparisonFeatureValue::Observed { .. } => {}
            ComparisonFeatureValue::KnownAbsence { reason }
            | ComparisonFeatureValue::NotApplicable { reason }
            | ComparisonFeatureValue::Missing { reason } => {
                if !code(reason) {
                    return Err(feature_conflict("comparison_feature_reason"));
                }
            }
        }
        let mut own_family = false;
        for identity in &self.sources {
            let source = inventory
                .get(identity)
                .ok_or_else(|| feature_conflict("comparison_feature_reference"))?;
            source.validate_for(context)?;
            if source.fingerprint()? != *identity || !missing && source.known_at.at().is_none() {
                return Err(feature_conflict("comparison_feature_reference"));
            }
            own_family |= source.family == definition.family;
        }
        if !missing && !own_family {
            return Err(feature_conflict("comparison_feature_family"));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "comparison_features_tests.rs"]
mod tests;
