//! Complete actual source/scenario gaps. Statistical and physical release evidence remain separate.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_manifest::{ValidationModelAlternative, ValidationScenarioKind},
    validation_planning_inventory::ValidationPlanningOutcome as Outcome,
    validation_product_catalog::{
        ValidationCatalogScope, ValidationCatalogStratum as Dimension, ValidationProductCatalog,
    },
    validation_protocol::ValidationProtocolRequest,
    validation_release_sources::ValidationReleaseSources,
    validation_rolling_audit::ValidationCompleteRollingAudit,
    validation_sensitivity::{
        ValidationSensitivityAssessment as Assessment, ValidationSensitivityScenario,
    },
    validation_sources::ValidationSourceSelection,
    validation_strata_inventory::{
        ValidationStrataAvailability as Availability, ValidationStrataBucket,
        ValidationStrataInventory, ValidationStrataScope,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict,
    validation_release::ValidationRequiredStratum as Required,
    validation_rolling::ValidationRollingSourceCounts, validation_rules::ValidationRules,
    validation_stratification::ValidationStratumBand as Band,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-release-matrix-v1";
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
        .ok_or_else(|| capacity("validation_release_matrix_visits"))?;
    Ok(())
}

#[path = "validation_release_matrix_rules.rs"]
mod rules;
pub use rules::{
    ValidationReleaseRolling, ValidationReleaseRollingGap, ValidationReleaseStratum,
    ValidationReleaseStratumGap, ValidationSensitivityCoverage, ValidationSensitivityCoverageGap,
    ValidationSensitivityKind,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationReleaseMatrixGap {
    DetectorConditionalScope,
    RetrospectiveReview,
    IncompleteOriginalSources,
    CompleteRollingAuditUnavailable,
}

#[derive(Debug, Serialize)]
pub struct ValidationReleaseScenario<'a> {
    pub scenario_index: usize,
    /// Requirement annotation only: all other scenarios remain present.
    pub required: bool,
    pub sensitivity_kind: Option<ValidationSensitivityKind>,
    /// Complete original assessment, source/main positions, changes and all failure reasons.
    pub original: &'a ValidationSensitivityScenario,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationReleaseScopeGap {
    NoAlternativeSelected,
    IncompleteOriginalSources,
}

#[derive(Debug, Serialize)]
pub struct ValidationReleaseScope<'a> {
    pub scope_index: usize,
    pub original: &'a ValidationCatalogScope,
    pub strata: &'a ValidationStrataScope,
    pub gaps: Vec<ValidationReleaseScopeGap>,
    /// Every original bucket; empty only when no alternative was selected.
    pub buckets: Vec<ValidationReleaseStratum<'a>>,
}

/// Opaque complete inputs, not self-reported eligibility or a release permission.
/// ```compile_fail
/// let _: dx::application::validation_release_matrix::ValidationReleaseMatrix<'_, '_, '_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(p: &mut dx::application::validation_release_matrix::ValidationReleaseMatrix<'_, '_, '_>) { p.scopes().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationReleaseMatrix<'a, 'p, 's> {
    version: &'static str,
    catalog_hash: String,
    request: &'a ValidationProtocolRequest,
    sources: &'a ValidationReleaseSources<'p, 's>,
    strata: &'a ValidationStrataInventory<'s>,
    /// The full original observations/fit clocks/reasons, not only a hash or success subtotal.
    rolling: Option<&'s ValidationCompleteRollingAudit>,
    common_pair_applicable: bool,
    gaps: Vec<ValidationReleaseMatrixGap>,
    scenarios: Vec<ValidationReleaseScenario<'a>>,
    sensitivity: Vec<ValidationSensitivityCoverage>,
    scopes: Vec<ValidationReleaseScope<'a>>,
    rolling_sources: Vec<ValidationReleaseRolling<'s>>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a, 'p, 's> ValidationReleaseMatrix<'a, 'p, 's> {
    pub fn request(&self) -> &ValidationProtocolRequest {
        self.request
    }
    pub fn sources(&self) -> &ValidationReleaseSources<'p, 's> {
        self.sources
    }
    pub fn strata(&self) -> &ValidationStrataInventory<'s> {
        self.strata
    }
    pub fn rolling(&self) -> Option<&'s ValidationCompleteRollingAudit> {
        self.rolling
    }
    pub fn common_pair_applicable(&self) -> bool {
        self.common_pair_applicable
    }
    pub fn gaps(&self) -> &[ValidationReleaseMatrixGap] {
        &self.gaps
    }
    pub fn scenarios(&self) -> &[ValidationReleaseScenario<'a>] {
        &self.scenarios
    }
    pub fn sensitivity(&self) -> &[ValidationSensitivityCoverage] {
        &self.sensitivity
    }
    pub fn scopes(&self) -> &[ValidationReleaseScope<'a>] {
        &self.scopes
    }
    pub fn rolling_sources(&self) -> &[ValidationReleaseRolling<'s>] {
        &self.rolling_sources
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

/// Caller reservation covers other live values; all borrowed proofs and hash workspace are charged.
pub fn prepare_validation_release_matrix<'a, 'p, 's>(
    catalog: &'a ValidationProductCatalog<'_, 's>,
    sources: &'a ValidationReleaseSources<'p, 's>,
    strata: &'a ValidationStrataInventory<'s>,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationReleaseMatrix<'a, 'p, 's>> {
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    if previous_visits < catalog.reference_visits()
        || previous_visits < sources.reference_visits()
        || previous_visits < strata.reference_visits()
    {
        return Err(conflict("validation_release_matrix_reset_visits").into());
    }
    let held = space(&[
        reserved,
        catalog.retained_bytes(),
        sources.retained_bytes(),
        strata.retained_bytes(),
        SCRATCH,
    ])?;
    let original = sources.original();
    let rolling = original.rolling_audit();
    if sources.catalog_hash() != catalog.content_hash()
        || strata.catalog_hash() != catalog.content_hash()
        || strata.sources().len() != sources.sources().len()
        || strata.failed_dependency_sources() != original.failed_source_indices()
        || strata.scopes().len() != catalog.scopes().len()
        || original.scenarios().len() != catalog.request().manifest.scenarios.len()
        || strata.dependency_graph_hash() != rolling.map(|r| r.graph_hash())
        || rolling.is_some_and(|r| {
            r.sources().len() != sources.sources().len()
                || r.facts().sources.len() != sources.sources().len()
        })
    {
        return Err(conflict("validation_release_matrix_complete_roots").into());
    }
    for (i, source) in strata.sources().iter().enumerate() {
        tick(&mut visits, check)?;
        if source.source_index != i {
            return Err(conflict("validation_release_matrix_source_order").into());
        }
        match (
            catalog.inventory().sources()[i],
            source.outcome,
            source.population(),
        ) {
            (Outcome::Failed(a), Outcome::Failed(b), None)
                if a.content_hash() == b.content_hash() => {}
            (Outcome::Published(a), Outcome::Published(b), Some(population))
                if a.content_hash() == b.content_hash() =>
            {
                let evidence = original.sources()[i]
                    .parameters
                    .ok_or_else(|| conflict("validation_release_matrix_parameters"))?
                    .evidence();
                if population.scan().source_hash() != evidence.source_hash
                    || population.dependency_source_hash() != evidence.dependency_source_hash
                    || population.rows().len() != evidence.original_counts.registered
                {
                    return Err(conflict("validation_release_matrix_original_population").into());
                }
            }
            _ => return Err(conflict("validation_release_matrix_original_outcome").into()),
        }
    }
    let request = catalog.request();
    let mut gaps = Vec::new();
    if !catalog.common_pair_applicable() {
        gaps.push(ValidationReleaseMatrixGap::DetectorConditionalScope);
    }
    let mut scenarios = Vec::with_capacity(original.scenarios().len());
    let mut sensitivity: Vec<_> = ValidationSensitivityKind::ALL
        .into_iter()
        .map(rules::coverage)
        .collect();
    let mut retrospective = false;
    for (scenario_index, (declared, actual)) in request
        .manifest
        .scenarios
        .iter()
        .zip(original.scenarios())
        .enumerate()
    {
        tick(&mut visits, check)?;
        if actual.scenario_id != declared.scenario_id || actual.fold_id != declared.fold_id {
            return Err(conflict("validation_release_matrix_scenario_order").into());
        }
        retrospective |= rules::retrospective(&declared.evaluation);
        let kind = rules::kind(&declared.evaluation);
        if let Some(kind) = kind {
            let coverage = sensitivity
                .iter_mut()
                .find(|c| c.kind == kind)
                .expect("fixed three kinds");
            coverage.scenario_indices.push(scenario_index);
            if rules::verified_change(kind, actual.assessment) {
                coverage
                    .verified_parameter_change_indices
                    .push(scenario_index);
            }
        }
        scenarios.push(ValidationReleaseScenario {
            scenario_index,
            required: request
                .release
                .required_scenario_ids
                .contains(&declared.scenario_id),
            sensitivity_kind: kind,
            original: actual,
        });
    }
    for coverage in &mut sensitivity {
        tick(&mut visits, check)?;
        rules::finish_coverage(coverage);
    }
    if retrospective {
        gaps.push(ValidationReleaseMatrixGap::RetrospectiveReview);
    }
    if !original.failed_source_indices().is_empty() {
        gaps.push(ValidationReleaseMatrixGap::IncompleteOriginalSources);
    }
    if rolling.is_none() {
        gaps.push(ValidationReleaseMatrixGap::CompleteRollingAuditUnavailable);
    }
    let mut scopes = Vec::with_capacity(catalog.scopes().len());
    for (scope_index, (expected, actual)) in
        catalog.scopes().iter().zip(strata.scopes()).enumerate()
    {
        tick(&mut visits, check)?;
        if expected.scope != actual.scope
            || expected.input_sources != actual.input_sources
            || expected.failed_input_sources != actual.failed_input_sources
            || expected.no_alternative_selected != actual.no_alternative_selected
        {
            return Err(conflict("validation_release_matrix_scope_binding").into());
        }
        let mut scoped_gaps = Vec::new();
        if actual.no_alternative_selected {
            scoped_gaps.push(ValidationReleaseScopeGap::NoAlternativeSelected);
        }
        if !actual.failed_input_sources.is_empty() {
            scoped_gaps.push(ValidationReleaseScopeGap::IncompleteOriginalSources);
        }
        let mut buckets = Vec::new();
        if let Some(test) = &actual.test {
            for bucket in &test.buckets {
                tick(&mut visits, check)?;
                buckets.push(rules::stratum(bucket, &request.release.required_strata));
            }
        }
        scopes.push(ValidationReleaseScope {
            scope_index,
            original: expected,
            strata: actual,
            gaps: scoped_gaps,
            buckets,
        });
    }
    let mut rolling_sources = Vec::with_capacity(sources.sources().len());
    for source_index in 0..sources.sources().len() {
        tick(&mut visits, check)?;
        rolling_sources.push(rules::rolling(
            source_index,
            rolling.map(|r| &r.facts().sources[source_index]),
        ));
    }
    let mut result = ValidationReleaseMatrix {
        version: VERSION,
        catalog_hash: catalog.content_hash().into(),
        request,
        sources,
        strata,
        rolling,
        common_pair_applicable: catalog.common_pair_applicable(),
        gaps,
        scenarios,
        sensitivity,
        scopes,
        rolling_sources,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let encoded = bytes(&result)?;
    space(&[held, encoded, encoded, encoded, SCRATCH])?;
    tick(&mut visits, check)?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = space(&[held - reserved, bytes(&result)?, SCRATCH])?;
    space(&[reserved, result.retained])?;
    result.visits = visits;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_release_matrix_tests.rs"]
mod tests;
