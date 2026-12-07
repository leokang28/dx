//! Bind declared scenarios to opaque original publications; no statistical eligibility is granted.
use super::{
    comparison_frozen_inputs::ValidatedComparisonHeader,
    comparison_model_restoration::RestoredComparisonModels,
    comparison_queries::{ComparisonReadContext, ComparisonReadOrigin, ComparisonView},
    comparison_samples::size,
    comparison_summary_preparation::budget,
    comparison_work_plan::ComparisonWorkKind,
    error::Result,
    validation_manifest::{ValidationManifest, ValidationModelAlternative, ValidationScenarioKind},
    validation_sources::{ValidationComparisonTemplate, ValidationSourceSelection},
};
use crate::domain::{
    policy::content_hash, research_request::ResearchRunRequest, state_inputs::conflict,
    validation_rules::ValidationRules,
};

pub const VALIDATION_SOURCE_VERSION: &str = "m4-validation-evaluation-source-v1";

/// References actual restored inputs, never a deserialized view or an asserted model list.
/// Even a zero population requires all seven original committed models.
/// ```compile_fail
/// let _: dx::application::validation_evaluation_source::ValidationEvaluationSource<'_> = serde_json::from_str("{}").unwrap();
/// ```
pub struct ValidationEvaluationSource<'a> {
    pub(super) origin: &'a ComparisonReadOrigin,
    pub(super) models: &'a RestoredComparisonModels,
    pub(super) header: ValidatedComparisonHeader<'a>,
    pub(super) rules: ValidationRules,
    pub(super) reserved: usize,
    pub(super) retained: usize,
    content_hash: String,
    scenario_id: String,
    source_scenario_id: String,
}

struct OriginalScope<'a> {
    research: &'a ResearchRunRequest,
    research_build: &'a str,
    comparison: &'a ValidationComparisonTemplate,
    context: &'a ComparisonReadContext,
}

fn source_identity(
    manifest: &ValidationManifest,
    scenario_id: &str,
    source_scenario_id: &str,
    context: &ComparisonReadContext,
    models_hash: &str,
    rules: &ValidationRules,
) -> Result<String> {
    Ok(content_hash(&(
        VALIDATION_SOURCE_VERSION,
        manifest,
        scenario_id,
        source_scenario_id,
        context,
        models_hash,
        rules,
    ))?)
}

// The normalized manifest is already complete and validated. This checks actual body semantics.
fn bind_scope<'a>(
    manifest: &'a ValidationManifest,
    scenario_id: &str,
    actual: &OriginalScope<'_>,
) -> Result<&'a str> {
    let scenario = manifest
        .scenarios
        .iter()
        .find(|s| s.scenario_id == scenario_id)
        .ok_or_else(|| conflict("validation_source_scenario"))?;
    let fold = manifest
        .folds
        .iter()
        .find(|f| f.fold_id == scenario.fold_id)
        .ok_or_else(|| conflict("validation_source_fold"))?;
    let (source_id, source, partitions) = match &scenario.evaluation {
        ValidationScenarioKind::Main { source } => (scenario_id, source, &fold.partitions),
        ValidationScenarioKind::TrainingWindow {
            source, partitions, ..
        } => (scenario_id, source, partitions),
        ValidationScenarioKind::ModelVersion {
            alternative: ValidationModelAlternative::Selected { source },
            ..
        } => (scenario_id, source, &fold.partitions),
        ValidationScenarioKind::ModelVersion { .. } => {
            return Err(conflict("validation_source_unselected").into());
        }
        ValidationScenarioKind::Threshold {
            main_scenario_id,
            score_threshold,
        } => {
            let main = manifest
                .scenarios
                .iter()
                .find(|s| &s.scenario_id == main_scenario_id)
                .ok_or_else(|| conflict("validation_source_main"))?;
            let ValidationScenarioKind::Main { source } = &main.evaluation else {
                return Err(conflict("validation_source_main").into());
            };
            if score_threshold.comparison != actual.comparison.score_threshold.comparison
                || score_threshold.value()? == actual.comparison.score_threshold.value()?
            {
                return Err(conflict("validation_source_threshold").into());
            }
            (main_scenario_id.as_str(), source, &fold.partitions)
        }
    };
    if actual.research.target.normalized()? != manifest.target
        || actual.research.track != manifest.track
        || &actual.research.partitions != partitions
    {
        return Err(conflict("validation_source_scope").into());
    }
    match source.as_ref() {
        ValidationSourceSelection::RegisteredRun {
            research,
            research_build_fingerprint,
            comparison,
            comparison_build_fingerprint,
        } => {
            // Original child business hashes exclude intent/retry; compare full declarations.
            if research.as_ref() != &actual.research.normalized()?
                || research_build_fingerprint != actual.research_build
                || comparison.as_ref() != actual.comparison
                || comparison_build_fingerprint != &actual.context.build_fingerprint
            {
                return Err(conflict("validation_source_reserved_children").into());
            }
        }
        ValidationSourceSelection::RetrospectiveReview { comparison } => {
            if comparison != actual.context {
                return Err(conflict("validation_source_fixed_context").into());
            }
        }
    }
    // Return the canonical manifest identity rather than borrowing the caller's id.
    Ok(manifest
        .scenarios
        .iter()
        .find(|s| s.scenario_id == source_id)
        .expect("validated source scenario exists")
        .scenario_id
        .as_str())
}

impl<'a> ValidationEvaluationSource<'a> {
    pub fn bind(
        manifest: &ValidationManifest,
        scenario_id: &str,
        origin: &'a ComparisonReadOrigin,
        models: &'a RestoredComparisonModels,
        rules: &ValidationRules,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<Self> {
        check()?;
        rules.validate()?;
        let maximum = rules.maximum_frozen_bytes;
        let declaration = size(manifest, rules.maximum_request_bytes)?;
        let reg = origin.registration();
        let view = origin.view();
        let original_bytes = size(&(reg, view), maximum)?;
        let model_bytes = models.retained_bytes(maximum)?;
        budget(
            maximum,
            &[
                reserved,
                original_bytes,
                original_bytes,
                model_bytes,
                model_bytes,
                declaration,
                declaration,
                declaration,
                declaration,
                8192,
            ],
        )?;
        let manifest = manifest.normalized()?;
        view.validate()?;
        if view.partial
            || view.original.partial
            || view.published_prediction_samples != view.original.counts.registered
            || view.plan.registered_samples() > rules.maximum_samples
        {
            return Err(conflict("validation_source_complete_publication").into());
        }
        let request = reg.request().normalized()?;
        let template = ValidationComparisonTemplate {
            intent_key: request.intent_key,
            score_threshold: request.score_threshold,
            outcome_event: request.outcome_event,
            rules: request.rules,
            retry: request.retry,
        };
        let source_scenario_id = bind_scope(
            &manifest,
            scenario_id,
            &OriginalScope {
                research: &view.original.configuration,
                research_build: &view.original.context.build_fingerprint,
                comparison: &template,
                context: &view.context,
            },
        )?
        .to_owned();
        models.validate_registration(reg)?;
        for (baseline, model) in models.models() {
            check()?;
            let index = view.units.iter().find(|entry|
                matches!(entry.unit.work, ComparisonWorkKind::Model { baseline: b, .. } if b == *baseline))
                .ok_or_else(|| conflict("validation_source_model_publication"))?;
            let publication = model.publication();
            if publication.ordinal != index.unit.ordinal
                || publication.content_hash != index.content_hash
                || publication
                    .committed_at
                    .max(publication.receipt_committed_at)
                    != index.available_at
            {
                return Err(conflict("validation_source_model_publication").into());
            }
        }
        // The opaque origin already restored the physical header; reuse its schema contract.
        let header = ValidatedComparisonHeader::for_registration(reg)?;
        let retained = budget(
            maximum,
            &[
                original_bytes,
                model_bytes,
                size(header.schema(), maximum)?,
                4096,
            ],
        )?;
        budget(
            maximum,
            &[
                reserved,
                retained,
                declaration,
                declaration,
                declaration,
                4096,
            ],
        )?;
        let content_hash = source_identity(
            &manifest,
            scenario_id,
            &source_scenario_id,
            &view.context,
            models.content_hash(),
            rules,
        )?;
        check()?;
        Ok(Self {
            origin,
            models,
            header,
            rules: rules.clone(),
            reserved,
            retained,
            content_hash,
            scenario_id: scenario_id.into(),
            source_scenario_id,
        })
    }
    pub fn view(&self) -> &ComparisonView {
        self.origin.view()
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn source_scenario_id(&self) -> &str {
        &self.source_scenario_id
    }
    /// Excludes the caller's already charged reservation.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    /// The inventory has admitted space and normalized the complete manifest already.
    pub(super) fn verify_dependency_manifest(
        &self,
        manifest: &ValidationManifest,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<()> {
        check()?;
        if self.scenario_id != self.source_scenario_id
            || self.content_hash
                != source_identity(
                    manifest,
                    &self.scenario_id,
                    &self.source_scenario_id,
                    &self.view().context,
                    self.models.content_hash(),
                    &self.rules,
                )?
        {
            return Err(conflict("validation_dependency_manifest").into());
        }
        let request = self.origin.registration().request();
        let template = ValidationComparisonTemplate {
            intent_key: request.intent_key.clone(),
            score_threshold: request.score_threshold.clone(),
            outcome_event: request.outcome_event.clone(),
            rules: request.rules.clone(),
            retry: request.retry.clone(),
        };
        let actual = OriginalScope {
            research: &self.view().original.configuration,
            research_build: &self.view().original.context.build_fingerprint,
            comparison: &template,
            context: &self.view().context,
        };
        for scenario in &manifest.scenarios {
            check()?;
            if let ValidationScenarioKind::Threshold {
                main_scenario_id, ..
            } = &scenario.evaluation
                && main_scenario_id == &self.scenario_id
            {
                bind_scope(manifest, &scenario.scenario_id, &actual)?;
            }
        }
        check()?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "validation_evaluation_source_tests.rs"]
mod tests;
