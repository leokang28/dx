//! Complete protocol-derived obligations. Required is not ready, supported, or physically qualified.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_product_catalog::{ValidationCatalogScope, ValidationProductCatalog},
    validation_protocol::ValidationProtocolRequest,
    validation_release_calibrations::ValidationReleaseCalibrations,
};
use crate::domain::{
    policy::content_hash,
    state_inputs::conflict,
    validation_hypotheses::{ValidationHypothesisScope, ValidationPrimaryLoss},
    validation_release::ValidationEventDefinition,
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent as Component,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

const VERSION: &str = "m4-validation-release-requirements-v1";
const SCRATCH: usize = 512 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_release_requirements_visits"))?;
    Ok(())
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ValidationScopeRequirementReason {
    MainTests,
    ExplicitScenario,
    /// Position in the complete flattened hypothesis inventory below.
    RequiredHypothesis {
        position: usize,
    },
}
#[derive(Debug, Serialize)]
pub struct ValidationComponentRequirement {
    pub component: Component,
    pub model_required: bool,
    pub calibration_required: bool,
    /// All original hypotheses using this component, including optional and other losses.
    pub hypothesis_positions: Vec<usize>,
}
#[derive(Debug, Serialize)]
pub struct ValidationContrastRequirement {
    pub contrast_index: usize,
    pub required: bool,
    pub hypothesis_positions: Vec<usize>,
}
#[derive(Debug, Serialize)]
pub struct ValidationScopeRequirements {
    pub scope_index: usize,
    pub required: bool,
    /// Main aggregate or explicitly required scenario, not a scope referenced only by an extra pair.
    pub primary_candidate_required: bool,
    pub reasons: Vec<ValidationScopeRequirementReason>,
    pub components: [ValidationComponentRequirement; 8],
    /// Same order as the complete catalog; fixed diagnostics without hypotheses remain present.
    pub contrasts: Vec<ValidationContrastRequirement>,
}
#[derive(Debug, Serialize)]
pub struct ValidationSourceRequirements {
    pub source_index: usize,
    pub release_required: bool,
    /// Every declared source is needed for the original complete dependency graph, even optional ones.
    pub complete_dependency_required: bool,
    pub scope_indices: Vec<usize>,
    pub components: [ValidationComponentRequirement; 8],
}
#[derive(Debug, Serialize)]
pub struct ValidationHypothesisRequirement {
    pub family_index: usize,
    pub hypothesis_index: usize,
    pub scope_index: usize,
    pub contrast_index: usize,
    pub required: bool,
}
#[derive(Debug, Serialize)]
struct Contents {
    scopes: Vec<ValidationScopeRequirements>,
    sources: Vec<ValidationSourceRequirements>,
    hypotheses: Vec<ValidationHypothesisRequirement>,
}

/// Full actual source/calibration context with derived obligations; no caller-supplied required flags.
/// ```compile_fail
/// let _: dx::application::validation_release_requirements::ValidationReleaseRequirements<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn hide(p: &mut dx::application::validation_release_requirements::ValidationReleaseRequirements<'_>) { p.sources()[0].release_required = false; }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationReleaseRequirements<'a> {
    version: &'static str,
    catalog_hash: &'a str,
    original: &'a ValidationReleaseCalibrations<'a>,
    contents: Contents,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationReleaseRequirements<'a> {
    pub fn original(&self) -> &'a ValidationReleaseCalibrations<'a> {
        self.original
    }
    pub fn scopes(&self) -> &[ValidationScopeRequirements] {
        &self.contents.scopes
    }
    pub fn sources(&self) -> &[ValidationSourceRequirements] {
        &self.contents.sources
    }
    pub fn hypotheses(&self) -> &[ValidationHypothesisRequirement] {
        &self.contents.hypotheses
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

/// All original matrices, failed sources and extra diagnostics stay borrowed and jointly charged.
pub fn prepare_validation_release_requirements<'a>(
    catalog: &'a ValidationProductCatalog<'_, '_>,
    original: &'a ValidationReleaseCalibrations<'a>,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationReleaseRequirements<'a>> {
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    if previous_visits < catalog.reference_visits() || previous_visits < original.reference_visits()
    {
        return Err(conflict("validation_release_requirements_reset_visits").into());
    }
    if original.catalog_hash() != catalog.content_hash()
        || original.matrix().request() != catalog.request()
        || original.sources().len() != catalog.inventory().sources().len()
        || original.matrix().scopes().len() != catalog.scopes().len()
    {
        return Err(conflict("validation_release_requirements_catalog").into());
    }
    let held = space(&[
        reserved,
        catalog.retained_bytes(),
        original.retained_bytes(),
        SCRATCH,
    ])?;
    let contents = derive(
        catalog.request(),
        catalog.scopes(),
        original.sources().len(),
        &mut visits,
        held,
        check,
    )?;
    let mut result = ValidationReleaseRequirements {
        version: VERSION,
        catalog_hash: catalog.content_hash(),
        original,
        contents,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let output = size(&result, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[held, output, output, output, SCRATCH])?;
    tick(&mut visits, check)?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = space(&[held - reserved, output, SCRATCH])?;
    result.visits = visits;
    check()?;
    Ok(result)
}

#[path = "validation_release_requirement_rules.rs"]
mod rules;
use rules::derive;

#[cfg(test)]
#[path = "validation_release_requirements_tests.rs"]
mod tests;
