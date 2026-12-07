//! Original parameter and rule evidence; scenario differences and release eligibility stay separate.
use super::{
    comparison_queries::{ComparisonReadContext, ComparisonUnitIndex},
    comparison_request::ComparisonRequest,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_queries::ResearchReadContext,
    research_samples::ResearchSampleCounts,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_planning_source::ValidationPlanningSource,
    validation_rolling_labels::ValidationRollingLabelSource,
};
use crate::domain::{
    comparison_features::COMPARISON_FEATURE_VERSION,
    comparison_models::{COMPARISON_MODEL_VERSION, ComparisonModelSchema},
    comparison_rules::ComparisonRules,
    policy::content_hash,
    research_request::ResearchRunRequest,
    research_rules::ResearchRules,
    state_inputs::conflict,
    validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-sensitivity-source-v1";
const REGISTRY_VERSION: &str = "m4-validation-registered-model-rules-v1";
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
        .ok_or_else(|| capacity("validation_sensitivity_source_visits"))?;
    Ok(())
}

/// Current executable/readable rules, not an assertion that no external algorithm exists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationRegisteredModelRules {
    registry_version: &'static str,
    research_version: String,
    comparison_version: String,
    research_rules_hash: String,
    comparison_rules_hash: String,
    model_fields_version: String,
    feature_version: String,
    identity_hash: String,
}
impl ValidationRegisteredModelRules {
    pub fn identity_hash(&self) -> &str {
        &self.identity_hash
    }
    pub fn research_version(&self) -> &str {
        &self.research_version
    }
    pub fn comparison_version(&self) -> &str {
        &self.comparison_version
    }
    pub fn model_fields_version(&self) -> &str {
        &self.model_fields_version
    }
    pub fn feature_version(&self) -> &str {
        &self.feature_version
    }
}

pub fn registered_validation_model_rules() -> Result<[ValidationRegisteredModelRules; 1]> {
    let research = ResearchRules::baseline();
    let comparison = ComparisonRules::baseline();
    let mut entry = ValidationRegisteredModelRules {
        registry_version: REGISTRY_VERSION,
        research_version: research.version.clone(),
        comparison_version: comparison.version.clone(),
        research_rules_hash: research.content_hash()?,
        comparison_rules_hash: comparison.content_hash()?,
        model_fields_version: COMPARISON_MODEL_VERSION.into(),
        feature_version: COMPARISON_FEATURE_VERSION.into(),
        identity_hash: String::new(),
    };
    entry.identity_hash = content_hash(&(REGISTRY_VERSION, &entry))?;
    Ok([entry])
}

pub(super) fn registered(
    research: &ResearchRules,
    comparison: &ComparisonRules,
    model_fields_version: &str,
    feature_version: &str,
) -> Result<ValidationRegisteredModelRules> {
    // Existing validators reject unknown and same-version-altered policies, including legacy v1.
    let research_hash = research.content_hash()?;
    let comparison_hash = comparison.content_hash()?;
    registered_validation_model_rules()?
        .into_iter()
        .find(|r| {
            r.research_rules_hash == research_hash
                && r.comparison_rules_hash == comparison_hash
                && r.model_fields_version == model_fields_version
                && r.feature_version == feature_version
        })
        .ok_or_else(|| conflict("validation_sensitivity_unregistered_rules").into())
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationSensitivityParameters {
    pub research: ResearchRunRequest,
    pub comparison: ComparisonRequest,
    pub schema: ComparisonModelSchema,
}
#[derive(Clone, Debug, Serialize)]
pub struct ValidationSensitivityEvidence {
    pub manifest_hash: String,
    pub scenario_id: String,
    pub source_hash: String,
    pub planning_hash: String,
    pub research: ResearchReadContext,
    pub comparison: ComparisonReadContext,
    pub original_counts: ResearchSampleCounts,
    pub model_set_hash: String,
    pub training_hash: String,
    /// The original fixed public directory; no lease owner token is copied.
    pub models: Vec<ComparisonUnitIndex>,
    pub labels_hash: String,
    pub dependency_source_hash: String,
    pub projection_hash: String,
    pub preparation_hash: String,
    pub partition_hash: String,
    pub isolation_hash: String,
    pub dependency_hash: String,
    pub outcomes_hash: String,
}

/// Only complete actual source, publication and label proofs can construct this object.
/// ```compile_fail
/// let _: dx::application::validation_sensitivity_source::ValidationSensitivitySource = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(s: &mut dx::application::validation_sensitivity_source::ValidationSensitivitySource) { s.evidence().models.clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationSensitivitySource {
    version: &'static str,
    evidence: ValidationSensitivityEvidence,
    parameters: ValidationSensitivityParameters,
    registered_rules: ValidationRegisteredModelRules,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
    #[serde(skip)]
    starting_visits: usize,
}

impl ValidationSensitivitySource {
    /// Other live material is reserved separately; original source reservation remains charged.
    pub fn capture(
        source: &ValidationEvaluationSource<'_>,
        planning: &ValidationPlanningSource,
        labels: &ValidationRollingLabelSource,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        if previous_visits < planning.reference_visits().max(labels.reference_visits()) {
            return Err(conflict("validation_sensitivity_source_reset_visits").into());
        }
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        let held = space(&[
            reserved,
            source.reserved,
            source.retained_bytes(),
            planning.retained_bytes(),
            labels.retained_bytes(),
            SCRATCH,
        ])?;
        let view = source.view();
        if planning.source_hash() != source.content_hash()
            || planning.scenario_id() != source.scenario_id()
            || source.scenario_id() != source.source_scenario_id()
            || planning.original_context() != &view.original.context
            || planning.comparison_context() != &view.context
            || planning.original_counts() != &view.original.counts
            || planning.model_set_hash() != source.models.content_hash()
            || labels.source_hash() != source.content_hash()
            || labels.preparation_hash() != view.original.context.preparation_hash
            || labels.original_source_hash() != view.original.context.source_index_hash
            || labels.original_counts() != &view.original.counts
            || labels.target() != &view.original.configuration.target
            || labels.partitions() != &view.original.configuration.partitions
            || labels.isolation() != &view.original.configuration.isolation
        {
            return Err(conflict("validation_sensitivity_source_original_binding").into());
        }
        let parameters = ParameterInput {
            research: &view.original.configuration,
            comparison: source.origin.registration().request(),
            schema: source.header.schema(),
        };
        let registered_rules = registered(
            &parameters.research.rules,
            &parameters.comparison.rules,
            parameters.schema.model_fields_version(),
            parameters.schema.feature_version(),
        )?;
        let metadata = bytes(&(
            &parameters,
            planning.original_context(),
            planning.comparison_context(),
            planning.original_counts(),
            planning.models(),
            &registered_rules,
        ))?;
        space(&[held, metadata, metadata, metadata, metadata, SCRATCH])?;
        for model in planning.models() {
            tick(&mut visits, check)?;
            if !source
                .models
                .models()
                .values()
                .any(|actual| actual.content_hash() == model.content_hash)
            {
                return Err(conflict("validation_sensitivity_source_model").into());
            }
        }
        let evidence = ValidationSensitivityEvidence {
            manifest_hash: planning.manifest_hash().into(),
            scenario_id: planning.scenario_id().into(),
            source_hash: source.content_hash().into(),
            planning_hash: planning.content_hash().into(),
            research: planning.original_context().clone(),
            comparison: planning.comparison_context().clone(),
            original_counts: planning.original_counts().clone(),
            model_set_hash: planning.model_set_hash().into(),
            training_hash: source.models.training().training().content_hash().into(),
            models: planning.models().to_vec(),
            labels_hash: labels.content_hash().into(),
            dependency_source_hash: labels.dependency_source_hash().into(),
            projection_hash: labels.projection_hash().into(),
            preparation_hash: labels.preparation_hash().into(),
            partition_hash: labels.partition_hash().into(),
            isolation_hash: labels.isolation_hash().into(),
            dependency_hash: labels.dependency_hash().into(),
            outcomes_hash: labels.outcomes_hash().into(),
        };
        let parameters = parameters.copy();
        let mut out = Self {
            version: VERSION,
            evidence,
            parameters,
            registered_rules,
            content_hash: String::new(),
            retained: 0,
            visits: 0,
            starting_visits: previous_visits,
        };
        let n = bytes(&out)?;
        space(&[held, n, n, n, SCRATCH])?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = space(&[bytes(&out)?, SCRATCH])?;
        space(&[held, out.retained])?;
        out.visits = visits;
        check()?;
        Ok(out)
    }
    pub fn evidence(&self) -> &ValidationSensitivityEvidence {
        &self.evidence
    }
    pub fn parameters(&self) -> &ValidationSensitivityParameters {
        &self.parameters
    }
    pub fn registered_rules(&self) -> &ValidationRegisteredModelRules {
        &self.registered_rules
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
    pub fn starting_reference_visits(&self) -> usize {
        self.starting_visits
    }
}

#[derive(Serialize)]
struct ParameterInput<'a> {
    research: &'a ResearchRunRequest,
    comparison: &'a ComparisonRequest,
    schema: &'a ComparisonModelSchema,
}
impl ParameterInput<'_> {
    fn copy(&self) -> ValidationSensitivityParameters {
        ValidationSensitivityParameters {
            research: self.research.clone(),
            comparison: self.comparison.clone(),
            schema: self.schema.clone(),
        }
    }
}

#[cfg(test)]
#[path = "validation_sensitivity_source_tests.rs"]
mod tests;
