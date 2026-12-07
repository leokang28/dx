//! Calibration quantity support only; actual group provenance and release permission are separate.
use super::{
    error::{DomainError, Result},
    validation_pav::{ValidationPavFit, ValidationPavStatus},
    validation_release::ValidationSupportThresholds,
    validation_rules::ValidationRules,
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationCalibrationSupportStatus {
    Supported,
    Insufficient,
    NotApplicable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationCalibrationSupportDimension {
    Samples,
    CombinedGroups,
    PositiveSamples,
    NegativeSamples,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationCalibrationShortfall {
    pub dimension: ValidationCalibrationSupportDimension,
    pub actual: usize,
    pub minimum: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationCalibrationSupport {
    pub status: ValidationCalibrationSupportStatus,
    /// No eligible samples, either single class, and no event retain their original distinct facts.
    pub fit_status: ValidationPavStatus,
    pub thresholds: ValidationSupportThresholds,
    pub eligible_samples: usize,
    pub combined_groups: usize,
    pub positive_samples: usize,
    pub negative_samples: usize,
    pub shortfalls: Vec<ValidationCalibrationShortfall>,
}

/// The application must establish the complete original dependency counts before using this rule.
pub(crate) fn assess_calibration_support(
    fit: &ValidationPavFit,
    combined_groups: usize,
    thresholds: &ValidationSupportThresholds,
    rules: &ValidationRules,
) -> Result<ValidationCalibrationSupport> {
    thresholds.validate_calibration(rules)?;
    let samples = fit.eligible_samples();
    if samples > rules.maximum_samples
        || combined_groups > samples
        || (combined_groups == 0) != (samples == 0)
        || fit.positive_samples().checked_add(fit.negative_samples()) != Some(samples)
    {
        return Err(DomainError::new(
            "context_conflict",
            "validation_calibration_support_counts",
            "complete original Calibration sample, class and dependency counts required",
        ));
    }
    let mut result = ValidationCalibrationSupport {
        status: ValidationCalibrationSupportStatus::NotApplicable,
        fit_status: fit.status(),
        thresholds: thresholds.clone(),
        eligible_samples: samples,
        combined_groups,
        positive_samples: fit.positive_samples(),
        negative_samples: fit.negative_samples(),
        shortfalls: Vec::with_capacity(4),
    };
    if fit.status() == ValidationPavStatus::NotApplicable {
        return Ok(result);
    }
    use ValidationCalibrationSupportDimension::*;
    for (dimension, actual, minimum) in [
        (Samples, samples, thresholds.minimum_samples),
        (CombinedGroups, combined_groups, thresholds.minimum_groups),
        (
            PositiveSamples,
            fit.positive_samples(),
            thresholds.minimum_positive_samples,
        ),
        (
            NegativeSamples,
            fit.negative_samples(),
            thresholds.minimum_negative_samples,
        ),
    ] {
        if actual < minimum {
            result.shortfalls.push(ValidationCalibrationShortfall {
                dimension,
                actual,
                minimum,
            });
        }
    }
    result.status = if fit.status() == ValidationPavStatus::Fitted && result.shortfalls.is_empty() {
        ValidationCalibrationSupportStatus::Supported
    } else {
        ValidationCalibrationSupportStatus::Insufficient
    };
    Ok(result)
}

#[cfg(test)]
#[path = "validation_calibration_support_tests.rs"]
pub(crate) mod tests;
