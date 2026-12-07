//! Fixed primary families and exact Monte Carlo resolution; no observed inference or release grant.
use super::{
    error::{DomainError, Result},
    state_inputs::bounded_encoding,
    state_numeric::number,
    validation_rules::ValidationRules,
    validation_scope::{ValidationComponent, validate_id},
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationPrimaryLoss {
    MeanAbsoluteError,
    MeanSquaredError,
    Brier,
    LogLoss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationImprovementDirection {
    BaselineMinusCandidate,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ValidationHypothesisScope {
    MainTests {},
    ScenarioTest { scenario_id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationHypothesis {
    pub hypothesis_id: String,
    /// The protocol manifest supplies the exact target and the declared Test windows.
    pub scope: ValidationHypothesisScope,
    pub candidate: ValidationComponent,
    pub baseline: ValidationComponent,
    pub loss: ValidationPrimaryLoss,
    pub direction: ValidationImprovementDirection,
    pub minimum_improvement: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationHypothesisFamily {
    pub family_id: String,
    pub alpha: String,
    pub hypotheses: Vec<ValidationHypothesis>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationHypothesisPlan {
    pub confidence_level: String,
    pub families: Vec<ValidationHypothesisFamily>,
}

fn decimal(value: &str, field: &str) -> Result<Decimal> {
    number(value).map_err(|error| DomainError::new(&error.code, field, &error.reason))
}

fn open_probability(value: &str, field: &str) -> Result<Decimal> {
    let value = decimal(value, field)?;
    if value <= Decimal::ZERO || value >= Decimal::ONE {
        return Err(DomainError::invalid(
            field,
            "an explicit exact decimal strictly between zero and one is required",
        ));
    }
    Ok(value)
}

fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete hypothesis plan exceeds the registered budget",
    )
}

impl ValidationHypothesisPlan {
    /// Only intrinsic declarations are checked here. Actual scope/target binding is separate.
    pub fn validate(&self, rules: &ValidationRules) -> Result<()> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_request_bytes)
            .map_err(|_| capacity("validation_hypothesis_bytes"))?;
        open_probability(&self.confidence_level, "validation_confidence_level")?;
        if self.families.is_empty() {
            return Err(DomainError::invalid(
                "validation_families",
                "at least one explicit nonempty family is required",
            ));
        }
        if self.families.len() > rules.maximum_hypotheses {
            return Err(capacity("validation_families"));
        }
        let mut family_ids = BTreeSet::new();
        let mut hypothesis_ids = BTreeSet::new();
        let mut total = 0usize;
        for family in &self.families {
            validate_id(&family.family_id, "validation_family_id")?;
            if !family_ids.insert(&family.family_id) {
                return Err(DomainError::invalid(
                    "validation_family_id",
                    "family identities must be unique",
                ));
            }
            open_probability(&family.alpha, "validation_family_alpha")?;
            if family.hypotheses.is_empty() {
                return Err(DomainError::invalid(
                    "validation_hypotheses",
                    "a declared family cannot omit all its hypotheses",
                ));
            }
            total = total
                .checked_add(family.hypotheses.len())
                .ok_or_else(|| capacity("validation_hypotheses"))?;
            if total > rules.maximum_hypotheses {
                return Err(capacity("validation_hypotheses"));
            }
            for hypothesis in &family.hypotheses {
                validate_id(&hypothesis.hypothesis_id, "validation_hypothesis_id")?;
                if !hypothesis_ids.insert(&hypothesis.hypothesis_id) {
                    return Err(DomainError::invalid(
                        "validation_hypothesis_id",
                        "hypothesis identities must be unique across all families",
                    ));
                }
                if let ValidationHypothesisScope::ScenarioTest { scenario_id } = &hypothesis.scope {
                    validate_id(scenario_id, "validation_hypothesis_scenario")?;
                }
                if hypothesis.candidate == hypothesis.baseline {
                    return Err(DomainError::invalid(
                        "validation_hypothesis_contrast",
                        "candidate and baseline must be distinct original components",
                    ));
                }
                if decimal(
                    &hypothesis.minimum_improvement,
                    "validation_minimum_improvement",
                )? < Decimal::ZERO
                {
                    return Err(DomainError::invalid(
                        "validation_minimum_improvement",
                        "minimum loss improvement must be nonnegative in the original loss unit",
                    ));
                }
            }
        }
        Ok(())
    }

    /// Canonical order never changes family membership or discards an uncomputable hypothesis.
    pub fn normalized(&self, rules: &ValidationRules) -> Result<Self> {
        self.validate(rules)?;
        let mut result = self.clone();
        result.confidence_level = decimal(&self.confidence_level, "validation_confidence_level")?
            .normalize()
            .to_string();
        for family in &mut result.families {
            family.alpha = decimal(&family.alpha, "validation_family_alpha")?
                .normalize()
                .to_string();
            for hypothesis in &mut family.hypotheses {
                hypothesis.minimum_improvement = decimal(
                    &hypothesis.minimum_improvement,
                    "validation_minimum_improvement",
                )?
                .normalize()
                .to_string();
            }
            family
                .hypotheses
                .sort_by(|a, b| a.hypothesis_id.cmp(&b.hypothesis_id));
        }
        result
            .families
            .sort_by(|a, b| a.family_id.cmp(&b.family_id));
        Ok(result)
    }

    /// A resolution limit is retained as a diagnostic, not rejected or mistaken for no gain.
    pub fn resolutions(&self, rules: &ValidationRules) -> Result<Vec<ValidationFamilyResolution>> {
        let plan = self.normalized(rules)?;
        let denominator = rules
            .bootstrap_replicates
            .checked_add(1)
            .ok_or_else(arithmetic)?;
        plan.families
            .into_iter()
            .map(|family| {
                let alpha = open_probability(&family.alpha, "validation_family_alpha")?;
                let numerator = family.hypotheses.len().min(denominator);
                let permits = ratio_at_most_probability(numerator, denominator, alpha)?;
                Ok(ValidationFamilyResolution {
                    family_id: family.family_id,
                    family_size: family.hypotheses.len(),
                    bootstrap_replicates: rules.bootstrap_replicates,
                    minimum_adjusted_p_numerator: numerator,
                    minimum_adjusted_p_denominator: denominator,
                    alpha: family.alpha,
                    status: if permits {
                        ValidationResolutionStatus::PermitsRejection
                    } else {
                        ValidationResolutionStatus::InsufficientMonteCarloResolution
                    },
                })
            })
            .collect()
    }
}

/// Shared exact decision for declared resolution and observed Holm ratios, never display values.
pub(super) fn ratio_at_most_probability(
    numerator: usize,
    denominator: usize,
    alpha: Decimal,
) -> Result<bool> {
    if denominator == 0
        || numerator > denominator
        || alpha <= Decimal::ZERO
        || alpha >= Decimal::ONE
    {
        return Err(DomainError::invalid(
            "validation_exact_probability",
            "bounded ratio and open probability required",
        ));
    }
    let scale = 10u128.checked_pow(alpha.scale()).ok_or_else(arithmetic)?;
    let coefficient = u128::try_from(alpha.mantissa()).map_err(|_| arithmetic())?;
    let left = (numerator as u128)
        .checked_mul(scale)
        .ok_or_else(arithmetic)?;
    let right = coefficient
        .checked_mul(denominator as u128)
        .ok_or_else(arithmetic)?;
    Ok(left <= right)
}

fn arithmetic() -> DomainError {
    DomainError::new(
        "numeric_overflow",
        "validation_resolution",
        "exact Monte Carlo resolution comparison exceeds registered integer precision",
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationResolutionStatus {
    /// Does not imply observed rejection, independent samples or release eligibility.
    PermitsRejection,
    InsufficientMonteCarloResolution,
}

/// Computed from the complete declared family, never decoded from client eligibility flags.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationFamilyResolution {
    family_id: String,
    family_size: usize,
    bootstrap_replicates: usize,
    minimum_adjusted_p_numerator: usize,
    minimum_adjusted_p_denominator: usize,
    alpha: String,
    status: ValidationResolutionStatus,
}

impl ValidationFamilyResolution {
    pub fn family_id(&self) -> &str {
        &self.family_id
    }
    pub fn family_size(&self) -> usize {
        self.family_size
    }
    pub fn bootstrap_replicates(&self) -> usize {
        self.bootstrap_replicates
    }
    pub fn minimum_adjusted_p(&self) -> (usize, usize) {
        (
            self.minimum_adjusted_p_numerator,
            self.minimum_adjusted_p_denominator,
        )
    }
    pub fn alpha(&self) -> &str {
        &self.alpha
    }
    pub fn status(&self) -> ValidationResolutionStatus {
        self.status
    }
}

#[cfg(test)]
#[path = "validation_hypotheses_tests.rs"]
pub(crate) mod tests;
