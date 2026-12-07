//! Owned calibration rule evidence. Actual source/model provenance is bound by the application.
use super::{
    comparison_trigger::ComparisonTriggerPolicy,
    error::{DomainError, Result},
    policy::content_hash,
    research_lineage::capacity,
    research_request::ResearchResponse,
    state_inputs::{conflict, encoded_size},
    validation_calibration_support::{
        ValidationCalibrationSupport, ValidationCalibrationSupportStatus,
        assess_calibration_support,
    },
    validation_pav::ValidationPavFit,
    validation_release::{ValidationEventDefinition, ValidationReleaseConditions},
    validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-calibration-rule-v1";
const SCRATCH: usize = 32 * 1024;
type Check<'a, E> = &'a (dyn Fn() -> std::result::Result<(), E> + Sync);

/// Captured only after replaying support against the immutable original fit. Not physical permission.
/// ```compile_fail
/// let _: dx::domain::validation_calibration_rule::ValidationCalibrationRule = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn alter(p: &mut dx::domain::validation_calibration_rule::ValidationCalibrationRule) { p.assessment().eligible_samples = 0; }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationCalibrationRule {
    version: &'static str,
    policy: ComparisonTriggerPolicy,
    numeric_fit_hash: String,
    assessment: ValidationCalibrationSupport,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationCalibrationRule {
    /// Reservation covers other live materials; the original fit and output share the same bound.
    pub fn capture<E: From<DomainError>>(
        fit: &ValidationPavFit,
        original: &ValidationCalibrationSupport,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_, E>,
    ) -> std::result::Result<Self, E> {
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        let rules = ValidationRules::baseline();
        let held = space(&[reserved, fit.retained_bytes(), SCRATCH])?;
        let again = assess_calibration_support(
            fit,
            original.combined_groups,
            &original.thresholds,
            &rules,
        )?;
        if &again != original {
            return Err(conflict("validation_calibration_rule_original_support").into());
        }
        let encoded = encoded_size(
            &(fit.original_policy(), fit.content_hash(), original),
            rules.maximum_frozen_bytes,
        )?;
        space(&[held, encoded, encoded, encoded, encoded, SCRATCH])?;
        tick(&mut visits, check)?;
        let mut result = Self {
            version: VERSION,
            policy: fit.original_policy().clone(),
            numeric_fit_hash: fit.content_hash().into(),
            assessment: again,
            content_hash: String::new(),
            retained: 0,
            visits: 0,
        };
        let output = encoded_size(&result, rules.maximum_frozen_bytes)?;
        space(&[held, output, output, output, SCRATCH])?;
        tick(&mut visits, check)?;
        result.content_hash = content_hash(&(VERSION, &result))?;
        result.retained = space(&[output, SCRATCH])?;
        result.visits = visits;
        check()?;
        Ok(result)
    }
    pub fn original_policy(&self) -> &ComparisonTriggerPolicy {
        &self.policy
    }
    pub fn numeric_fit_hash(&self) -> &str {
        &self.numeric_fit_hash
    }
    pub fn assessment(&self) -> &ValidationCalibrationSupport {
        &self.assessment
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

/// Both original-fit and captured-rule conclusion paths use this exact event/threshold contract.
pub(crate) fn validate_calibration_conditions(
    policy: &ComparisonTriggerPolicy,
    original: &ValidationCalibrationSupport,
    conditions: &ValidationReleaseConditions,
) -> Result<()> {
    let original_event = match &policy.target().response {
        ResearchResponse::Binary { .. } => ValidationEventDefinition::BinaryResponse {},
        ResearchResponse::Continuous {} => policy.outcome_event().map_or(
            ValidationEventDefinition::NotApplicable {},
            |threshold| ValidationEventDefinition::ContinuousEvent {
                threshold: threshold.clone(),
            },
        ),
    };
    if original_event != conditions.event {
        return Err(conflict("validation_conclusion_calibration_event"));
    }
    conditions
        .event
        .validate_loss(conditions.primary_loss, policy.target())?;
    if original.thresholds != conditions.calibration {
        return Err(conflict("validation_conclusion_calibration_conditions"));
    }
    let event = !matches!(
        conditions.event,
        ValidationEventDefinition::NotApplicable {}
    );
    if event == (original.status == ValidationCalibrationSupportStatus::NotApplicable) {
        return Err(conflict("validation_conclusion_calibration_event"));
    }
    Ok(())
}

fn space(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, part| {
        n.checked_add(*part)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_calibration_rule_bytes"))
    })
}
fn tick<E: From<DomainError>>(
    visits: &mut usize,
    check: Check<'_, E>,
) -> std::result::Result<(), E> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_calibration_rule_visits"))?;
    Ok(())
}

#[cfg(test)]
#[path = "validation_calibration_rule_tests.rs"]
mod tests;
