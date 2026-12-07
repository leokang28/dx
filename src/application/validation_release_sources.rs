//! Complete actual source/model gaps; scenario/statistical gates remain separate obligations.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_planning_inventory::ValidationPlanningOutcome as Outcome,
    validation_product_catalog::ValidationProductCatalog,
    validation_release_source::ValidationReleaseSource,
    validation_sensitivity::{ValidationSensitivityInventory, ValidationSensitivityModel},
};
use crate::domain::{
    policy::content_hash,
    record::Provenance,
    research_capabilities::{ResearchBaseline, ResearchBaselineCapability, ResearchCapabilities},
    state_inputs::conflict,
    time::Mode,
    validation_rules::ValidationRules,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-release-source-gaps-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn bytes(value: &impl Serialize) -> Result<usize> {
    size(value, ValidationRules::baseline().maximum_frozen_bytes)
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_release_sources_visits"))?;
    Ok(())
}

#[path = "validation_release_models.rs"]
mod models;
pub use models::{ValidationComponentReadiness, ValidationModelGap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationSourceGap {
    OriginalSourceFailed,
    ExploratorySource,
    SyntheticEvidence,
    OriginalSourceNotResearchEligible,
    LimitedFeatureScope,
}

#[derive(Debug, Serialize)]
pub struct ValidationReleaseModelGaps<'a> {
    pub baseline: ResearchBaseline,
    /// Complete original capability, independent of numerical model readiness.
    pub capability: &'a ResearchBaselineCapability,
    pub components: Vec<ValidationComponentReadiness>,
}

#[derive(Debug, Serialize)]
pub struct ValidationReleaseSourceGaps<'a> {
    pub source_index: usize,
    /// None only for an actual failed source; the original full failure remains in `original`.
    pub release: Option<&'a ValidationReleaseSource>,
    pub gaps: Vec<ValidationSourceGap>,
    /// None is not a successful empty model inventory.
    pub models: Option<Vec<ValidationReleaseModelGaps<'a>>>,
}

/// This complete source audit does not grant scene coverage, independent Test or release permission.
/// ```compile_fail
/// let _: dx::application::validation_release_sources::ValidationReleaseSources<'_, '_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn hide(p: &mut dx::application::validation_release_sources::ValidationReleaseSources<'_, '_>) {
///     p.sources().clear();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationReleaseSources<'a, 's> {
    version: &'static str,
    catalog_hash: String,
    /// All original source failures, model batches/candidates/Tune results and scenarios survive.
    original: &'a ValidationSensitivityInventory<'s>,
    sources: Vec<ValidationReleaseSourceGaps<'a>>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a, 's> ValidationReleaseSources<'a, 's> {
    pub fn sources(&self) -> &[ValidationReleaseSourceGaps<'a>] {
        &self.sources
    }
    pub fn original(&self) -> &'a ValidationSensitivityInventory<'s> {
        self.original
    }
    pub fn catalog_hash(&self) -> &str {
        &self.catalog_hash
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

fn source_gaps(capabilities: &ResearchCapabilities) -> Vec<ValidationSourceGap> {
    use ValidationSourceGap::*;
    let mut gaps = Vec::new();
    if capabilities
        .sources
        .iter()
        .any(|d| d.mode == Mode::Exploratory)
    {
        gaps.push(ExploratorySource);
    }
    if capabilities
        .sources
        .iter()
        .any(|d| d.provenance == Provenance::Synthetic)
    {
        gaps.push(SyntheticEvidence);
    }
    if !capabilities.research_eligible {
        gaps.push(OriginalSourceNotResearchEligible);
    }
    if capabilities.limited_scope {
        gaps.push(LimitedFeatureScope);
    }
    gaps
}

/// Includes every actual source. Caller reservation covers other live material, not these inputs.
pub fn prepare_validation_release_sources<'a, 's>(
    catalog: &ValidationProductCatalog<'_, 's>,
    original: &'a ValidationSensitivityInventory<'s>,
    releases: &[&'a ValidationReleaseSource],
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationReleaseSources<'a, 's>> {
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    if previous_visits < catalog.reference_visits()
        || previous_visits < original.reference_visits()
        || releases
            .iter()
            .any(|r| previous_visits < r.reference_visits())
    {
        return Err(conflict("validation_release_sources_reset_visits").into());
    }
    if releases.len() > ValidationRules::baseline().maximum_scenarios {
        return Err(capacity("validation_release_sources_count").into());
    }
    let mut held = space(&[
        reserved,
        catalog.retained_bytes(),
        original.retained_bytes(),
        SCRATCH,
    ])?;
    if original.catalog_hash() != catalog.content_hash()
        || original.sources().len() != catalog.inventory().sources().len()
        || original.failed_source_indices() != catalog.failed_dependency_sources()
    {
        return Err(conflict("validation_release_sources_catalog").into());
    }
    let manifest_hash = content_hash(&catalog.request().manifest)?;
    let mut indexed = BTreeMap::new();
    for &release in releases {
        tick(&mut visits, check)?;
        held = space(&[held, release.retained_bytes()])?;
        if release.manifest_hash() != manifest_hash
            || indexed.insert(release.scenario_id(), release).is_some()
        {
            return Err(conflict("validation_release_sources_inventory").into());
        }
    }
    let mut sources = Vec::with_capacity(original.sources().len());
    for (source_index, source) in original.sources().iter().enumerate() {
        tick(&mut visits, check)?;
        let row = match source.outcome {
            Outcome::Failed(_) => ValidationReleaseSourceGaps {
                source_index,
                release: None,
                gaps: vec![ValidationSourceGap::OriginalSourceFailed],
                models: None,
            },
            Outcome::Published(plan) => {
                let release = indexed
                    .remove(plan.scenario_id())
                    .ok_or_else(|| conflict("validation_release_sources_missing"))?;
                let parameters = source
                    .parameters
                    .ok_or_else(|| conflict("validation_release_sources_parameters"))?;
                if release.source_hash() != plan.source_hash()
                    || release.sensitivity_hash() != parameters.content_hash()
                    || release.research_context() != plan.original_context()
                    || release.comparison_context() != plan.comparison_context()
                {
                    return Err(conflict("validation_release_sources_binding").into());
                }
                let caps = &release.original().content.capabilities;
                for day in &caps.sources {
                    tick(&mut visits, check)?;
                    for _ in &day.families {
                        tick(&mut visits, check)?;
                    }
                }
                let models = source
                    .models
                    .as_ref()
                    .ok_or_else(|| conflict("validation_release_sources_models"))?;
                if models.keys().copied().collect::<Vec<_>>() != ResearchBaseline::ALL
                    || caps.baselines.keys().copied().collect::<Vec<_>>() != ResearchBaseline::ALL
                {
                    return Err(conflict("validation_release_sources_complete_models").into());
                }
                let mut assessed = Vec::with_capacity(7);
                for baseline in ResearchBaseline::ALL {
                    tick(&mut visits, check)?;
                    let capability = &caps.baselines[&baseline];
                    assessed.push(ValidationReleaseModelGaps {
                        baseline,
                        capability,
                        components: models::assess(
                            baseline,
                            &models[&baseline],
                            capability,
                            &mut visits,
                            check,
                        )?,
                    });
                }
                ValidationReleaseSourceGaps {
                    source_index,
                    release: Some(release),
                    gaps: source_gaps(caps),
                    models: Some(assessed),
                }
            }
        };
        sources.push(row);
        let output = bytes(&sources)?;
        space(&[held, output, output, output, SCRATCH])?;
    }
    if !indexed.is_empty() {
        return Err(conflict("validation_release_sources_extra").into());
    }
    let mut result = ValidationReleaseSources {
        version: VERSION,
        catalog_hash: catalog.content_hash().into(),
        original,
        sources,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let output = bytes(&result)?;
    space(&[held, output, output, output, SCRATCH])?;
    tick(&mut visits, check)?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = space(&[held - reserved, bytes(&result)?, SCRATCH])?;
    space(&[reserved, result.retained])?;
    result.visits = visits;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_release_models_tests.rs"]
mod tests;
