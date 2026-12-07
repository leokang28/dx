//! Original preparation conclusions and full capabilities, bound to actual immutable sources.
use super::{
    comparison_queries::ComparisonReadContext,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_queries::{ResearchReadContext, ResearchVisibleResult},
    validation_evaluation_source::ValidationEvaluationSource,
    validation_sensitivity_source::ValidationSensitivitySource,
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-release-source-v1";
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
        .ok_or_else(|| capacity("validation_release_source_visits"))?;
    Ok(())
}

/// The preparation-stage flags are preserved facts, never later comparison or release decisions.
/// Only an actual source and its original parameter proof can construct this owned evidence.
/// ```compile_fail
/// let _: dx::application::validation_release_source::ValidationReleaseSource = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn upgrade(p: &mut dx::application::validation_release_source::ValidationReleaseSource) {
///     p.original().content.research_eligible = true;
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationReleaseSource {
    version: &'static str,
    manifest_hash: String,
    scenario_id: String,
    source_hash: String,
    sensitivity_hash: String,
    research_context: ResearchReadContext,
    comparison_context: ComparisonReadContext,
    /// Own only the complete original conclusion, not the full research/comparison input bodies.
    original: ResearchVisibleResult,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}

impl ValidationReleaseSource {
    pub fn capture(
        source: &ValidationEvaluationSource<'_>,
        parameters: &ValidationSensitivitySource,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        if previous_visits < parameters.reference_visits() {
            return Err(conflict("validation_release_source_reset_visits").into());
        }
        let held = space(&[
            reserved,
            source.reserved,
            source.retained_bytes(),
            parameters.retained_bytes(),
            SCRATCH,
        ])?;
        let view = source.view();
        let evidence = parameters.evidence();
        let actual = &view.original;
        let original = actual
            .result
            .as_ref()
            .ok_or_else(|| conflict("validation_release_source_missing_result"))?;
        // Both inputs already prove complete physical restoration. Bind their exact original
        // bodies and contexts; a self-reported view is deliberately not an accepted argument.
        if source.scenario_id() != source.source_scenario_id()
            || source.scenario_id() != evidence.scenario_id
            || source.content_hash() != evidence.source_hash
            || actual.context != evidence.research
            || view.context != evidence.comparison
            || actual.configuration != parameters.parameters().research
            || view.configuration != parameters.parameters().comparison
            || source.header.schema() != &parameters.parameters().schema
            || source.models.content_hash() != evidence.model_set_hash
            || source.models.training().training().content_hash() != evidence.training_hash
            || actual.counts != evidence.original_counts
            || original.content.counts != actual.counts
            || original.content.dependencies != actual.dependencies
            || original.content.capabilities != actual.capabilities
            || original.content.capabilities.content_hash
                != parameters.parameters().schema.original_capabilities_hash()
            || actual.context.result_hash.as_deref() != Some(&original.content.content_hash)
        {
            return Err(conflict("validation_release_source_original_binding").into());
        }
        let n = bytes(&(original, &actual.context, &view.context, evidence))?;
        // Original bodies, owned copies and transient hash/encoding work share the same budget.
        space(&[held, n, n, n, n, n, n, n, n, SCRATCH])?;
        for day in &original.content.capabilities.sources {
            tick(&mut visits, check)?;
            for _ in &day.families {
                tick(&mut visits, check)?;
            }
        }
        for _ in &original.content.capabilities.baselines {
            tick(&mut visits, check)?;
        }
        for _ in &original.content.counts.stages {
            tick(&mut visits, check)?;
        }
        let mut out = Self {
            version: VERSION,
            manifest_hash: evidence.manifest_hash.clone(),
            scenario_id: source.scenario_id().into(),
            source_hash: source.content_hash().into(),
            sensitivity_hash: parameters.content_hash().into(),
            research_context: actual.context.clone(),
            comparison_context: view.context.clone(),
            original: original.clone(),
            content_hash: String::new(),
            retained: 0,
            visits: 0,
        };
        let output = bytes(&out)?;
        space(&[held, n, output, output, output, SCRATCH])?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = space(&[bytes(&out)?, SCRATCH])?;
        space(&[held, out.retained])?;
        out.visits = visits;
        check()?;
        Ok(out)
    }
    pub fn original(&self) -> &ResearchVisibleResult {
        &self.original
    }
    pub fn research_context(&self) -> &ResearchReadContext {
        &self.research_context
    }
    pub fn comparison_context(&self) -> &ComparisonReadContext {
        &self.comparison_context
    }
    pub fn manifest_hash(&self) -> &str {
        &self.manifest_hash
    }
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn sensitivity_hash(&self) -> &str {
        &self.sensitivity_hash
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
