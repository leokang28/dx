//! Probability-domain ln, certified by outward integer intervals rather than floating point.
use super::{
    error::{DomainError, Result},
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;

#[path = "validation_log_interval.rs"]
mod interval;
#[path = "validation_log_wide.rs"]
mod wide;
use interval::{Interval, Series};

const POLICY: &str = "bounded_scaled_integer_log_interval_v1";
const SCALE: i128 = 10i128.pow(28);
const MAX_ENDPOINT: i128 = 128 * SCALE;
const MAX_DENOMINATOR: i128 = 513 * SCALE;
const MAX_TERMS: usize = 256;
const MAX_REDUCTIONS: u32 = 94;
const OUTPUT_DIVISOR: i128 = 10i128.pow(16);

fn arithmetic() -> DomainError {
    DomainError::new(
        "numerical_failure",
        "probability_logarithm",
        "registered interval arithmetic or final rounding cannot be certified",
    )
}

/// Coefficients are decimal strings to preserve every internal i128 digit in JSON.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationProbabilityLog {
    pub policy: &'static str,
    pub probability: String,
    pub value: Option<String>,
    pub error: Option<DomainError>,
    pub interval_scale: u32,
    pub lower_coefficient: String,
    pub upper_coefficient: String,
    pub reductions: u32,
    pub terms: usize,
}

fn rounded(coefficient: i128) -> Result<i128> {
    if !(-MAX_ENDPOINT..=MAX_ENDPOINT).contains(&coefficient) {
        return Err(arithmetic());
    }
    let absolute = coefficient.unsigned_abs();
    let divisor = OUTPUT_DIVISOR as u128;
    let (q, r) = (absolute / divisor, absolute % divisor);
    let up = r * 2 > divisor || r * 2 == divisor && q % 2 == 1;
    let result = i128::try_from(q + u128::from(up)).map_err(|_| arithmetic())?;
    Ok(if coefficient < 0 { -result } else { result })
}

fn result(
    probability: Decimal,
    loss: Interval,
    reductions: u32,
    terms: usize,
) -> Result<ValidationProbabilityLog> {
    let lower = rounded(loss.lower)?;
    let upper = rounded(loss.upper)?;
    let value = if lower == upper {
        Some(
            Decimal::try_from_i128_with_scale(-lower, 12)
                .map_err(|_| arithmetic())?
                .normalize()
                .to_string(),
        )
    } else {
        None
    };
    Ok(ValidationProbabilityLog {
        policy: POLICY,
        probability: probability.normalize().to_string(),
        error: value.is_none().then(arithmetic),
        value,
        interval_scale: 28,
        lower_coefficient: (-loss.upper).to_string(),
        upper_coefficient: (-loss.lower).to_string(),
        reductions,
        terms,
    })
}

/// Reuses one complete 256-term ln2 interval; no process-global mutable numeric cache.
#[derive(Clone)]
pub struct ProbabilityLogContext {
    ln2: Interval,
}
impl ProbabilityLogContext {
    pub fn new<E: From<DomainError>>(
        rules: &ValidationRules,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<Self, E> {
        check()?;
        rules.validate()?;
        let mut series = Series::new(2 * SCALE)?;
        let mut ln2 = Interval::new(0, 0)?;
        for _ in 0..MAX_TERMS {
            check()?;
            ln2 = series.next()?;
        }
        check()?;
        Ok(Self { ln2 })
    }
    /// Requires an exact supported Decimal in(0,1]. Infinite losses at p=0 belong to scoring.
    /// Cancellation preserves its caller's error type; ambiguity returns a retained interval.
    pub fn ln<E: From<DomainError>>(
        &self,
        probability: Decimal,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<ValidationProbabilityLog, E> {
        check()?;
        if probability <= Decimal::ZERO || probability > Decimal::ONE {
            return Err(DomainError::invalid(
                "probability_logarithm",
                "exact probability in(0,1] required",
            )
            .into());
        }
        if probability == Decimal::ONE {
            let output = result(probability, Interval::new(0, 0)?, 0, 0)?;
            check()?;
            return Ok(output);
        }
        let mut m = probability
            .mantissa()
            .checked_mul(10i128.pow(28 - probability.scale()))
            .ok_or_else(arithmetic)?;
        let mut reductions = 0;
        while m < SCALE {
            check()?;
            if reductions >= MAX_REDUCTIONS {
                return Err(arithmetic().into());
            }
            m = m.checked_mul(2).ok_or_else(arithmetic)?;
            reductions += 1;
        }
        let multiple = self.ln2.scale(reductions)?;
        let mut series = Series::new(m)?;
        for _ in 0..MAX_TERMS {
            check()?;
            let difference = multiple.subtract(series.next()?)?;
            // -ln(p)>=0 follows from p<=1; never clip an unjustified numeric value.
            let loss = Interval::new(difference.lower.max(0), difference.upper)?;
            if rounded(loss.lower)? == rounded(loss.upper)? || series.terms == MAX_TERMS {
                let output = result(probability, loss, reductions, series.terms)?;
                check()?;
                return Ok(output);
            }
        }
        Err(arithmetic().into())
    }
}

#[cfg(test)]
#[path = "validation_logarithm_tests.rs"]
mod tests;
