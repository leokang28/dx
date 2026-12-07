//! A one-sided centered test of the original paired loss, using complete immutable batches.
use super::{
    SCRATCH, ValidationIntervalAccumulator, ValidationIntervalResult, ValidationIntervalSelection,
    ValidationIntervalStatus, bytes, tick,
};
use crate::domain::{
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::{conflict, encoded_size},
    state_numeric::{arithmetic, divide, number, store},
    validation_hypotheses::{ValidationImprovementDirection, ValidationPrimaryLoss},
    validation_rules::ValidationRules,
    validation_weighted_additive::ValidationAdditiveKind,
};
use rust_decimal::Decimal;
use serde::Serialize;
use std::cmp::Ordering;

const VERSION: &str = "m4-validation-centered-paired-test-v1";
const CONDITION: &str = "D_star - D_hat >= D_hat - minimum_improvement";

/// The original unreduced Monte Carlo ratio. Only the integer pair is decision authority.
#[derive(Debug, Serialize)]
pub struct ValidationMonteCarloP {
    numerator: usize,
    denominator: usize,
    display: String,
}
impl ValidationMonteCarloP {
    pub fn numerator(&self) -> usize {
        self.numerator
    }
    pub fn denominator(&self) -> usize {
        self.denominator
    }
    pub fn display(&self) -> &str {
        &self.display
    }
}
#[derive(Debug, Serialize)]
pub struct ValidationPairedExceedances {
    pub strictly_greater: usize,
    pub equal: usize,
    pub total: usize,
}
/// Mathematical inference only. Actual registered source/target/ownership and release are separate.
/// No mutable accessor or deserialization can supply a manufactured successful test to Holm.
#[derive(Debug, Serialize)]
pub struct ValidationPairedTestResult {
    version: &'static str,
    p_value_policy: String,
    loss: ValidationPrimaryLoss,
    direction: ValidationImprovementDirection,
    minimum_improvement: String,
    exceedance_condition: &'static str,
    approximate: bool,
    interval: ValidationIntervalResult,
    exceedances: Option<ValidationPairedExceedances>,
    raw_p: Option<ValidationMonteCarloP>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationPairedTestResult {
    pub fn interval(&self) -> &ValidationIntervalResult {
        &self.interval
    }
    pub fn status(&self) -> ValidationIntervalStatus {
        self.interval.status
    }
    pub fn loss(&self) -> ValidationPrimaryLoss {
        self.loss
    }
    pub fn minimum_improvement(&self) -> &str {
        &self.minimum_improvement
    }
    pub fn raw_p(&self) -> Option<&ValidationMonteCarloP> {
        self.raw_p.as_ref()
    }
    pub fn exceedances(&self) -> Option<&ValidationPairedExceedances> {
        self.exceedances.as_ref()
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
}

/// Compare D* + minimum - D - D with zero without any Decimal subtraction/rounding.
/// Four 96-bit integer parts fit i128; four signed fractional parts at scale28 also fit.
/// Carry once, leaving an absolute fractional remainder below one before comparing the sign.
fn centered_order(draw: Decimal, point: Decimal, minimum: Decimal) -> Result<Ordering> {
    const UNIT: i128 = 10i128.pow(28);
    let mut integer = 0i128;
    let mut fraction = 0i128;
    for value in [draw, minimum, -point, -point] {
        let unit = 10i128.pow(value.scale());
        let coefficient = value.mantissa();
        integer = integer
            .checked_add(coefficient / unit)
            .ok_or_else(arithmetic)?;
        fraction = fraction
            .checked_add(
                (coefficient % unit)
                    .checked_mul(UNIT / unit)
                    .ok_or_else(arithmetic)?,
            )
            .ok_or_else(arithmetic)?;
    }
    integer = integer
        .checked_add(fraction / UNIT)
        .ok_or_else(arithmetic)?;
    fraction %= UNIT;
    Ok(if integer == 0 {
        fraction.cmp(&0)
    } else {
        integer.cmp(&0)
    })
}

impl ValidationIntervalAccumulator {
    /// Reuses the original complete interval proof; never accepts the public interval JSON.
    /// The caller must bind these declared parameters to the actual registered protocol at6.18.
    pub fn finish_paired_test<E: From<DomainError>>(
        &self,
        loss: ValidationPrimaryLoss,
        minimum_improvement: &str,
        previous_visits: usize,
        reserved: usize,
        check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
    ) -> std::result::Result<ValidationPairedTestResult, E> {
        check()?;
        let expected = match loss {
            ValidationPrimaryLoss::MeanAbsoluteError => ValidationAdditiveKind::AbsoluteError,
            ValidationPrimaryLoss::MeanSquaredError => ValidationAdditiveKind::SquaredError,
            ValidationPrimaryLoss::Brier => ValidationAdditiveKind::Brier,
            ValidationPrimaryLoss::LogLoss => ValidationAdditiveKind::LogLoss,
        };
        if self.selection != ValidationIntervalSelection::PairedImprovement
            || self.additive_kind != Some(expected)
        {
            return Err(DomainError::new(
                "unsupported_hypothesis",
                "validation_paired_loss",
                "primary test requires the matching original paired additive loss",
            )
            .into());
        }
        let minimum = number(minimum_improvement)?.normalize();
        if minimum < Decimal::ZERO {
            return Err(DomainError::invalid(
                "validation_minimum_improvement",
                "registered minimum improvement must be nonnegative",
            )
            .into());
        }
        let rules = ValidationRules::baseline();
        // Additional output metadata lives alongside the interval's own bounded workspace.
        let interval = self.finish(previous_visits, bytes(&[reserved, SCRATCH])?, check)?;
        let mut visits = interval.reference_visits();
        let (exceedances, raw_p) = if interval.status == ValidationIntervalStatus::Computed {
            let point = number(
                interval
                    .point
                    .value
                    .as_deref()
                    .ok_or_else(|| conflict("validation_paired_point"))?,
            )?;
            let mut greater = 0usize;
            let mut equal = 0usize;
            for row in &interval.observations {
                tick(&mut visits, check)?;
                let value = number(
                    row.value
                        .as_deref()
                        .ok_or_else(|| conflict("validation_paired_replicate"))?,
                )?;
                match centered_order(value, point, minimum)? {
                    Ordering::Greater => greater += 1,
                    Ordering::Equal => equal += 1,
                    Ordering::Less => {}
                }
            }
            let total = greater + equal;
            let numerator = total + 1;
            let denominator = rules.bootstrap_replicates + 1;
            (
                Some(ValidationPairedExceedances {
                    strictly_greater: greater,
                    equal,
                    total,
                }),
                Some(ValidationMonteCarloP {
                    numerator,
                    denominator,
                    display: store(divide(
                        Decimal::from(numerator),
                        Decimal::from(denominator),
                    )?),
                }),
            )
        } else {
            // No success-only subset, invented p=1, or p=0. Holm supplies a separate work p.
            (None, None)
        };
        let retained = bytes(&[interval.retained_bytes(), SCRATCH])?;
        bytes(&[reserved, self.retained, retained])?;
        let mut out = ValidationPairedTestResult {
            version: VERSION,
            p_value_policy: rules.p_value_policy,
            loss,
            direction: ValidationImprovementDirection::BaselineMinusCandidate,
            minimum_improvement: minimum.to_string(),
            exceedance_condition: CONDITION,
            approximate: true,
            interval,
            exceedances,
            raw_p,
            content_hash: String::new(),
            retained,
            reference_visits: 0,
        };
        let encoded = encoded_size(&out, rules.maximum_frozen_bytes)?;
        // The nested original point/error and all1024 observations also occupy the hash JSON tree.
        bytes(&[reserved, self.retained, retained, encoded, encoded, encoded])?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.reference_visits = visits;
        check()?;
        Ok(out)
    }
}

#[cfg(test)]
#[path = "validation_paired_test_tests.rs"]
mod tests;
