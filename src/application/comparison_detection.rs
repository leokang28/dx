//! Original publication binding and bounded trigger pages; no durable comparison execution here.
pub use super::comparison_detection_models::{
    ComparisonDetectionModels, ComparisonLinearInputProof,
};
use super::{
    comparison_cohorts::validate_feature_ledger,
    comparison_detection_models::input,
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureLedger, size},
    error::Result,
    research_pages::{ResearchPageProgress, ResearchSamplePage},
    research_queries::{ResearchReadContext, ResearchView},
    research_samples::ResearchSampleCounts,
};
use crate::domain::{
    comparison_detection::{
        ComparisonDetectionBuilder, ComparisonDetectionContext, ComparisonDetectionSample,
        ComparisonDetectionSummary,
    },
    comparison_models::ComparisonModelSchema,
    comparison_trigger::{ComparisonTriggerPolicy, ComparisonTriggerRow, evaluate_trigger},
    policy::content_hash,
    state_inputs::conflict,
};
use serde::Serialize;

const VERSION: &str = "comparison-original-detection-v1";
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonBoundTriggerSample {
    pub ordinal: usize,
    pub original_sample_hash: String,
    pub feature_row_hash: String,
    pub snapshot_id: String,
    pub episode_id: String,
    pub triggers: Vec<ComparisonTriggerRow>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDetectionPage {
    version: String,
    original: ResearchReadContext,
    request_hash: String,
    feature_ledger_hash: String,
    ordinal: usize,
    original_page_hash: String,
    previous_page_hash: Option<String>,
    samples: Vec<ComparisonBoundTriggerSample>,
    content_hash: String,
}
impl ComparisonDetectionPage {
    /// Private, non-deserializable pages can only originate in the verified publication builder.
    pub(super) fn validate_for_delay(
        &self,
        ledger: &ComparisonDetectionLedger,
        ordinal: usize,
    ) -> Result<()> {
        if self.ordinal != ordinal
            || ledger.page_hashes.get(ordinal) != Some(&self.content_hash)
            || self.original != ledger.original
            || self.request_hash != ledger.request_hash
            || self.feature_ledger_hash != ledger.feature_ledger_hash
            || self.previous_page_hash.as_ref()
                != ordinal
                    .checked_sub(1)
                    .and_then(|i| ledger.page_hashes.get(i))
        {
            return Err(conflict("comparison_delay_original_page").into());
        }
        size(
            self,
            crate::domain::comparison_rules::ComparisonRules::baseline().maximum_batch_bytes,
        )?;
        Ok(())
    }
    pub fn samples(&self) -> &[ComparisonBoundTriggerSample] {
        &self.samples
    }
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDetectionLedger {
    version: String,
    original: ResearchReadContext,
    build_fingerprint: String,
    request_hash: String,
    feature_ledger_hash: String,
    original_counts: ResearchSampleCounts,
    page_hashes: Vec<String>,
    detection: ComparisonDetectionSummary,
    content_hash: String,
}
impl ComparisonDetectionLedger {
    pub fn original(&self) -> &ResearchReadContext {
        &self.original
    }
    pub fn original_counts(&self) -> &ResearchSampleCounts {
        &self.original_counts
    }
    pub fn page_hashes(&self) -> &[String] {
        &self.page_hashes
    }
    pub fn detection(&self) -> &ComparisonDetectionSummary {
        &self.detection
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

pub struct ComparisonDetectionLedgerBuilder<'a> {
    request: &'a ComparisonRequest,
    features: &'a ComparisonFeatureLedger,
    models: ComparisonDetectionModels<'a>,
    schema: ComparisonModelSchema,
    policy: ComparisonTriggerPolicy,
    progress: ResearchPageProgress<'a>,
    detection: ComparisonDetectionBuilder,
    page_hashes: Vec<String>,
    build: String,
}
impl<'a> ComparisonDetectionLedgerBuilder<'a> {
    /// The repository verifies the actual immutable view; every original page must follow.
    pub fn new(
        request: &'a ComparisonRequest,
        view: &'a ResearchView,
        features: &'a ComparisonFeatureLedger,
        models: ComparisonDetectionModels<'a>,
        build: &str,
    ) -> Result<Self> {
        let (schema, _) = validate_feature_ledger(request, view, features, build)?;
        // All proof bodies are bounded; per-model audits apply the smaller frozen-input budget.
        size(&(features, models), request.rules.maximum_source_bytes)?;
        models.validate(view, features, &schema, &request.rules)?;
        let policy = ComparisonTriggerPolicy::new(
            &view.configuration.target,
            &request.score_threshold,
            request.outcome_event.as_ref(),
            &request.rules,
        )?;
        let samples: Vec<_> = features
            .samples
            .iter()
            .map(|row| ComparisonDetectionSample {
                sample_id: row.original.sample_id.clone(),
                trigger_at: row.original.context.trigger_at,
            })
            .collect();
        let dates: Vec<_> = view
            .capabilities
            .sources
            .iter()
            .map(|day| {
                day.as_of
                    .with_timezone(&chrono_tz::Asia::Shanghai)
                    .date_naive()
            })
            .collect();
        size(
            &(features, &samples, &dates),
            request.rules.maximum_frozen_bytes,
        )?;
        let detection = ComparisonDetectionBuilder::new(
            ComparisonDetectionContext {
                policy: &policy,
                schema: &schema,
                track: view.configuration.track,
                samples: &samples,
                source_dates: &dates,
                rules: &request.rules,
            },
            &models.triggers(),
        )?;
        Ok(Self {
            request,
            features,
            models,
            schema,
            policy,
            progress: ResearchPageProgress::new(view)?,
            detection,
            page_hashes: vec![],
            build: build.into(),
        })
    }

    /// Returns a complete page for later publication. Failed pages change neither progress nor counts.
    pub fn accept(&mut self, original: &ResearchSamplePage) -> Result<ComparisonDetectionPage> {
        let mut progress = self.progress.clone();
        progress.accept(original)?;
        let rules = &self.request.rules;
        let models = self.models.triggers();
        let mut rows = vec![];
        for sample in &original.batch.samples {
            let feature = self
                .features
                .samples
                .get(sample.ordinal)
                .ok_or_else(|| conflict("comparison_detection_original_ordinal"))?;
            feature.validate_against(
                sample,
                self.schema.feature_schema_hash(),
                self.schema.definitions(),
                &self.features.sources,
                rules,
            )?;
            let values = models
                .iter()
                .map(|&model| {
                    evaluate_trigger(
                        &self.policy,
                        model,
                        &self.schema,
                        input(feature),
                        &self.features.sources,
                        rules,
                    )
                })
                .collect::<crate::domain::error::Result<Vec<_>>>()?;
            let row = ComparisonBoundTriggerSample {
                ordinal: sample.ordinal,
                original_sample_hash: sample.content_hash.clone(),
                feature_row_hash: feature.content_hash.clone(),
                snapshot_id: feature.original.snapshot_id.clone(),
                episode_id: feature.original.episode_id.clone(),
                triggers: values,
            };
            size(&row, rules.maximum_sample_bytes)?;
            rows.push(row);
        }
        let mut page = ComparisonDetectionPage {
            version: VERSION.into(),
            original: original.context.clone(),
            request_hash: self.features.request_hash.clone(),
            feature_ledger_hash: self.features.content_hash.clone(),
            ordinal: original.batch.ordinal,
            original_page_hash: original.batch.content_hash.clone(),
            previous_page_hash: self.page_hashes.last().cloned(),
            samples: rows,
            content_hash: String::new(),
        };
        size(&page, rules.maximum_batch_bytes)?;
        page.content_hash = content_hash(&(VERSION, &page))?;
        size(&page, rules.maximum_batch_bytes)?;
        self.detection.accept_rows(
            &page
                .samples
                .iter()
                .map(|row| row.triggers.as_slice())
                .collect::<Vec<_>>(),
        )?; // Final fallible action, itself atomic.
        self.progress = progress;
        self.page_hashes.push(page.content_hash.clone());
        Ok(page)
    }

    pub fn finish(self) -> Result<ComparisonDetectionLedger> {
        let counts = self.progress.finish()?;
        if counts != self.features.counts {
            return Err(conflict("comparison_detection_complete_population").into());
        }
        let mut ledger = ComparisonDetectionLedger {
            version: VERSION.into(),
            original: self.request.original.clone(),
            build_fingerprint: self.build,
            request_hash: self.features.request_hash.clone(),
            feature_ledger_hash: self.features.content_hash.clone(),
            original_counts: counts,
            page_hashes: self.page_hashes,
            detection: self.detection.finish()?,
            content_hash: String::new(),
        };
        size(
            &(self.features, &ledger),
            self.request.rules.maximum_frozen_bytes,
        )?;
        ledger.content_hash = content_hash(&(VERSION, &ledger))?;
        size(
            &(self.features, &ledger),
            self.request.rules.maximum_frozen_bytes,
        )?;
        Ok(ledger)
    }
}
