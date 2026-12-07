//! Original mathematical interval/family gates. Physical scope and release authority are separate.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    research_lineage::capacity,
    state_inputs::{conflict, encoded_size},
    state_numeric::number,
    validation_holm::{
        ValidationHolmConclusion, ValidationHolmEvidenceSummary, ValidationHolmHypothesisResult,
        ValidationHolmObservation, ValidationHolmResult,
    },
    validation_hypotheses::{ValidationHypothesis, ValidationHypothesisPlan},
    validation_interval::{
        ValidationIntervalCounts, ValidationIntervalPoint, ValidationIntervalSelection,
        ValidationIntervalStatus, ValidationIntervalSupport, ValidationIntervalValueStatus,
        ValidationPairedTestResult, ValidationPercentileBounds,
    },
    validation_release::ValidationReleaseConditions,
    validation_rules::ValidationRules,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-release-inference-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a, E> = &'a (dyn Fn() -> std::result::Result<(), E> + Sync);

fn space(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, part| {
        n.checked_add(*part)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_release_inference_bytes"))
    })
}
fn bytes(value: &impl Serialize) -> Result<usize> {
    encoded_size(value, ValidationRules::baseline().maximum_frozen_bytes)
}
fn tick<E: From<DomainError>>(
    visits: &mut usize,
    check: Check<'_, E>,
) -> std::result::Result<(), E> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_release_inference_visits"))?;
    Ok(())
}
fn normalize<E: From<DomainError>>(
    declared: &ValidationHypothesisPlan,
    visits: &mut usize,
    check: Check<'_, E>,
) -> std::result::Result<ValidationHypothesisPlan, E> {
    let plan = declared.normalized(&ValidationRules::baseline())?;
    for family in &plan.families {
        tick(visits, check)?;
        for _ in &family.hypotheses {
            tick(visits, check)?;
        }
    }
    Ok(plan)
}

/// Complete interval diagnostics and immutable roots; original1024 rows remain in the paired result.
#[derive(Debug, Serialize)]
pub struct ValidationInferenceInterval {
    pub paired_test_hash: String,
    pub interval_hash: String,
    pub scope_hash: String,
    pub groups_hash: String,
    pub input_hash: String,
    pub seed: String,
    pub confidence_level: String,
    pub status: ValidationIntervalStatus,
    pub approximate: bool,
    pub point: ValidationIntervalPoint,
    pub support: ValidationIntervalSupport,
    pub counts: ValidationIntervalCounts,
    pub bounds: Option<ValidationPercentileBounds>,
}

/// Compact proof from the original paired result and its exact Holm observation, never JSON.
/// ```compile_fail
/// let _: dx::domain::validation_release_inference::ValidationInferenceObservation = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn edit(p: &mut dx::domain::validation_release_inference::ValidationInferenceObservation) { p.interval().unwrap().point.value = Some("1".into()); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationInferenceObservation {
    version: &'static str,
    plan_hash: String,
    hypothesis: ValidationHypothesis,
    holm_observation_hash: String,
    original: ValidationHolmEvidenceSummary,
    interval: Option<ValidationInferenceInterval>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationInferenceObservation {
    pub fn hypothesis(&self) -> &ValidationHypothesis {
        &self.hypothesis
    }
    pub fn original(&self) -> &ValidationHolmEvidenceSummary {
        &self.original
    }
    pub fn interval(&self) -> Option<&ValidationInferenceInterval> {
        self.interval.as_ref()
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

/// Caller reservation includes other live data; both original inputs and hash workspace are charged.
pub fn capture_validation_inference_observation<E: From<DomainError>>(
    declared: &ValidationHypothesisPlan,
    original: &ValidationHolmObservation,
    paired: Option<&ValidationPairedTestResult>,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_, E>,
) -> std::result::Result<ValidationInferenceObservation, E> {
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    if previous_visits < original.reference_visits()
        || paired.is_some_and(|p| previous_visits < p.reference_visits())
    {
        return Err(conflict("validation_release_inference_reset_visits").into());
    }
    let plan_bytes = encoded_size(declared, ValidationRules::baseline().maximum_request_bytes)?;
    let input_bytes = bytes(original)?;
    let held = space(&[
        reserved,
        original.retained_bytes(),
        paired.map_or(0, |p| p.retained_bytes()),
        input_bytes,
        input_bytes,
        input_bytes,
        input_bytes,
        plan_bytes,
        plan_bytes,
        plan_bytes,
        plan_bytes,
        SCRATCH,
    ])?;
    let plan = normalize(declared, &mut visits, check)?;
    if !original.matches_plan(&plan)? {
        return Err(conflict("validation_release_inference_original_plan").into());
    }
    let hypothesis = plan
        .families
        .iter()
        .flat_map(|f| &f.hypotheses)
        .find(|h| h.hypothesis_id == original.hypothesis_id())
        .ok_or_else(|| conflict("validation_release_inference_hypothesis"))?;
    let interval = match (original.evidence(), paired) {
        (ValidationHolmEvidenceSummary::Unavailable { .. }, None) => None,
        (
            ValidationHolmEvidenceSummary::Paired {
                paired_test_hash, ..
            },
            Some(p),
        ) => {
            if paired_test_hash != p.content_hash()
                || p.loss() != hypothesis.loss
                || p.minimum_improvement() != hypothesis.minimum_improvement
                || p.interval().plan.confidence_level != plan.confidence_level
                || p.interval().selection != ValidationIntervalSelection::PairedImprovement
                || original.raw_p().map(|p| (p.numerator(), p.denominator()))
                    != p.raw_p().map(|p| (p.numerator(), p.denominator()))
            {
                return Err(conflict("validation_release_inference_original_pair").into());
            }
            tick(&mut visits, check)?;
            let i = p.interval();
            let (scope, groups, input, seed) = i.mathematical_identity();
            Some(ValidationInferenceInterval {
                paired_test_hash: p.content_hash().into(),
                interval_hash: i.content_hash().into(),
                scope_hash: scope.into(),
                groups_hash: groups.into(),
                input_hash: input.into(),
                seed: seed.into(),
                confidence_level: i.plan.confidence_level.clone(),
                status: i.status,
                approximate: i.approximate,
                point: i.point.clone(),
                support: i.support.clone(),
                counts: i.counts.clone(),
                bounds: i.bounds.clone(),
            })
        }
        _ => return Err(conflict("validation_release_inference_missing_or_extra_pair").into()),
    };
    let mut result = ValidationInferenceObservation {
        version: VERSION,
        plan_hash: content_hash(&plan)?,
        hypothesis: hypothesis.clone(),
        holm_observation_hash: original.content_hash().into(),
        original: original.evidence().clone(),
        interval,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let n = bytes(&result)?;
    space(&[held, n, n, n, n, SCRATCH])?;
    tick(&mut visits, check)?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = space(&[bytes(&result)?, SCRATCH])?;
    result.visits = visits;
    check()?;
    Ok(result)
}

#[path = "validation_release_inference_gates.rs"]
mod gates;
pub use gates::{
    ValidationInferenceGap, ValidationInferenceHypothesis, ValidationReleaseInference,
    assess_validation_release_inference,
};

#[cfg(test)]
#[path = "validation_release_inference_tests.rs"]
pub(crate) mod tests;
