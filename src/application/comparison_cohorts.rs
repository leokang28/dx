//! Bind selection to every original publication row, with a shared freeze byte budget.
use super::{
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureLedger, ComparisonSampleBinding, size},
    error::Result,
    research_pages::{ResearchPageProgress, ResearchSamplePage},
    research_queries::{ResearchReadContext, ResearchView},
    research_samples::ResearchSampleCounts,
};
use crate::domain::{
    comparison_cohorts::{
        COMPARISON_COHORT_VERSION, ComparisonCohortInput, ComparisonSampleCohort,
        select_comparison_sample,
    },
    comparison_features::{COMPARISON_FEATURE_VERSION, ComparisonFeatureContext},
    comparison_models::{ComparisonModelSchema, comparison_model_schema},
    comparison_rules::ComparisonRules,
    error::DomainError,
    policy::content_hash,
    research_capabilities::{
        ResearchBaseline, ResearchBaselineCapability, ResearchCapabilityStatus,
    },
    research_dependencies::ResearchDependencySample,
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
    state_inputs::conflict,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonSelectionCounts {
    pub registered: usize,
    pub population: usize,
    pub outside_population: usize,
    /// Both label counts exclude rows outside registered partitions (no label read cutoff).
    pub known_labels: usize,
    pub unknown_labels: usize,
    pub original_partition_eligible: usize,
    pub features_available: usize,
    pub prediction_input_eligible: usize,
    pub label_use_eligible: usize,
    pub in_sample: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonScopeCounts {
    pub all: ComparisonSelectionCounts,
    pub stages: BTreeMap<ResearchStage, ComparisonSelectionCounts>,
    pub outside_partitions: ComparisonSelectionCounts,
}
impl Default for ComparisonScopeCounts {
    fn default() -> Self {
        Self {
            all: ComparisonSelectionCounts::default(),
            stages: ResearchStage::ALL
                .into_iter()
                .map(|s| (s, ComparisonSelectionCounts::default()))
                .collect(),
            outside_partitions: ComparisonSelectionCounts::default(),
        }
    }
}
struct Eligibility {
    features: bool,
    prediction: bool,
    label: bool,
    in_sample: bool,
}
impl ComparisonScopeCounts {
    fn observe(
        &mut self,
        original: &ComparisonSampleBinding,
        known: bool,
        eligibility: Eligibility,
    ) {
        let partition = original
            .isolation
            .stage
            .map_or(&mut self.outside_partitions, |s| {
                self.stages.get_mut(&s).expect("four fixed stages")
            });
        for counts in [&mut self.all, partition] {
            counts.registered += 1;
            counts.population += usize::from(original.population_member);
            counts.outside_population += usize::from(!original.population_member);
            counts.known_labels += usize::from(original.isolation.stage.is_some() && known);
            counts.unknown_labels += usize::from(original.isolation.stage.is_some() && !known);
            counts.original_partition_eligible +=
                usize::from(original.isolation.partition_eligible);
            counts.features_available += usize::from(eligibility.features);
            counts.prediction_input_eligible += usize::from(eligibility.prediction);
            counts.label_use_eligible += usize::from(eligibility.label);
            counts.in_sample += usize::from(eligibility.in_sample);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonCohortSummary {
    pub version: String,
    pub original: ResearchReadContext,
    pub build_fingerprint: String,
    pub request_hash: String,
    pub feature_ledger_hash: String,
    pub model_schema_hash: String,
    pub original_capabilities_hash: String,
    pub track: ResearchTrack,
    pub original_counts: ResearchSampleCounts,
    pub common_models: Vec<ResearchBaseline>,
    pub model_capabilities: BTreeMap<ResearchBaseline, ResearchBaselineCapability>,
    pub limited_scope: bool,
    pub research_eligible: bool,
    pub limitations: Vec<String>,
    pub common: ComparisonScopeCounts,
    pub models: BTreeMap<ResearchBaseline, ComparisonScopeCounts>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonCohortRow {
    pub ordinal: usize,
    pub original_sample_hash: String,
    /// Binds the complete original sample (including full labels) and numeric features.
    pub feature_row_hash: String,
    pub original_dependency: ResearchDependencySample,
    pub selection: ComparisonSampleCohort,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonCohortLedger {
    pub summary: ComparisonCohortSummary,
    pub samples: Vec<ComparisonCohortRow>,
    pub content_hash: String,
}
impl ComparisonCohortLedger {
    pub fn fingerprint(&self) -> Result<String> {
        size(self, ComparisonRules::baseline().maximum_frozen_bytes)?;
        Ok(content_hash(&(
            "comparison-cohort-ledger-v1",
            &self.summary,
            &self.samples,
        ))?)
    }
}

fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_cohort_bytes",
        "features and complete selection ledger exceed their shared freeze budget",
    )
}

/// Serialization matches the ledger with an empty row array; row bytes are accumulated once.
fn combined_size(
    summary: &impl Serialize,
    row_bytes: usize,
    feature_bytes: usize,
    maximum: usize,
) -> Result<usize> {
    #[derive(Serialize)]
    struct Envelope<'a, T: Serialize> {
        summary: &'a T,
        samples: &'a [ComparisonCohortRow],
        content_hash: String,
    }
    let base = size(
        &Envelope {
            summary,
            samples: &[],
            content_hash: "0".repeat(64),
        },
        maximum,
    )?;
    feature_bytes
        .checked_add(base)
        .and_then(|n| n.checked_add(row_bytes))
        .and_then(|n| n.checked_add(3))
        .filter(|n| *n <= maximum)
        .ok_or_else(|| capacity().into()) // Tuple brackets and comma.
}

/// Metadata and source inventory shared by both complete-page consumers.
pub(super) fn validate_feature_ledger(
    request: &ComparisonRequest,
    view: &ResearchView,
    features: &ComparisonFeatureLedger,
    build: &str,
) -> Result<(ComparisonModelSchema, usize)> {
    request.validate_original(view)?;
    let schema = comparison_model_schema(&view.capabilities, &request.rules)?;
    schema.validate_inventory(&features.definitions)?;
    let feature_bytes = size(features, request.rules.maximum_frozen_bytes)?;
    if features.original != request.original
        || features.request_hash != request.business_hash(build)?
        || features.schema_version != COMPARISON_FEATURE_VERSION
        || features.schema_hash != schema.feature_schema_hash()
        || features.content_hash != features.fingerprint()?
        || features.counts != view.counts
        || features.samples.len() != view.counts.registered
    {
        return Err(conflict("comparison_cohort_original_ledger").into());
    }
    let origin = &view.capabilities.sources[0]; // Full matrix validation requires nonempty days.
    for (id, source) in &features.sources {
        source.validate_for(&ComparisonFeatureContext {
            trigger_at: view.context.read_as_of,
            mode: origin.mode,
            provenance: origin.provenance,
        })?;
        if source.fingerprint()? != *id {
            return Err(conflict("comparison_cohort_sources").into());
        }
    }
    Ok((schema, feature_bytes))
}

pub struct ComparisonCohortBuilder<'a> {
    request: &'a ComparisonRequest,
    features: &'a ComparisonFeatureLedger,
    schema: ComparisonModelSchema,
    progress: ResearchPageProgress<'a>,
    ledger: ComparisonCohortLedger,
    feature_bytes: usize,
    row_bytes: usize,
}
impl<'a> ComparisonCohortBuilder<'a> {
    /// The repository must first verify the actual immutable view and publication bodies.
    pub fn new(
        request: &'a ComparisonRequest,
        view: &'a ResearchView,
        features: &'a ComparisonFeatureLedger,
        build: &str,
    ) -> Result<Self> {
        let (schema, feature_bytes) = validate_feature_ledger(request, view, features, build)?;
        let common_models: Vec<_> = ResearchBaseline::ALL
            .into_iter()
            .filter(|&b| {
                schema.model(b).capability().status != ResearchCapabilityStatus::Unsupported
            })
            .collect();
        let mut limitations = vec![
            "prediction_inputs_only_models_not_fitted".into(),
            "exploratory_not_research_eligible".into(),
        ];
        if common_models.len() != ResearchBaseline::ALL.len() {
            limitations.push("common_scope_excludes_unsupported_models".into());
        }
        if view.capabilities.limited_scope {
            limitations.push("original_source_capability_limits_retained".into());
        }
        if view.configuration.track == ResearchTrack::Detector {
            limitations.push("detector_model_specific_cohorts_not_incremental_comparison".into());
        }
        let summary = ComparisonCohortSummary {
            version: COMPARISON_COHORT_VERSION.into(),
            original: request.original.clone(),
            build_fingerprint: build.into(),
            request_hash: features.request_hash.clone(),
            feature_ledger_hash: features.content_hash.clone(),
            model_schema_hash: schema.content_hash().into(),
            original_capabilities_hash: schema.original_capabilities_hash().into(),
            track: view.configuration.track,
            original_counts: view.counts.clone(),
            common_models,
            model_capabilities: view.capabilities.baselines.clone(),
            limited_scope: view.capabilities.limited_scope,
            research_eligible: false,
            limitations,
            common: ComparisonScopeCounts::default(),
            models: ResearchBaseline::ALL
                .into_iter()
                .map(|b| (b, ComparisonScopeCounts::default()))
                .collect(),
        };
        combined_size(
            &summary,
            0,
            feature_bytes,
            request.rules.maximum_frozen_bytes,
        )?;
        Ok(Self {
            request,
            features,
            schema,
            progress: ResearchPageProgress::new(view)?,
            ledger: ComparisonCohortLedger {
                summary,
                samples: vec![],
                content_hash: "0".repeat(64),
            },
            feature_bytes,
            row_bytes: 0,
        })
    }

    /// A failed page never changes counters, accepted rows or original-page progress.
    pub fn accept(&mut self, page: &ResearchSamplePage) -> Result<()> {
        self.accept_reserved(page, 0)
    }

    /// Includes the borrowed complete feature ledger, not only selection rows.
    pub(crate) fn retained_bytes(&self) -> Result<usize> {
        combined_size(
            &self.ledger.summary,
            self.row_bytes,
            self.feature_bytes,
            self.request.rules.maximum_frozen_bytes,
        )
    }

    /// The range reader also reserves this owned schema while constructing rows.
    pub(crate) fn schema(&self) -> &ComparisonModelSchema {
        &self.schema
    }

    pub(crate) fn accept_reserved(
        &mut self,
        page: &ResearchSamplePage,
        reserved: usize,
    ) -> Result<()> {
        let rules = &self.request.rules;
        let original_summary_bytes = size(&self.ledger.summary, rules.maximum_frozen_bytes)?;
        let maximum = rules
            .maximum_frozen_bytes
            .checked_sub(reserved)
            .and_then(|n| n.checked_sub(original_summary_bytes))
            .ok_or_else(capacity)?;
        if page.batch.samples.len() > rules.batch_size {
            return Err(conflict("comparison_cohort_batch").into());
        }
        let mut rows = Vec::with_capacity(page.batch.samples.len());
        let mut summary = self.ledger.summary.clone();
        let mut row_bytes = self.row_bytes;
        let mut batch_bytes = 2usize;
        for (offset, original) in page.batch.samples.iter().enumerate() {
            let ordinal = self.ledger.samples.len() + offset;
            let features = self
                .features
                .samples
                .get(ordinal)
                .ok_or_else(|| conflict("comparison_cohort_sample_count"))?;
            if original.ordinal != ordinal {
                return Err(conflict("comparison_cohort_sample_order").into());
            }
            features.validate_against(
                original,
                self.schema.feature_schema_hash(),
                self.schema.definitions(),
                &self.features.sources,
                rules,
            )?;
            let binding = &features.original;
            let selection = select_comparison_sample(
                &self.schema,
                summary.track,
                ComparisonCohortInput {
                    context: &binding.context,
                    cells: &features.cells,
                    isolation: &binding.isolation,
                    label: binding.outcome.label.as_ref(),
                },
                &self.features.sources,
                rules,
            )?;
            let common_prediction = selection.common_features_available
                && binding.population_member
                && binding.isolation.stage.is_some();
            summary.common.observe(
                binding,
                selection.label_known,
                Eligibility {
                    features: selection.common_features_available,
                    prediction: common_prediction,
                    label: common_prediction
                        && selection.label_known
                        && binding.isolation.partition_eligible,
                    in_sample: common_prediction
                        && binding.isolation.stage == Some(ResearchStage::Train),
                },
            );
            for (baseline, model) in &selection.models {
                summary
                    .models
                    .get_mut(baseline)
                    .expect("seven fixed models")
                    .observe(
                        binding,
                        selection.label_known,
                        Eligibility {
                            features: model.features_available,
                            prediction: model.prediction_input_eligible,
                            label: model.label_use_eligible,
                            in_sample: model.in_sample,
                        },
                    );
            }
            let row = ComparisonCohortRow {
                ordinal,
                original_sample_hash: binding.original_sample_hash.clone(),
                feature_row_hash: features.content_hash.clone(),
                original_dependency: binding.dependency.clone(),
                selection,
            };
            let bytes = size(&row, rules.maximum_sample_bytes)?;
            batch_bytes = batch_bytes
                .checked_add(bytes + usize::from(!rows.is_empty()))
                .filter(|n| *n <= rules.maximum_batch_bytes)
                .ok_or_else(capacity)?;
            row_bytes = row_bytes
                .checked_add(bytes + usize::from(ordinal > 0))
                .ok_or_else(capacity)?;
            combined_size(&summary, row_bytes, self.feature_bytes, maximum)?;
            rows.push(row);
        }
        combined_size(&summary, row_bytes, self.feature_bytes, maximum)?;
        self.progress.accept(page)?;
        self.ledger.summary = summary;
        self.ledger.samples.extend(rows);
        self.row_bytes = row_bytes;
        Ok(())
    }

    pub fn finish(mut self) -> Result<ComparisonCohortLedger> {
        let counts = self.progress.finish()?;
        if counts != self.features.counts || self.ledger.samples.len() != counts.registered {
            return Err(conflict("comparison_cohort_complete_population").into());
        }
        self.ledger.content_hash = self.ledger.fingerprint()?;
        let expected = combined_size(
            &self.ledger.summary,
            self.row_bytes,
            self.feature_bytes,
            self.request.rules.maximum_frozen_bytes,
        )?;
        if expected
            != size(
                &(self.features, &self.ledger),
                self.request.rules.maximum_frozen_bytes,
            )?
        {
            return Err(conflict("comparison_cohort_byte_accounting").into());
        }
        Ok(self.ledger)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_cohort_combined_budget_counts_metadata_growth_utf8_and_separators() {
        let features = serde_json::json!({"synthetic_features":"原值"});
        let feature_bytes = serde_json::to_vec(&features).unwrap().len();
        for count in [0usize, 1, 2, 9, 10] {
            let summary = serde_json::json!({"synthetic_count":count,"reason":"完整"});
            let samples = vec![serde_json::json!({"synthetic_row":"é"}); count];
            let row_bytes = samples
                .iter()
                .map(|r| serde_json::to_vec(r).unwrap().len())
                .sum::<usize>()
                + count.saturating_sub(1);
            let ledger = serde_json::json!({"summary":summary,"samples":samples,"content_hash":"0".repeat(64)});
            let expected = serde_json::to_vec(&(&features, &ledger)).unwrap().len();
            assert_eq!(
                combined_size(&summary, row_bytes, feature_bytes, expected).unwrap(),
                expected
            );
            assert_eq!(
                combined_size(&summary, row_bytes, feature_bytes, expected - 1)
                    .unwrap_err()
                    .code(),
                "capacity_exceeded"
            );
        }
        assert!(combined_size(&(), usize::MAX, feature_bytes, usize::MAX).is_err());
        assert!(combined_size(&(), 1, usize::MAX, usize::MAX).is_err());
    }
}
