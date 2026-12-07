//! Quantity qualification of one actual original Calibration; never a probability release grant.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_calibration::{ValidationCalibrationGroupCounts, ValidationCalibrationPopulation},
    validation_cohorts::{ValidationEvaluationPurpose, ValidationSideCounts},
};
use crate::domain::{
    episode_contract::digest,
    policy::content_hash,
    research_request::ResearchTrack,
    state_inputs::conflict,
    validation_calibration_support::{
        ValidationCalibrationSupport, ValidationCalibrationSupportStatus,
        assess_calibration_support,
    },
    validation_pav::ValidationPavFit,
    validation_release::ValidationSupportThresholds,
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-calibration-support-v1";
const SCRATCH: usize = 32 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

/// Only the actual completed Calibration constructs this object. No JSON or declared count input.
/// ```compile_fail
/// let _: dx::application::validation_calibration_support::ValidationCalibrationQualification<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationCalibrationQualification<'a> {
    version: &'static str,
    source_hash: &'a str,
    original_models_hash: &'a str,
    track: ResearchTrack,
    component: ValidationComponent,
    calibration_hash: &'a str,
    calibration_input_hash: &'a str,
    numeric_fit_hash: &'a str,
    original_calibration_counts: &'a ValidationSideCounts,
    assessment: ValidationCalibrationSupport,
    content_hash: String,
    #[serde(skip)]
    calibration: &'a ValidationCalibrationPopulation,
}
impl<'a> ValidationCalibrationQualification<'a> {
    pub fn calibration(&self) -> &'a ValidationCalibrationPopulation {
        self.calibration
    }
    pub fn assessment(&self) -> &ValidationCalibrationSupport {
        &self.assessment
    }
    /// Adequate quantity support only. Source eligibility, Test performance and release gates remain.
    pub fn supported_fit(&self) -> Option<&'a ValidationPavFit> {
        (self.assessment.status == ValidationCalibrationSupportStatus::Supported)
            .then(|| self.calibration.fit())
    }
    pub fn original_calibration_counts(&self) -> &ValidationSideCounts {
        self.original_calibration_counts
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Includes the borrowed Calibration and this result; all other live materials are caller-owned.
    pub fn retained_bytes(&self) -> usize {
        self.calibration.retained_bytes() + SCRATCH
    }
}

/// Caller reservation includes origin/models/source, current pages and other live results.
/// ```compile_fail
/// use dx::{application::validation_calibration_support::qualify_validation_calibration,
/// domain::{validation_pav::ValidationPavFit, validation_release::ValidationSupportThresholds, validation_rules::ValidationRules}};
/// fn bypass(fit: &ValidationPavFit, thresholds: &ValidationSupportThresholds) {
///     let _ = qualify_validation_calibration(fit, thresholds, &ValidationRules::baseline(), 0, &|| Ok(()));
/// }
/// ```
pub fn qualify_validation_calibration<'a>(
    calibration: &'a ValidationCalibrationPopulation,
    thresholds: &ValidationSupportThresholds,
    rules: &ValidationRules,
    extra_reserved: usize,
    check: Check<'_>,
) -> Result<ValidationCalibrationQualification<'a>> {
    check()?;
    rules.validate()?;
    budget(
        rules.maximum_frozen_bytes,
        &[extra_reserved, calibration.retained_bytes(), 3 * SCRATCH],
    )?;
    let counts = calibration
        .purposes()
        .get(&ValidationEvaluationPurpose::CalibrationFit)
        .ok_or_else(|| conflict("validation_calibration_support_purpose"))?;
    let assessment = assess_original_calibration(
        calibration.fit(),
        counts,
        calibration.combined_groups(),
        thresholds,
        rules,
        check,
    )?;
    let mut result = ValidationCalibrationQualification {
        version: VERSION,
        source_hash: calibration.scan().source_hash(),
        original_models_hash: calibration.original_models_hash(),
        track: calibration.track(),
        component: calibration.component(),
        calibration_hash: calibration.content_hash(),
        calibration_input_hash: calibration.calibration_input_hash(),
        numeric_fit_hash: calibration.fit().content_hash(),
        original_calibration_counts: counts,
        assessment,
        content_hash: String::new(),
        calibration,
    };
    let encoded = size(&result, rules.maximum_frozen_bytes)?;
    budget(
        rules.maximum_frozen_bytes,
        &[
            extra_reserved,
            result.retained_bytes(),
            encoded,
            encoded,
            SCRATCH,
        ],
    )?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    check()?;
    Ok(result)
}

fn assess_original_calibration(
    fit: &ValidationPavFit,
    counts: &ValidationSideCounts,
    groups: &BTreeMap<String, ValidationCalibrationGroupCounts>,
    thresholds: &ValidationSupportThresholds,
    rules: &ValidationRules,
    check: Check<'_>,
) -> Result<ValidationCalibrationSupport> {
    check()?;
    if counts.registered > rules.maximum_samples
        || counts.eligible_events > counts.registered
        || groups.len() > counts.eligible_events
        || fit.eligible_samples() != counts.eligible_events
    {
        return Err(conflict("validation_calibration_support_original_counts").into());
    }
    let (mut samples, mut positive) = (0usize, 0usize);
    for (id, group) in groups {
        check()?;
        if !digest(id)
            || group.samples == 0
            || group.samples > rules.maximum_samples
            || group.positive > group.samples
        {
            return Err(conflict("validation_calibration_support_dependency_group").into());
        }
        samples = samples
            .checked_add(group.samples)
            .filter(|n| *n <= rules.maximum_samples)
            .ok_or_else(|| conflict("validation_calibration_support_dependency_total"))?;
        positive = positive
            .checked_add(group.positive)
            .ok_or_else(|| conflict("validation_calibration_support_dependency_total"))?;
    }
    if samples != fit.eligible_samples() || positive != fit.positive_samples() {
        return Err(conflict("validation_calibration_support_dependency_total").into());
    }
    let result = assess_calibration_support(fit, groups.len(), thresholds, rules)?;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_calibration_support_tests.rs"]
mod tests;
