//! Complete statistical obligations. A catalog is neither an execution plan nor computed evidence.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_cohorts::ValidationEvaluationPurpose,
    validation_dependency_inventory::ValidationDependencyScenarioBinding as Binding,
    validation_manifest::ValidationScenarioKind,
    validation_parent_plan::ValidationParentPlan,
    validation_planning_inventory::{ValidationPlanningInventory, ValidationPlanningOutcome},
    validation_protocol::ValidationProtocolRequest,
};
use crate::domain::{
    policy::content_hash,
    research_request::{ResearchResponse, ResearchTrack},
    state_inputs::conflict,
    validation_hypotheses::ValidationHypothesisScope,
    validation_release::ValidationEventDefinition,
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent as Component,
};
use serde::Serialize;
use std::collections::BTreeSet;

const VERSION: &str = "m4-validation-product-catalog-v1";
// Bounds the fixed catalog, not source bodies or mathematical execution workspace.
const SCRATCH: usize = 512 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
type Pair = (Component, Component);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationCatalogMetric {
    MeanAbsoluteError,
    MeanSquaredError,
    MeanBias,
    PrecisionRecallAveragePrecision,
    Brier,
    LogLoss,
    ReliabilityExpectedCalibrationError,
}
impl ValidationCatalogMetric {
    pub const ALL: [Self; 7] = [
        Self::MeanAbsoluteError,
        Self::MeanSquaredError,
        Self::MeanBias,
        Self::PrecisionRecallAveragePrecision,
        Self::Brier,
        Self::LogLoss,
        Self::ReliabilityExpectedCalibrationError,
    ];
    pub const PAIRED: [Self; 5] = [
        Self::MeanAbsoluteError,
        Self::MeanSquaredError,
        Self::MeanBias,
        Self::Brier,
        Self::LogLoss,
    ];
}

/// Declaration-level applicability only; `PendingOriginalEvaluation` does not assert usable data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationCatalogApplicability {
    PendingOriginalEvaluation,
    NotContinuousResponse,
    NoDeclaredEvent,
}
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationCatalogMetricRule {
    pub metric: ValidationCatalogMetric,
    pub applicability: ValidationCatalogApplicability,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationCatalogStratum {
    /// Each complete low/middle/high bucket and the unknown bucket, even when empty.
    Market,
    Liquidity,
    /// All original categories and unknown; availability must come from actual historical evidence.
    HistoricalRegime,
    HistoricalIndustry,
}
impl ValidationCatalogStratum {
    pub const ALL: [Self; 4] = [
        Self::Market,
        Self::Liquidity,
        Self::HistoricalRegime,
        Self::HistoricalIndustry,
    ];
}

#[derive(Debug, Serialize)]
pub struct ValidationCatalogScope {
    pub scope: ValidationHypothesisScope,
    /// Original outcome positions, not selected successful rows or independent statistical groups.
    pub input_sources: Vec<usize>,
    pub failed_input_sources: Vec<usize>,
    pub no_alternative_selected: bool,
    /// Includes the four fixed B6 contrasts and every extra declared contrast for this exact scope.
    pub contrasts: Vec<Pair>,
}

/// Each variant specifies a complete product bundle, not one durable work unit.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationCatalogProduct {
    /// All original pages, eight components and five purposes; zero sources have no invented page.
    SourceEvaluation {
        source_index: usize,
    },
    /// Raw response/ranking diagnostics for all components and all five original purposes.
    SourceRawDiagnostics {
        source_index: usize,
    },
    /// Original daily detection/delay, association, independent-response and disagreement evidence.
    SourceEvidenceAudit {
        source_index: usize,
    },
    /// Complete Calibration-only fit, frozen mapping and support; may yield an unavailable result.
    Calibration {
        source_index: usize,
        component: Component,
    },
    /// All original sources, including non-Test/unknown connecting observations.
    CompleteDependencies,
    /// All seven metrics: original point, AP curve/reliability table, and each scalar's interval.
    ComponentTest {
        scope_index: usize,
        component: Component,
    },
    /// Five common-cohort losses: both sides and improvement; also retains component disagreement.
    /// Detector retains a not-applicable paired result, never a difference of separate populations.
    PairedTest {
        scope_index: usize,
        candidate: Component,
        baseline: Component,
    },
    /// All original buckets with complete component/contrast results and uncertainty, no best bucket.
    StratifiedTest {
        scope_index: usize,
        dimension: ValidationCatalogStratum,
    },
    /// Includes original/overridden trigger diagnostics, full denominators, failures and parameters.
    ScopeResult {
        scope_index: usize,
    },
    /// Coordinates refer to the complete normalized request, preserving even unavailable hypotheses.
    Hypothesis {
        family_index: usize,
        hypothesis_index: usize,
        scope_index: usize,
        contrast_index: usize,
    },
    HolmFamily {
        family_index: usize,
    },
    ReleaseDecision,
    Summary,
}

#[derive(Debug, Serialize)]
struct Contents {
    purposes: [ValidationEvaluationPurpose; 5],
    components: [Component; 8],
    metrics: Vec<ValidationCatalogMetricRule>,
    paired_metrics: [ValidationCatalogMetric; 5],
    common_pair_applicable: bool,
    /// Shared complete-graph dependency for all Test representatives, group counts and intervals.
    /// An available single source still cannot replace the complete graph with a successful subset.
    dependency_source_indices: Vec<usize>,
    failed_dependency_sources: Vec<usize>,
    scopes: Vec<ValidationCatalogScope>,
    products: Vec<ValidationCatalogProduct>,
}

/// Immutable obligations bound to actual complete outcomes. No caller-asserted input authority.
/// ```compile_fail
/// let _: dx::application::validation_product_catalog::ValidationProductCatalog<'_, '_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(c: &mut dx::application::validation_product_catalog::ValidationProductCatalog<'_, '_>) {
///     c.products().clear();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationProductCatalog<'i, 'o> {
    version: &'static str,
    request: ValidationProtocolRequest,
    inventory_hash: String,
    contents: Contents,
    content_hash: String,
    #[serde(skip)]
    inventory: &'i ValidationPlanningInventory<'o>,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl<'i, 'o> ValidationProductCatalog<'i, 'o> {
    /// `reserved` excludes this request and inventory, and includes all other live material.
    pub fn new(
        request: &ValidationProtocolRequest,
        inventory: &'i ValidationPlanningInventory<'o>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        if previous_visits < inventory.reference_visits() {
            return Err(conflict("validation_catalog_reset_visits").into());
        }
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        let rules = ValidationRules::baseline();
        let n = size(request, rules.maximum_request_bytes)?;
        let held = budget(
            rules.maximum_frozen_bytes,
            &[
                reserved,
                inventory.retained_bytes(),
                n,
                n,
                n,
                n,
                n,
                n,
                SCRATCH,
            ],
        )?;
        let request = bound_request(request, inventory.parent())?;
        let failed: Vec<_> = inventory
            .sources()
            .iter()
            .map(|outcome| matches!(outcome, ValidationPlanningOutcome::Failed(_)))
            .collect();
        let contents = contents(&request, inventory.parent(), &failed, &mut visits, check)?;
        let mut out = Self {
            version: VERSION,
            request,
            inventory_hash: inventory.content_hash().to_owned(),
            contents,
            content_hash: String::new(),
            inventory,
            retained: 0,
            reference_visits: 0,
        };
        let encoded = size(&out, rules.maximum_frozen_bytes)?;
        budget(
            rules.maximum_frozen_bytes,
            &[held, encoded, encoded, encoded],
        )?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = budget(
            rules.maximum_frozen_bytes,
            &[
                inventory.retained_bytes(),
                size(&out, rules.maximum_frozen_bytes)?,
                SCRATCH,
            ],
        )?;
        budget(rules.maximum_frozen_bytes, &[reserved, out.retained])?;
        out.reference_visits = visits;
        check()?;
        Ok(out)
    }
    pub fn request(&self) -> &ValidationProtocolRequest {
        &self.request
    }
    pub fn inventory(&self) -> &ValidationPlanningInventory<'o> {
        self.inventory
    }
    pub fn scopes(&self) -> &[ValidationCatalogScope] {
        &self.contents.scopes
    }
    pub fn products(&self) -> &[ValidationCatalogProduct] {
        &self.contents.products
    }
    pub fn metrics(&self) -> &[ValidationCatalogMetricRule] {
        &self.contents.metrics
    }
    pub fn failed_dependency_sources(&self) -> &[usize] {
        &self.contents.failed_dependency_sources
    }
    pub fn common_pair_applicable(&self) -> bool {
        self.contents.common_pair_applicable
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

fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_catalog_visits"))?;
    Ok(())
}
fn bound_request(
    request: &ValidationProtocolRequest,
    parent: &ValidationParentPlan,
) -> Result<ValidationProtocolRequest> {
    if request.content_hash(parent.build_fingerprint())? != parent.protocol_hash() {
        return Err(conflict("validation_catalog_parent_protocol").into());
    }
    request.normalized()
}

/// Private scalar planner, also exercised without reconstructing full upstream DB publications.
/// Only `new` can bind these obligations to physically verified outcomes.
fn contents(
    request: &ValidationProtocolRequest,
    parent: &ValidationParentPlan,
    failed: &[bool],
    visits: &mut usize,
    check: Check<'_>,
) -> Result<Contents> {
    if failed.len() + 1 != parent.total_stages() {
        return Err(conflict("validation_catalog_sources").into());
    }
    let mut scopes = Vec::with_capacity(parent.scenarios().len() + 1);
    let mut main = Vec::new();
    for (declared, original) in request.manifest.scenarios.iter().zip(parent.scenarios()) {
        tick(visits, check)?;
        if matches!(declared.evaluation, ValidationScenarioKind::Main { .. }) {
            let Binding::Actual { source_index } = original.binding else {
                return Err(conflict("validation_catalog_main_source").into());
            };
            main.push(source_index);
        }
    }
    scopes.push(scope(
        ValidationHypothesisScope::MainTests {},
        main,
        false,
        failed,
    ));
    for original in parent.scenarios() {
        tick(visits, check)?;
        let (sources, unselected) = match original.binding {
            Binding::Actual { source_index } | Binding::ReusedMain { source_index } => {
                (vec![source_index], false)
            }
            Binding::NoAlternativeSelected => (Vec::new(), true),
        };
        scopes.push(scope(
            ValidationHypothesisScope::ScenarioTest {
                scenario_id: original.scenario_id.clone(),
            },
            sources,
            unselected,
            failed,
        ));
    }
    // Add declared non-default contrasts only to their exact scope. Full hypotheses remain below.
    for family in &request.hypotheses.families {
        for hypothesis in &family.hypotheses {
            tick(visits, check)?;
            let index = scope_index(&scopes, &hypothesis.scope)?;
            scopes[index]
                .contrasts
                .push((hypothesis.candidate, hypothesis.baseline));
        }
    }
    for scope in &mut scopes {
        scope.contrasts = scope
            .contrasts
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
    }
    let mut products = Vec::new();
    let mut add = |product| -> Result<()> {
        tick(visits, check)?;
        products.push(product);
        Ok(())
    };
    for source_index in 0..failed.len() {
        add(ValidationCatalogProduct::SourceEvaluation { source_index })?;
        add(ValidationCatalogProduct::SourceRawDiagnostics { source_index })?;
        add(ValidationCatalogProduct::SourceEvidenceAudit { source_index })?;
        for component in Component::ALL {
            add(ValidationCatalogProduct::Calibration {
                source_index,
                component,
            })?;
        }
    }
    add(ValidationCatalogProduct::CompleteDependencies)?;
    for (scope_index, scope) in scopes.iter().enumerate() {
        for component in Component::ALL {
            add(ValidationCatalogProduct::ComponentTest {
                scope_index,
                component,
            })?;
        }
        for &(candidate, baseline) in &scope.contrasts {
            add(ValidationCatalogProduct::PairedTest {
                scope_index,
                candidate,
                baseline,
            })?;
        }
        for dimension in ValidationCatalogStratum::ALL {
            add(ValidationCatalogProduct::StratifiedTest {
                scope_index,
                dimension,
            })?;
        }
        add(ValidationCatalogProduct::ScopeResult { scope_index })?;
    }
    for (family_index, family) in request.hypotheses.families.iter().enumerate() {
        for (hypothesis_index, hypothesis) in family.hypotheses.iter().enumerate() {
            let scope_index = scope_index(&scopes, &hypothesis.scope)?;
            let contrast_index = scopes[scope_index]
                .contrasts
                .iter()
                .position(|p| *p == (hypothesis.candidate, hypothesis.baseline))
                .ok_or_else(|| conflict("validation_catalog_contrast"))?;
            add(ValidationCatalogProduct::Hypothesis {
                family_index,
                hypothesis_index,
                scope_index,
                contrast_index,
            })?;
        }
        add(ValidationCatalogProduct::HolmFamily { family_index })?;
    }
    add(ValidationCatalogProduct::ReleaseDecision)?;
    add(ValidationCatalogProduct::Summary)?;
    Ok(Contents {
        purposes: ValidationEvaluationPurpose::ALL,
        components: Component::ALL,
        metrics: metric_rules(request),
        paired_metrics: ValidationCatalogMetric::PAIRED,
        common_pair_applicable: request.manifest.track == ResearchTrack::Common,
        dependency_source_indices: (0..failed.len()).collect(),
        failed_dependency_sources: failed
            .iter()
            .enumerate()
            .filter_map(|(i, f)| f.then_some(i))
            .collect(),
        scopes,
        products,
    })
}
fn scope(
    scope: ValidationHypothesisScope,
    input_sources: Vec<usize>,
    no_alternative_selected: bool,
    failed: &[bool],
) -> ValidationCatalogScope {
    ValidationCatalogScope {
        scope,
        failed_input_sources: input_sources
            .iter()
            .copied()
            .filter(|i| failed[*i])
            .collect(),
        input_sources,
        no_alternative_selected,
        contrasts: [Component::B1, Component::B2, Component::B4, Component::B5]
            .into_iter()
            .map(|baseline| (Component::B6, baseline))
            .collect(),
    }
}
fn scope_index(
    scopes: &[ValidationCatalogScope],
    scope: &ValidationHypothesisScope,
) -> Result<usize> {
    scopes
        .iter()
        .position(|s| &s.scope == scope)
        .ok_or_else(|| conflict("validation_catalog_scope").into())
}
fn metric_rules(request: &ValidationProtocolRequest) -> Vec<ValidationCatalogMetricRule> {
    use ValidationCatalogApplicability as A;
    use ValidationCatalogMetric as M;
    ValidationCatalogMetric::ALL
        .into_iter()
        .map(|metric| {
            let applicability = match metric {
                M::MeanAbsoluteError | M::MeanSquaredError | M::MeanBias
                    if !matches!(
                        request.manifest.target.response,
                        ResearchResponse::Continuous {}
                    ) =>
                {
                    A::NotContinuousResponse
                }
                M::PrecisionRecallAveragePrecision
                | M::Brier
                | M::LogLoss
                | M::ReliabilityExpectedCalibrationError
                    if matches!(
                        request.release.event,
                        ValidationEventDefinition::NotApplicable {}
                    ) =>
                {
                    A::NoDeclaredEvent
                }
                _ => A::PendingOriginalEvaluation,
            };
            ValidationCatalogMetricRule {
                metric,
                applicability,
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "validation_product_catalog_tests.rs"]
pub(crate) mod tests;
