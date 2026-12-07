//! Borrow complete original discovery statistics, with actual publication authority.
use super::{
    comparison_body_queries::{ComparisonSummaryView, check_publication},
    comparison_queries::{ComparisonReadContext, ComparisonReadOrigin, ComparisonUnitIndex},
    comparison_samples::size,
    comparison_summary_preparation::budget,
    comparison_work_plan::ComparisonWorkKind,
    error::Result,
    research_samples::ResearchSampleCounts,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_manifest::ValidationManifest,
};
use crate::domain::{
    comparison_delay::ComparisonDelaySummary, comparison_detection::ComparisonDetectionSummary,
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-discovery-audit-v1";

/// Original published metrics, including every scope and unknown. No new statistical eligibility.
/// Threshold scenarios still read the original threshold here; sensitivity recomputation is separate.
/// ```compile_fail
/// let _: dx::application::validation_discovery::ValidationDiscoveryAudit<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationDiscoveryAudit<'a> {
    version: &'static str,
    scenario_id: String,
    source_scenario_id: String,
    evaluation_source_hash: String,
    original_context: &'a ComparisonReadContext,
    original_publication: &'a ComparisonUnitIndex,
    original_summary_hash: &'a str,
    original_model_set_hash: &'a str,
    original_counts: &'a ResearchSampleCounts,
    original_detection: &'a ComparisonDetectionSummary,
    original_delay: &'a ComparisonDelaySummary,
    content_hash: String,
}
impl<'a> ValidationDiscoveryAudit<'a> {
    pub fn bind(
        manifest: &ValidationManifest,
        scenario_id: &str,
        origin: &'a ComparisonReadOrigin,
        summary: &'a ComparisonSummaryView,
        rules: &ValidationRules,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<Self> {
        check()?;
        rules.validate()?;
        let view = origin.view();
        let publication = view
            .units
            .iter()
            .find(|u| u.unit.work == ComparisonWorkKind::Summary)
            .ok_or_else(|| conflict("validation_discovery_final_publication"))?;
        if summary.context != view.context
            || &summary.index != publication
            || summary.summary.unit() != &publication.unit
            || summary.summary.content_hash() != publication.content_hash
        {
            return Err(conflict("validation_discovery_original_publication").into());
        }
        check_publication(
            origin.registration(),
            &view.context,
            publication,
            summary.publication(),
            summary.summary.content_hash(),
        )?;
        let maximum = rules.maximum_frozen_bytes;
        // The summary's private models are skipped by Serialize. Source binding below accounts
        // for that same borrowed model set, without restoring or duplicating it.
        let held = budget(
            maximum,
            &[
                reserved,
                size(&(summary, summary.publication()), maximum)?,
                128 * 1024,
            ],
        )?;
        let source = ValidationEvaluationSource::bind(
            manifest,
            scenario_id,
            origin,
            summary.summary.models(),
            rules,
            held,
            check,
        )?;
        summary
            .summary
            .validate_registration(origin.registration())?;
        if summary.summary.original_counts() != &view.original.counts
            || summary.summary.model_set_hash() != source.models.content_hash()
            || summary.summary.detection().declared_sample_count()
                != view.original.counts.registered
            || summary.summary.delay().registered_samples() != view.original.counts.registered
        {
            return Err(conflict("validation_discovery_complete_population").into());
        }
        let predictions = || {
            view.units
                .iter()
                .filter(|u| matches!(u.unit.work, ComparisonWorkKind::Prediction { .. }))
        };
        if predictions().count() != summary.summary.prediction_publications().len() {
            return Err(conflict("validation_discovery_prediction_publications").into());
        }
        for (actual, expected) in summary
            .summary
            .prediction_publications()
            .iter()
            .zip(predictions())
        {
            check()?;
            actual.validate_binding(
                origin.registration(),
                expected.unit.ordinal,
                &expected.content_hash,
            )?;
            if actual.committed_at.max(actual.receipt_committed_at) != expected.available_at {
                return Err(conflict("validation_discovery_prediction_publications").into());
            }
        }
        let mut result = Self {
            version: VERSION,
            scenario_id: source.scenario_id().into(),
            source_scenario_id: source.source_scenario_id().into(),
            evaluation_source_hash: source.content_hash().into(),
            original_context: &view.context,
            original_publication: publication,
            original_summary_hash: summary.summary.content_hash(),
            original_model_set_hash: summary.summary.model_set_hash(),
            original_counts: summary.summary.original_counts(),
            original_detection: summary.summary.detection(),
            original_delay: summary.summary.delay(),
            content_hash: String::new(),
        };
        // One bounded output encoding fits alongside all borrowed source material. The identity
        // hashes immutable original roots; it never builds another full metrics JSON tree.
        budget(
            maximum,
            &[held, source.retained_bytes(), size(&result, maximum)?],
        )?;
        result.content_hash = content_hash(&(
            VERSION,
            &result.scenario_id,
            &result.source_scenario_id,
            &result.evaluation_source_hash,
            result.original_context,
            result.original_publication,
            result.original_summary_hash,
            result.original_model_set_hash,
            result.original_counts,
            result.original_detection.content_hash(),
            result.original_delay.content_hash(),
        ))?;
        check()?;
        Ok(result)
    }
    pub fn original_context(&self) -> &ComparisonReadContext {
        self.original_context
    }
    pub fn original_publication(&self) -> &ComparisonUnitIndex {
        self.original_publication
    }
    pub fn original_counts(&self) -> &ResearchSampleCounts {
        self.original_counts
    }
    pub fn original_detection(&self) -> &ComparisonDetectionSummary {
        self.original_detection
    }
    pub fn original_delay(&self) -> &ComparisonDelaySummary {
        self.original_delay
    }
    pub fn source_hash(&self) -> &str {
        &self.evaluation_source_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}
