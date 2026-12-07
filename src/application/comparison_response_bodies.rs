//! Named transport projections. Large numeric bodies stay borrowed and unchanged.
use super::{
    comparison_b0_preparation::PreparedComparisonB0,
    comparison_detection::ComparisonBoundTriggerSample,
    comparison_linear_preparation::{ComparisonCandidateBatchState, ComparisonCandidateResult},
    comparison_queries::{ComparisonReadContext, ComparisonUnitIndex, ComparisonView},
    comparison_statistics_restoration::ComparisonPublication,
    comparison_training::ComparisonTraining,
    comparison_tuning_preparation::PreparedComparisonTuning,
    comparison_work_plan::ComparisonWorkUnit,
    error::Result,
    research_samples::ResearchSampleCounts,
};
use crate::domain::{
    comparison_delay::ComparisonDelaySummary, comparison_detection::ComparisonDetectionSummary,
    comparison_trigger::ComparisonTriggerPolicy, policy::content_hash,
    research_capabilities::ResearchBaseline,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::BTreeMap;
use uuid::Uuid;

/// Opaque immutable publication identity. No lease token or claim generation.
#[derive(Debug, Serialize)]
pub struct ComparisonPublicationResponse<'a> {
    publication_id: String,
    job_id: Uuid,
    ordinal: usize,
    header_hash: &'a str,
    content_hash: &'a str,
    build_fingerprint: &'a str,
    committed_at: DateTime<Utc>,
    receipt_committed_at: DateTime<Utc>,
}
impl<'a> ComparisonPublicationResponse<'a> {
    pub(super) fn new(source: &'a ComparisonPublication) -> Result<Self> {
        Ok(Self {
            publication_id: content_hash(&("comparison-publication-reference-v1", source))?,
            job_id: source.job_id,
            ordinal: source.ordinal,
            header_hash: &source.header_hash,
            content_hash: &source.content_hash,
            build_fingerprint: &source.build_fingerprint,
            committed_at: source.committed_at,
            receipt_committed_at: source.receipt_committed_at,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct ComparisonDirectoryPayload<'a> {
    pub(super) view: &'a ComparisonView,
}

#[derive(Debug, Serialize)]
pub struct ComparisonTrainingPayload<'a> {
    pub(super) training: &'a ComparisonTraining,
    pub(super) publication: ComparisonPublicationResponse<'a>,
}

#[derive(Debug, Serialize)]
pub struct ComparisonCandidateBatchPayload<'a> {
    pub(super) samples: usize,
    pub(super) publication: ComparisonPublicationResponse<'a>,
    pub(super) model: &'a ComparisonCandidateBatchState,
}

#[derive(Debug, Serialize)]
pub struct ComparisonCandidatePayload<'a> {
    pub(super) version: &'a str,
    pub(super) job_id: Uuid,
    pub(super) header_hash: &'a str,
    pub(super) unit: &'a ComparisonWorkUnit,
    pub(super) registered_samples: usize,
    pub(super) training_hash: &'a str,
    pub(super) training_publication: Option<ComparisonPublicationResponse<'a>>,
    pub(super) batches: Vec<ComparisonCandidateBatchPayload<'a>>,
    pub(super) result: &'a ComparisonCandidateResult,
    /// Hash of the original internal preparation, not this public projection.
    pub(super) source_content_hash: &'a str,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComparisonModelPayloadBody<'a> {
    B0 {
        prepared: &'a PreparedComparisonB0,
    },
    Linear {
        candidates: Box<ComparisonCandidatePayload<'a>>,
        tuning: &'a PreparedComparisonTuning,
    },
}

#[derive(Debug, Serialize)]
pub struct ComparisonPublishedModelPayload<'a> {
    pub(super) model: ComparisonModelPayloadBody<'a>,
    pub(super) publication: ComparisonPublicationResponse<'a>,
    pub(super) source_content_hash: &'a str,
}

#[derive(Debug, Serialize)]
pub struct ComparisonModelPayload<'a> {
    pub(super) context: &'a ComparisonReadContext,
    pub(super) index: &'a ComparisonUnitIndex,
    pub(super) training: ComparisonTrainingPayload<'a>,
    pub(super) model: ComparisonPublishedModelPayload<'a>,
}

#[derive(Debug, Serialize)]
pub struct ComparisonSummaryBody<'a> {
    pub(super) version: &'a str,
    pub(super) job_id: Uuid,
    pub(super) header_hash: &'a str,
    pub(super) unit: &'a ComparisonWorkUnit,
    pub(super) model_set_hash: &'a str,
    pub(super) training_publication: ComparisonPublicationResponse<'a>,
    pub(super) model_publications: BTreeMap<ResearchBaseline, ComparisonPublicationResponse<'a>>,
    pub(super) original_counts: &'a ResearchSampleCounts,
    pub(super) prediction_publications: Vec<ComparisonPublicationResponse<'a>>,
    pub(super) detection: &'a ComparisonDetectionSummary,
    pub(super) delay: &'a ComparisonDelaySummary,
    pub(super) source_content_hash: &'a str,
}

#[derive(Debug, Serialize)]
pub struct ComparisonSummaryPayload<'a> {
    pub(super) context: &'a ComparisonReadContext,
    pub(super) index: &'a ComparisonUnitIndex,
    pub(super) summary: ComparisonSummaryBody<'a>,
}

#[derive(Debug, Serialize)]
pub struct ComparisonPredictionBody<'a> {
    pub(super) version: &'a str,
    pub(super) job_id: Uuid,
    pub(super) header_hash: &'a str,
    pub(super) model_set_hash: &'a str,
    pub(super) unit: &'a ComparisonWorkUnit,
    pub(super) input_page_hash: &'a str,
    pub(super) original_page_hash: &'a str,
    pub(super) first_sample: usize,
    pub(super) registered_samples: usize,
    pub(super) schema_hash: &'a str,
    pub(super) policy: &'a ComparisonTriggerPolicy,
    pub(super) model_publications: BTreeMap<ResearchBaseline, ComparisonPublicationResponse<'a>>,
    pub(super) samples: &'a [ComparisonBoundTriggerSample],
    pub(super) source_content_hash: &'a str,
}

#[derive(Debug, Serialize)]
pub struct ComparisonPredictionPayload<'a> {
    pub(super) context: &'a ComparisonReadContext,
    pub(super) index: &'a ComparisonUnitIndex,
    pub(super) input_page: usize,
    pub(super) next_input_page: Option<usize>,
    pub(super) prediction: ComparisonPredictionBody<'a>,
}

#[derive(Debug, Serialize)]
pub struct ComparisonExclusionPayload<'a> {
    pub(super) context: &'a ComparisonReadContext,
    pub(super) index: &'a ComparisonUnitIndex,
    pub(super) input_page: usize,
    pub(super) source_content_hash: &'a str,
    pub(super) scanned_samples: usize,
    pub(super) next_input_page: Option<usize>,
    pub(super) filter: super::comparison_pages::ComparisonExclusionFilter,
    pub(super) samples: &'a [ComparisonBoundTriggerSample],
}
