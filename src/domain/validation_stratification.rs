//! Original numeric coordinates only. Classification cannot establish source or Test authority.
use super::{
    comparison_features::ComparisonFeatureValue,
    error::{DomainError, Result},
    state_numeric as n,
    validation_release::ValidationStratification,
};
use rust_decimal::Decimal;
use serde::Serialize;

pub const VALIDATION_STRATIFICATION_VERSION: &str = "m4-validation-original-strata-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationStratumBand {
    Low,
    Middle,
    High,
    Unknown,
}

/// Parsed once per original day; no floating point or rounded mean enters a boundary decision.
pub struct ValidationStrataBoundaries {
    market: [Decimal; 2],
    liquidity: [Decimal; 2],
}
fn boundaries(raw: &[String; 2], nonnegative: bool) -> Result<[Decimal; 2]> {
    let result = [n::number(&raw[0])?, n::number(&raw[1])?];
    if result[0] >= result[1] || nonnegative && result[0] < Decimal::ZERO {
        return Err(DomainError::invalid(
            "validation_strata_boundaries",
            "strictly increasing boundaries; nonnegative liquidity in CNY required",
        ));
    }
    Ok(result)
}
fn band(value: Decimal, bounds: [Decimal; 2]) -> ValidationStratumBand {
    if value < bounds[0] {
        ValidationStratumBand::Low
    } else if value < bounds[1] {
        ValidationStratumBand::Middle
    } else {
        ValidationStratumBand::High
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationLiquidityClass {
    pub band: ValidationStratumBand,
    pub expected_members: usize,
    pub observed_members: usize,
    /// Present only for the complete original membership; this is not a rounded mean.
    pub exact_total_cny: Option<String>,
    pub reason: Option<String>,
    pub numerical_error: Option<DomainError>,
}
impl ValidationStrataBoundaries {
    pub fn new(policy: &ValidationStratification) -> Result<Self> {
        Ok(Self {
            market: boundaries(&policy.market_return_5_boundaries, false)?,
            liquidity: boundaries(&policy.member_mean_amount_cny_boundaries, true)?,
        })
    }
    pub fn market(&self, original: &ComparisonFeatureValue) -> Result<ValidationStratumBand> {
        match original {
            ComparisonFeatureValue::Observed { value } => Ok(band(n::number(value)?, self.market)),
            _ => Ok(ValidationStratumBand::Unknown),
        }
    }
    /// All original members, including missing amounts. Invalid observed decimals are rejected.
    pub fn liquidity(&self, amounts: &[Option<&str>]) -> Result<ValidationLiquidityClass> {
        if amounts.len() > super::episode_contract::EpisodeRules::baseline().max_members {
            return Err(DomainError::new(
                "capacity_exceeded",
                "validation_strata_members",
                "original member limit exceeded",
            ));
        }
        let mut values = Vec::with_capacity(amounts.len());
        for raw in amounts.iter().flatten() {
            let value = n::number(raw)?;
            if value < Decimal::ZERO {
                return Err(DomainError::invalid(
                    "validation_member_amount_cny",
                    "original amount must be nonnegative CNY",
                ));
            }
            values.push(value);
        }
        let mut result = ValidationLiquidityClass {
            band: ValidationStratumBand::Unknown,
            expected_members: amounts.len(),
            observed_members: values.len(),
            exact_total_cny: None,
            reason: None,
            numerical_error: None,
        };
        if amounts.is_empty() || values.len() != amounts.len() {
            result.reason = Some(
                if amounts.is_empty() {
                    "no_original_members"
                } else {
                    "incomplete_original_member_amounts"
                }
                .into(),
            );
            return Ok(result);
        }
        let calculation = || -> Result<(Decimal, ValidationStratumBand)> {
            let total = n::sum(values)?;
            let count = Decimal::from(amounts.len() as u64);
            let lower = n::product(self.liquidity[0], count)?;
            let upper = n::product(self.liquidity[1], count)?;
            Ok((total, band(total, [lower, upper])))
        };
        match calculation() {
            Ok((total, class)) => {
                result.exact_total_cny = Some(total.normalize().to_string());
                result.band = class;
            }
            Err(error) => {
                result.reason = Some("numerical_failure".into());
                result.numerical_error = Some(error);
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "validation_stratification_tests.rs"]
mod tests;
