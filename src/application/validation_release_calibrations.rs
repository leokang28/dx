//! Complete actual Calibration inventory. No physical Test subtotals become release support.
use super::{
    comparison_samples::size, comparison_summary_preparation::budget, error::Result,
    history_inputs::capacity, validation_planning_inventory::ValidationPlanningOutcome,
    validation_product_catalog::ValidationProductCatalog,
    validation_release_matrix::ValidationReleaseMatrix,
};
use crate::domain::{
    comparison_trigger::ComparisonTriggerPolicy, episode_contract::digest, policy::content_hash,
    state_inputs::conflict, validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-release-calibrations-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_release_calibrations_visits"))?;
    Ok(())
}

#[path = "validation_release_calibration_capture.rs"]
mod capture;
pub use capture::CapturedValidationCalibration;

#[derive(Debug, Serialize)]
pub struct ValidationReleaseCalibrationSource {
    pub source_index: usize,
    /// Half-open range of all eight components. None denotes an actual failed source, never zero.
    pub calibration_range: Option<[usize; 2]>,
}
#[derive(Debug, Serialize)]
pub struct ValidationReleaseCalibration<'a> {
    pub source_index: usize,
    pub component: ValidationComponent,
    /// Complete compact proof; full original fit/groups remain at its original calibration roots.
    pub original: &'a CapturedValidationCalibration,
}

/// Complete physical source/Calibration identities; statistics and exposure remain separate.
/// ```compile_fail
/// let _: dx::application::validation_release_calibrations::ValidationReleaseCalibrations<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(p: &mut dx::application::validation_release_calibrations::ValidationReleaseCalibrations<'_>) { p.calibrations().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationReleaseCalibrations<'a> {
    version: &'static str,
    protocol_hash: &'a str,
    catalog_hash: &'a str,
    matrix: &'a ValidationReleaseMatrix<'a, 'a, 'a>,
    sources: Vec<ValidationReleaseCalibrationSource>,
    calibrations: Vec<ValidationReleaseCalibration<'a>>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationReleaseCalibrations<'a> {
    pub fn matrix(&self) -> &'a ValidationReleaseMatrix<'a, 'a, 'a> {
        self.matrix
    }
    pub fn protocol_hash(&self) -> &str {
        self.protocol_hash
    }
    pub fn catalog_hash(&self) -> &str {
        self.catalog_hash
    }
    pub fn sources(&self) -> &[ValidationReleaseCalibrationSource] {
        &self.sources
    }
    pub fn calibrations(&self) -> &[ValidationReleaseCalibration<'a>] {
        &self.calibrations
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

/// Only validates complete slot coverage; actual identities must already come from opaque sources.
fn slots(
    expected: &[Option<&str>],
    actual: &[(&str, ValidationComponent)],
    visits: &mut usize,
    check: Check<'_>,
) -> Result<Vec<Option<[usize; 8]>>> {
    let mut positions = BTreeMap::new();
    let mut result = Vec::with_capacity(expected.len());
    for (i, hash) in expected.iter().enumerate() {
        tick(visits, check)?;
        if let Some(hash) = hash {
            if !digest(hash) || positions.insert(*hash, i).is_some() {
                return Err(conflict("validation_release_calibration_sources").into());
            }
            result.push(Some([usize::MAX; 8]));
        } else {
            result.push(None);
        }
    }
    if positions.len().checked_mul(8) != Some(actual.len()) {
        return Err(conflict("validation_release_calibration_count").into());
    }
    for (index, (hash, component)) in actual.iter().enumerate() {
        tick(visits, check)?;
        let source = *positions
            .get(hash)
            .ok_or_else(|| conflict("validation_release_calibration_source"))?;
        let component = ValidationComponent::ALL
            .iter()
            .position(|c| c == component)
            .expect("fixed eight components");
        let slot = &mut result[source].as_mut().expect("published source")[component];
        if *slot != usize::MAX {
            return Err(conflict("validation_release_calibration_duplicate").into());
        }
        *slot = index;
    }
    if result.iter().flatten().any(|s| s.contains(&usize::MAX)) {
        return Err(conflict("validation_release_calibration_missing").into());
    }
    Ok(result)
}

/// Other live source bodies/reservations remain caller-owned; matrix and compact proofs are joint.
pub fn prepare_validation_release_calibrations<'a>(
    catalog: &'a ValidationProductCatalog<'_, '_>,
    matrix: &'a ValidationReleaseMatrix<'_, '_, '_>,
    mappings: &[&'a CapturedValidationCalibration],
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationReleaseCalibrations<'a>> {
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    if previous_visits < catalog.reference_visits() || previous_visits < matrix.reference_visits() {
        return Err(conflict("validation_release_calibrations_reset_visits").into());
    }
    let rules = &catalog.request().rules;
    let mut held = space(&[
        reserved,
        catalog.retained_bytes(),
        matrix.retained_bytes(),
        SCRATCH,
    ])?;
    if matrix.catalog_hash() != catalog.content_hash() || matrix.request() != catalog.request() {
        return Err(conflict("validation_release_calibrations_catalog").into());
    }
    let originals = matrix.sources().original().sources();
    if mappings.len() > originals.len().saturating_mul(8) {
        return Err(conflict("validation_release_calibration_count").into());
    }
    let mut expected = Vec::with_capacity(originals.len());
    for source in originals {
        tick(&mut visits, check)?;
        expected.push(match (source.outcome, source.parameters) {
            (ValidationPlanningOutcome::Published(_), Some(parameters)) => {
                Some(parameters.evidence().source_hash.as_str())
            }
            (ValidationPlanningOutcome::Failed(_), None) => None,
            _ => return Err(conflict("validation_release_calibration_original_source").into()),
        });
    }
    let mut actual = Vec::with_capacity(mappings.len());
    for mapping in mappings {
        tick(&mut visits, check)?;
        if previous_visits < mapping.reference_visits() {
            return Err(conflict("validation_release_calibration_reset_visits").into());
        }
        held = space(&[held, mapping.retained_bytes()])?;
        actual.push((mapping.scan().source_hash(), mapping.component()));
    }
    let slots = slots(&expected, &actual, &mut visits, check)?;
    let mut result = ValidationReleaseCalibrations {
        version: VERSION,
        protocol_hash: catalog.inventory().parent().protocol_hash(),
        catalog_hash: catalog.content_hash(),
        matrix,
        sources: Vec::with_capacity(slots.len()),
        calibrations: Vec::with_capacity(mappings.len()),
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    for (source_index, slots) in slots.into_iter().enumerate() {
        tick(&mut visits, check)?;
        let start = result.calibrations.len();
        if let Some(slots) = slots {
            let parameters = originals[source_index]
                .parameters
                .ok_or_else(|| conflict("validation_release_calibration_parameters"))?;
            let evidence = parameters.evidence();
            let p = parameters.parameters();
            let policy = ComparisonTriggerPolicy::new(
                &p.research.target,
                &p.comparison.score_threshold,
                p.comparison.outcome_event.as_ref(),
                &p.comparison.rules,
            )?;
            let population = matrix.strata().sources()[source_index]
                .population()
                .ok_or_else(|| conflict("validation_release_calibration_population"))?;
            let scan = population.scan();
            for index in slots {
                tick(&mut visits, check)?;
                let original = mappings[index];
                let actual = original.scan();
                if original.original_models_hash() != evidence.model_set_hash
                    || original.track() != catalog.request().manifest.track
                    || original.original_policy() != &policy
                    || actual.source_hash() != scan.source_hash()
                    || actual.original_counts() != scan.original_counts()
                    || actual.pages() != scan.pages()
                    || actual.page_chain_hash() != scan.page_chain_hash()
                    || actual.model_rows() != scan.model_rows()
                    || actual.components() != scan.components()
                    || original.assessment().thresholds != catalog.request().release.calibration
                {
                    return Err(conflict("validation_release_calibration_original_context").into());
                }
                result.calibrations.push(ValidationReleaseCalibration {
                    source_index,
                    component: original.component(),
                    original,
                });
            }
            result.sources.push(ValidationReleaseCalibrationSource {
                source_index,
                calibration_range: Some([start, result.calibrations.len()]),
            });
        } else {
            result.sources.push(ValidationReleaseCalibrationSource {
                source_index,
                calibration_range: None,
            });
        }
    }
    let output = size(&result, rules.maximum_frozen_bytes)?;
    space(&[held, output, output, output, SCRATCH])?;
    tick(&mut visits, check)?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = space(&[held - reserved, output, SCRATCH])?;
    space(&[reserved, result.retained])?;
    result.visits = visits;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_release_calibrations_tests.rs"]
mod tests;
