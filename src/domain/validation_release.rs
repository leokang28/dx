//! Explicit release criteria only. Actual support, strata and research eligibility are not inferred.
use super::{
    comparison_rules::ComparisonThreshold,
    error::{DomainError, Result},
    research_request::{ResearchResponse, ResearchTarget},
    state_inputs::bounded_encoding,
    state_numeric::number,
    validation_hypotheses::ValidationPrimaryLoss,
    validation_rules::ValidationRules,
    validation_scope::validate_id,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationSupportThresholds {
    pub minimum_samples: usize,
    pub minimum_groups: usize,
    pub minimum_positive_samples: usize,
    pub minimum_negative_samples: usize,
}

impl ValidationSupportThresholds {
    pub(super) fn validate_calibration(&self, rules: &ValidationRules) -> Result<()> {
        rules.validate()?;
        self.validate(
            rules.maximum_samples,
            rules,
            "validation_calibration_support",
        )
    }

    fn validate(&self, maximum: usize, rules: &ValidationRules, field: &str) -> Result<()> {
        if self.minimum_samples < rules.minimum_samples
            || self.minimum_groups < rules.minimum_groups
            || self.minimum_positive_samples < rules.minimum_positive_samples
            || self.minimum_negative_samples < rules.minimum_negative_samples
        {
            return Err(DomainError::invalid(
                field,
                "declared support cannot be below registered engineering minima",
            ));
        }
        // These are independent lower bounds. A larger group/class minimum raises effective support.
        let classes = self
            .minimum_positive_samples
            .checked_add(self.minimum_negative_samples)
            .ok_or_else(|| capacity(field))?;
        if self.minimum_samples > maximum || self.minimum_groups > maximum || classes > maximum {
            return Err(capacity(field));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ValidationEventDefinition {
    NotApplicable {},
    BinaryResponse {},
    ContinuousEvent { threshold: ComparisonThreshold },
}

impl ValidationEventDefinition {
    pub fn validate_loss(
        &self,
        loss: ValidationPrimaryLoss,
        target: &ResearchTarget,
    ) -> Result<()> {
        target.validate()?;
        let continuous = matches!(target.response, ResearchResponse::Continuous {});
        let event_present = match self {
            Self::BinaryResponse {} if !continuous => true,
            Self::NotApplicable {} if continuous => false,
            Self::ContinuousEvent { threshold } if continuous => {
                threshold.value()?;
                true
            }
            _ => {
                return Err(DomainError::invalid(
                    "validation_event",
                    "event declaration must match the original response kind",
                ));
            }
        };
        let compatible = match loss {
            ValidationPrimaryLoss::MeanAbsoluteError | ValidationPrimaryLoss::MeanSquaredError => {
                continuous
            }
            ValidationPrimaryLoss::Brier | ValidationPrimaryLoss::LogLoss => event_present,
        };
        if !compatible {
            return Err(DomainError::invalid(
                "validation_loss_target",
                "continuous loss requires an original continuous response; probability loss requires a declared original binary event",
            ));
        }
        Ok(())
    }

    pub(crate) fn normalized(&self) -> Result<Self> {
        match self {
            Self::ContinuousEvent { threshold } => Ok(Self::ContinuousEvent {
                threshold: threshold.normalized()?,
            }),
            _ => Ok(self.clone()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationRequiredStratum {
    MarketLow,
    MarketMiddle,
    MarketHigh,
    LiquidityLow,
    LiquidityMiddle,
    LiquidityHigh,
    /// The complete original classification dimension, never a selected winning category.
    HistoricalRegime,
    HistoricalIndustry,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationStratification {
    /// Original complete-market B2 five-session coordinate return, not a current market label.
    pub market_return_5_boundaries: [String; 2],
    /// Candidate-day mean amount of all original frozen members, in CNY; missing is unknown.
    pub member_mean_amount_cny_boundaries: [String; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationReleaseConditions {
    pub calibration: ValidationSupportThresholds,
    pub evaluation: ValidationSupportThresholds,
    pub maximum_unknown_label_ratio: String,
    pub maximum_missing_prediction_ratio: String,
    pub maximum_calibration_error: String,
    pub maximum_single_group_share: String,
    pub event: ValidationEventDefinition,
    pub primary_loss: ValidationPrimaryLoss,
    pub required_hypothesis_ids: Vec<String>,
    pub required_scenario_ids: Vec<String>,
    pub stratification: ValidationStratification,
    pub required_strata: Vec<ValidationRequiredStratum>,
}

fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "declared release conditions exceed the registered capacity",
    )
}

fn decimal(value: &str, field: &str) -> Result<Decimal> {
    number(value).map_err(|e| DomainError::new(&e.code, field, &e.reason))
}

fn ids(values: &[String], maximum: usize, field: &str) -> Result<()> {
    if values.is_empty() {
        return Err(DomainError::invalid(
            field,
            "explicit nonempty required identities are mandatory",
        ));
    }
    if values.len() > maximum {
        return Err(capacity(field));
    }
    let mut seen = BTreeSet::new();
    for value in values {
        validate_id(value, field)?;
        if !seen.insert(value) {
            return Err(DomainError::invalid(
                field,
                "required identities cannot repeat",
            ));
        }
    }
    Ok(())
}

impl ValidationReleaseConditions {
    pub fn validate(&self, rules: &ValidationRules) -> Result<()> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_request_bytes)
            .map_err(|_| capacity("validation_release_bytes"))?;
        self.calibration.validate(
            rules.maximum_samples,
            rules,
            "validation_calibration_support",
        )?;
        self.evaluation.validate(
            rules.maximum_total_samples,
            rules,
            "validation_evaluation_support",
        )?;
        for (raw, field, positive) in [
            (
                &self.maximum_unknown_label_ratio,
                "validation_unknown_ratio",
                false,
            ),
            (
                &self.maximum_missing_prediction_ratio,
                "validation_missing_prediction_ratio",
                false,
            ),
            (
                &self.maximum_calibration_error,
                "validation_calibration_error",
                false,
            ),
            (
                &self.maximum_single_group_share,
                "validation_group_share",
                true,
            ),
        ] {
            let value = decimal(raw, field)?;
            if value < Decimal::ZERO || value > Decimal::ONE || positive && value == Decimal::ZERO {
                return Err(DomainError::invalid(
                    field,
                    "exact ratio must be in [0,1], with strictly positive maximum group share",
                ));
            }
        }
        if let ValidationEventDefinition::ContinuousEvent { threshold } = &self.event {
            threshold.value()?;
        }
        ids(
            &self.required_hypothesis_ids,
            rules.maximum_hypotheses,
            "validation_required_hypotheses",
        )?;
        ids(
            &self.required_scenario_ids,
            rules.maximum_scenarios,
            "validation_required_scenarios",
        )?;
        for (bounds, field, nonnegative) in [
            (
                &self.stratification.market_return_5_boundaries,
                "validation_market_boundaries",
                false,
            ),
            (
                &self.stratification.member_mean_amount_cny_boundaries,
                "validation_liquidity_boundaries",
                true,
            ),
        ] {
            let lower = decimal(&bounds[0], field)?;
            let upper = decimal(&bounds[1], field)?;
            if lower >= upper || nonnegative && lower < Decimal::ZERO {
                return Err(DomainError::invalid(
                    field,
                    "strictly increasing exact boundaries required; liquidity amounts must be nonnegative CNY",
                ));
            }
        }
        let strata: BTreeSet<_> = self.required_strata.iter().copied().collect();
        use ValidationRequiredStratum as S;
        if strata.len() != self.required_strata.len()
            || ![S::MarketLow, S::MarketMiddle, S::MarketHigh]
                .iter()
                .any(|s| strata.contains(s))
            || ![S::LiquidityLow, S::LiquidityMiddle, S::LiquidityHigh]
                .iter()
                .any(|s| strata.contains(s))
        {
            return Err(DomainError::invalid(
                "validation_required_strata",
                "distinct required strata must include a market band and a liquidity band",
            ));
        }
        Ok(())
    }

    pub fn normalized(&self, rules: &ValidationRules) -> Result<Self> {
        self.validate(rules)?;
        let mut result = self.clone();
        for value in [
            &mut result.maximum_unknown_label_ratio,
            &mut result.maximum_missing_prediction_ratio,
            &mut result.maximum_calibration_error,
            &mut result.maximum_single_group_share,
        ] {
            *value = number(value)?.normalize().to_string();
        }
        for bounds in [
            &mut result.stratification.market_return_5_boundaries,
            &mut result.stratification.member_mean_amount_cny_boundaries,
        ] {
            for value in bounds {
                *value = number(value)?.normalize().to_string();
            }
        }
        result.event = self.event.normalized()?;
        result.required_hypothesis_ids.sort();
        result.required_scenario_ids.sort();
        result.required_strata.sort();
        Ok(result)
    }
}
