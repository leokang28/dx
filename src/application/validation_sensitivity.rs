//! Complete original scenario diagnostics. Parameter changes never imply successful fitting.
use super::{
    comparison_model_restoration::RestoredComparisonModels,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_dependency_inventory::ValidationDependencyScenarioBinding as Binding,
    validation_manifest::{ValidationModelAlternative, ValidationScenarioKind},
    validation_planning_inventory::ValidationPlanningOutcome as Outcome,
    validation_product_catalog::ValidationProductCatalog,
    validation_rolling_audit::ValidationCompleteRollingAudit,
    validation_sensitivity_source::{
        ValidationSensitivitySource, registered_validation_model_rules,
    },
};
use crate::domain::{
    policy::content_hash, research_capabilities::ResearchBaseline, state_inputs::conflict,
    validation_rules::ValidationRules,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-complete-sensitivity-v1";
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
        .ok_or_else(|| capacity("validation_sensitivity_visits"))?;
    Ok(())
}

#[path = "validation_sensitivity_models.rs"]
mod models;
pub use models::{
    ValidationSensitivityBatch, ValidationSensitivityBatches, ValidationSensitivityCandidate,
    ValidationSensitivityModel, ValidationSensitivityTraining,
};
#[path = "validation_sensitivity_parameters.rs"]
mod parameters;
pub use parameters::ValidationSensitivityParameterChange;

/// Both inputs are actual, immutable application proofs; neither accepts JSON authority.
#[derive(Clone, Copy, Debug)]
pub struct ValidationSensitivityInput<'a> {
    pub source: &'a ValidationSensitivitySource,
    pub models: &'a RestoredComparisonModels,
}

#[derive(Debug, Serialize)]
pub struct ValidationSensitivityOriginal<'a> {
    pub source_index: usize,
    /// Complete actual terminal failure/progress or complete original publication directory.
    pub outcome: Outcome<'a>,
    pub parameters: Option<&'a ValidationSensitivitySource>,
    pub models: Option<BTreeMap<ResearchBaseline, ValidationSensitivityModel<'a>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationSensitivityAssessment {
    OriginalSource,
    ThresholdReusesOriginal,
    TrainingWindowChanged,
    RegisteredModelRulesChanged,
    FailedOriginalSources,
    NoAlternativeSelected,
    ModelVersionSensitivityUnavailable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationSensitivityReason {
    OriginalSourceFailed,
    MainSourceFailed,
    NoAlternativeSelected,
    ModelVersionSensitivityUnavailable,
    SameRegisteredModelRules,
    CompleteRollingAuditUnavailable,
}
#[derive(Debug, Serialize)]
pub struct ValidationSensitivityScenario {
    pub scenario_id: String,
    pub fold_id: String,
    pub source_index: Option<usize>,
    pub main_source_index: Option<usize>,
    /// These assess the declaration against real sources, not fitting or statistical efficacy.
    pub assessment: ValidationSensitivityAssessment,
    pub reasons: Vec<ValidationSensitivityReason>,
    pub parameter_changes: Vec<ValidationSensitivityParameterChange>,
}

/// Only a complete original inventory and matching model/rolling proofs can construct this.
/// ```compile_fail
/// let _: dx::application::validation_sensitivity::ValidationSensitivityInventory<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(s: &mut dx::application::validation_sensitivity::ValidationSensitivityInventory<'_>) { s.scenarios().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationSensitivityInventory<'a> {
    version: &'static str,
    catalog_hash: String,
    planning_inventory_hash: String,
    registered_model_rules:
        Vec<super::validation_sensitivity_source::ValidationRegisteredModelRules>,
    failed_source_indices: Vec<usize>,
    sources: Vec<ValidationSensitivityOriginal<'a>>,
    scenarios: Vec<ValidationSensitivityScenario>,
    rolling_audit_hash: Option<String>,
    content_hash: String,
    #[serde(skip)]
    rolling: Option<&'a ValidationCompleteRollingAudit>,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationSensitivityInventory<'a> {
    pub fn sources(&self) -> &[ValidationSensitivityOriginal<'a>] {
        &self.sources
    }
    pub fn scenarios(&self) -> &[ValidationSensitivityScenario] {
        &self.scenarios
    }
    pub fn failed_source_indices(&self) -> &[usize] {
        &self.failed_source_indices
    }
    pub fn rolling_audit(&self) -> Option<&'a ValidationCompleteRollingAudit> {
        self.rolling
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

/// `reserved` covers other live values; catalog, original inputs and full rolling proof are charged here.
pub fn prepare_validation_sensitivity<'a>(
    catalog: &ValidationProductCatalog<'_, 'a>,
    inputs: &[ValidationSensitivityInput<'a>],
    rolling: Option<&'a ValidationCompleteRollingAudit>,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationSensitivityInventory<'a>> {
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    if previous_visits < catalog.reference_visits()
        || inputs
            .iter()
            .any(|i| previous_visits < i.source.reference_visits())
        || rolling.is_some_and(|r| previous_visits < r.reference_visits())
    {
        return Err(conflict("validation_sensitivity_reset_visits").into());
    }
    if inputs.len() > ValidationRules::baseline().maximum_scenarios {
        return Err(capacity("validation_sensitivity_sources").into());
    }
    let mut held = space(&[
        reserved,
        catalog.retained_bytes(),
        SCRATCH,
        rolling.map_or(0, |r| r.retained_bytes()),
    ])?;
    let mut indexed = BTreeMap::new();
    for input in inputs {
        tick(&mut visits, check)?;
        held = space(&[
            held,
            input.source.retained_bytes(),
            input
                .models
                .retained_bytes(ValidationRules::baseline().maximum_frozen_bytes)?,
        ])?;
        if indexed
            .insert(input.source.evidence().scenario_id.as_str(), *input)
            .is_some()
        {
            return Err(conflict("validation_sensitivity_duplicate_source").into());
        }
    }
    let inventory = catalog.inventory();
    let manifest = &catalog.request().manifest;
    let manifest_hash = content_hash(manifest)?;
    let mut sources = Vec::with_capacity(inventory.sources().len());
    let mut output_charge = SCRATCH;
    for (source_index, &outcome) in inventory.sources().iter().enumerate() {
        tick(&mut visits, check)?;
        let (parameters, models) = match outcome {
            Outcome::Failed(_) => (None, None),
            Outcome::Published(original) => {
                let input = indexed
                    .remove(original.scenario_id())
                    .ok_or_else(|| conflict("validation_sensitivity_missing_source"))?;
                let proof = input.source.evidence();
                if proof.manifest_hash != manifest_hash
                    || proof.planning_hash != original.content_hash()
                    || proof.source_hash != original.source_hash()
                    || proof.model_set_hash != input.models.content_hash()
                    || proof.training_hash != input.models.training().training().content_hash()
                    || proof.original_counts != *original.original_counts()
                {
                    return Err(conflict("validation_sensitivity_original_source").into());
                }
                let diagnostic = models::project(input, &mut visits, check)?;
                output_charge = space(&[output_charge, bytes(&diagnostic)?, SCRATCH])?;
                space(&[held, output_charge, output_charge, output_charge])?;
                (Some(input.source), Some(diagnostic))
            }
        };
        sources.push(ValidationSensitivityOriginal {
            source_index,
            outcome,
            parameters,
            models,
        });
    }
    if !indexed.is_empty() {
        return Err(conflict("validation_sensitivity_extra_source").into());
    }
    bind_rolling(catalog, &sources, rolling, &mut visits, check)?;
    let registry = registered_validation_model_rules()?.to_vec();
    let mut scenarios = Vec::with_capacity(manifest.scenarios.len());
    for (declared, original) in manifest
        .scenarios
        .iter()
        .zip(inventory.parent().scenarios())
    {
        tick(&mut visits, check)?;
        let source_index = binding_index(&original.binding);
        let main_id = match &declared.evaluation {
            ValidationScenarioKind::Main { .. } => None,
            ValidationScenarioKind::Threshold {
                main_scenario_id, ..
            }
            | ValidationScenarioKind::TrainingWindow {
                main_scenario_id, ..
            }
            | ValidationScenarioKind::ModelVersion {
                main_scenario_id, ..
            } => Some(main_scenario_id),
        };
        let main_index = main_id
            .map(|id| {
                inventory
                    .parent()
                    .scenarios()
                    .iter()
                    .find(|s| &s.scenario_id == id)
                    .and_then(|s| binding_index(&s.binding))
                    .ok_or_else(|| conflict("validation_sensitivity_main_source"))
            })
            .transpose()?;
        let own = source_index.and_then(|i| sources[i].parameters);
        let main = main_index.and_then(|i| sources[i].parameters);
        let mut changes = Vec::new();
        if let (Some(a), Some(b)) = (main, own) {
            changes =
                parameters::differences(a, b, space(&[held, output_charge])?, &mut visits, check)?;
        }
        if let (
            ValidationScenarioKind::Threshold {
                score_threshold, ..
            },
            Some(source),
        ) = (&declared.evaluation, own)
        {
            changes.push(parameters::threshold_change(
                &source.parameters().comparison.score_threshold,
                score_threshold,
            )?);
        }
        let (assessment, mut reasons) = assessment(
            &declared.evaluation,
            source_index.is_some() && own.is_none(),
            main_index.is_some() && main.is_none(),
            own.zip(main)
                .is_some_and(|(own, main)| own.registered_rules() != main.registered_rules()),
            registry.len(),
        );
        if let (ValidationScenarioKind::TrainingWindow { .. }, Some(a), Some(b)) =
            (&declared.evaluation, main, own)
            && (
                a.parameters().research.partitions.train.start,
                a.parameters().research.partitions.train.end,
            ) == (
                b.parameters().research.partitions.train.start,
                b.parameters().research.partitions.train.end,
            )
        {
            return Err(conflict("validation_sensitivity_unchanged_training_window").into());
        }
        if rolling.is_none() {
            reasons.push(ValidationSensitivityReason::CompleteRollingAuditUnavailable);
        }
        let scenario = ValidationSensitivityScenario {
            scenario_id: declared.scenario_id.clone(),
            fold_id: declared.fold_id.clone(),
            source_index,
            main_source_index: main_index,
            assessment,
            reasons,
            parameter_changes: changes,
        };
        output_charge = space(&[output_charge, bytes(&scenario)?, SCRATCH])?;
        space(&[held, output_charge, output_charge, output_charge])?;
        scenarios.push(scenario);
    }
    let mut out = ValidationSensitivityInventory {
        version: VERSION,
        catalog_hash: catalog.content_hash().into(),
        planning_inventory_hash: inventory.content_hash().into(),
        registered_model_rules: registry,
        failed_source_indices: catalog.failed_dependency_sources().to_vec(),
        sources,
        scenarios,
        rolling_audit_hash: rolling.map(|r| r.content_hash().into()),
        content_hash: String::new(),
        rolling,
        retained: 0,
        visits: 0,
    };
    let n = bytes(&out)?;
    space(&[held, output_charge, n, n, n, SCRATCH])?;
    tick(&mut visits, check)?;
    out.content_hash = content_hash(&(VERSION, &out))?;
    // Borrowed model/parameter and rolling bodies remain charged for the result's lifetime.
    out.retained = space(&[held - reserved, bytes(&out)?, SCRATCH])?;
    space(&[reserved, out.retained])?;
    out.visits = visits;
    check()?;
    Ok(out)
}

fn binding_index(binding: &Binding) -> Option<usize> {
    match binding {
        Binding::Actual { source_index } | Binding::ReusedMain { source_index } => {
            Some(*source_index)
        }
        Binding::NoAlternativeSelected => None,
    }
}

fn bind_rolling(
    catalog: &ValidationProductCatalog<'_, '_>,
    sources: &[ValidationSensitivityOriginal<'_>],
    rolling: Option<&ValidationCompleteRollingAudit>,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<()> {
    if catalog.failed_dependency_sources().is_empty() != rolling.is_some() {
        return Err(conflict("validation_sensitivity_complete_rolling_audit").into());
    }
    if let Some(rolling) = rolling {
        if rolling.scenarios() != catalog.inventory().parent().scenarios()
            || rolling.sources().len() != sources.len()
        {
            return Err(conflict("validation_sensitivity_rolling_inventory").into());
        }
        for (original, actual) in rolling.sources().iter().zip(sources) {
            tick(visits, check)?;
            let evidence = actual
                .parameters
                .ok_or_else(|| conflict("validation_sensitivity_rolling_failed_source"))?
                .evidence();
            if original.scenario_id != evidence.scenario_id
                || original.source_hash != evidence.source_hash
                || original.projection_hash != evidence.projection_hash
                || original.labels_hash != evidence.labels_hash
                || original.original_counts != evidence.original_counts
            {
                return Err(conflict("validation_sensitivity_rolling_source").into());
            }
        }
    }
    Ok(())
}

pub(super) fn assessment(
    kind: &ValidationScenarioKind,
    own_failed: bool,
    main_failed: bool,
    different_rules: bool,
    registered_versions: usize,
) -> (
    ValidationSensitivityAssessment,
    Vec<ValidationSensitivityReason>,
) {
    use ValidationSensitivityAssessment as A;
    use ValidationSensitivityReason as R;
    let mut reasons = Vec::new();
    if own_failed {
        reasons.push(R::OriginalSourceFailed);
    }
    if main_failed {
        reasons.push(R::MainSourceFailed);
    }
    let version = matches!(kind, ValidationScenarioKind::ModelVersion { .. });
    if version && registered_versions < 2 {
        reasons.push(R::ModelVersionSensitivityUnavailable);
    }
    if matches!(
        kind,
        ValidationScenarioKind::ModelVersion {
            alternative: ValidationModelAlternative::NoAlternativeSelected {},
            ..
        }
    ) {
        reasons.push(R::NoAlternativeSelected);
        return (A::NoAlternativeSelected, reasons);
    }
    if own_failed || main_failed {
        return (A::FailedOriginalSources, reasons);
    }
    let result = match kind {
        ValidationScenarioKind::Main { .. } => A::OriginalSource,
        ValidationScenarioKind::Threshold { .. } => A::ThresholdReusesOriginal,
        ValidationScenarioKind::TrainingWindow { .. } => A::TrainingWindowChanged,
        ValidationScenarioKind::ModelVersion { .. } => {
            if !different_rules {
                reasons.push(R::SameRegisteredModelRules);
            }
            if different_rules && registered_versions >= 2 {
                A::RegisteredModelRulesChanged
            } else {
                A::ModelVersionSensitivityUnavailable
            }
        }
    };
    (result, reasons)
}

#[cfg(test)]
#[path = "validation_sensitivity_tests.rs"]
mod tests;
