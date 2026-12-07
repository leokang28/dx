//! Private report input shapes; no conversion to execution or persistence proofs.
use crate::application::comparison_pages::ComparisonExclusionFilter;
use crate::application::comparison_queries::ComparisonReadContext;
use crate::application::comparison_queries::ComparisonUnitIndex;
use crate::application::comparison_queries::ComparisonView;
use crate::application::comparison_work_plan::ComparisonWorkUnit;
use crate::application::research_samples::ResearchSampleCounts;
use crate::domain::comparison_cohorts::ComparisonCohortExclusion;
use crate::domain::comparison_cohorts::ComparisonModelCohort;
use crate::domain::comparison_features::ComparisonFeatureContext;
use crate::domain::comparison_rules::ComparisonThreshold;
use crate::domain::error::DomainError;
use crate::domain::research_capabilities::ResearchBaseline;
use crate::domain::research_capabilities::ResearchBaselineCapability;
use crate::domain::research_isolation::ResearchIsolatedSample;
use crate::domain::research_labels::ResearchLabel;
use crate::domain::research_partitions::ResearchStage;
use crate::domain::research_request::ResearchTarget;
use crate::domain::research_request::ResearchTrack;
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

// Shape of src/domain/comparison_b0.rs::ComparisonB0Control.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonB0Control {
    pub(super) kind: ComparisonB0ControlKind,
    pub(super) status: ComparisonB0ControlStatus,
    pub(super) value: Option<String>,
    pub(super) error: Option<DomainError>,
}

// Shape of src/domain/comparison_b0.rs::ComparisonB0ControlKind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonB0ControlKind {
    TrainingRate,
    TrainingMean,
    SeededUniformScore,
    SeededTrainingResponse,
}

// Shape of src/domain/comparison_b0.rs::ComparisonB0ControlStatus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonB0ControlStatus {
    Available,
    NoTrainingData,
    NumericalFailure,
    InputExcluded,
}

// Shape of src/domain/comparison_b0.rs::ComparisonB0Draw.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonB0Draw {
    pub(super) hash: String,
    pub(super) training_index: Option<usize>,
    pub(super) training_sample_id: Option<String>,
}

// Shape of src/domain/comparison_b0.rs::ComparisonB0Model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonB0Model {
    pub(super) version: String,
    pub(super) rules_hash: String,
    pub(super) schema_hash: String,
    pub(super) original_capability: ResearchBaselineCapability,
    pub(super) target: ResearchTarget,
    pub(super) track: ResearchTrack,
    pub(super) random_seed: String,
    pub(super) common_models: Vec<ResearchBaseline>,
    pub(super) registered_samples: usize,
    pub(super) original_input_hash: String,
    pub(super) training_pool: Vec<ComparisonB0TrainingResponse>,
    pub(super) positive_samples: Option<usize>,
    pub(super) training_state: ComparisonB0TrainingState,
    pub(super) historical: ComparisonB0Control,
    pub(super) parameter_hash: String,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_b0.rs::ComparisonB0Prediction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonB0Prediction {
    pub(super) sample_id: String,
    pub(super) model_hash: String,
    pub(super) selection_hash: String,
    pub(super) training_state: ComparisonB0TrainingState,
    pub(super) in_sample: bool,
    pub(super) label_use_eligible: bool,
    pub(super) input_exclusions: Vec<ComparisonCohortExclusion>,
    pub(super) historical: ComparisonB0Control,
    pub(super) random: ComparisonB0Control,
    pub(super) draw: Option<ComparisonB0Draw>,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_b0.rs::ComparisonB0TrainingResponse.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonB0TrainingResponse {
    pub(super) sample_id: String,
    pub(super) original_label_hash: String,
    pub(super) value: String,
}

// Shape of src/domain/comparison_b0.rs::ComparisonB0TrainingState.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonB0TrainingState {
    NoTrainingData,
    SingleClass,
    Available,
}

// Shape of src/application/comparison_detection.rs::ComparisonBoundTriggerSample.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonBoundTriggerSample {
    pub(super) ordinal: usize,
    pub(super) original_sample_hash: String,
    pub(super) feature_row_hash: String,
    pub(super) snapshot_id: String,
    pub(super) episode_id: String,
    pub(super) triggers: Vec<ComparisonTriggerRow>,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonCandidateBatchPayload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonCandidateBatchPayload {
    pub(super) samples: usize,
    pub(super) publication: ComparisonPublicationResponse,
    pub(super) model: ComparisonCandidateBatchState,
}

// Shape of src/application/comparison_linear_preparation.rs::ComparisonCandidateBatchState.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonCandidateBatchState {
    Calculated {
        scale_status: ComparisonScaleStatus,
        statistics_hash: String,
    },
    NumericalFailure {
        stage: ComparisonStatisticsFailureStage,
        error: DomainError,
    },
}

// Shape of src/domain/comparison_linear.rs::ComparisonCandidateFailure.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonCandidateFailure {
    pub(super) stage: ComparisonCandidateFailureStage,
    pub(super) batch: Option<usize>,
    pub(super) error: DomainError,
}

// Shape of src/domain/comparison_linear.rs::ComparisonCandidateFailureStage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonCandidateFailureStage {
    Scaling,
    Statistics,
    Aggregation,
}

// Shape of src/domain/comparison_linear.rs::ComparisonCandidateFit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonCandidateFit {
    pub(super) penalty: String,
    pub(super) status: ComparisonCandidateFitStatus,
    pub(super) solution: Option<ComparisonL2Solution>,
    pub(super) error: Option<DomainError>,
}

// Shape of src/domain/comparison_linear.rs::ComparisonCandidateFitStatus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonCandidateFitStatus {
    Fitted,
    TrainingUnavailable,
    NumericalFailure,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonCandidatePayload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonCandidatePayload {
    pub(super) version: String,
    pub(super) job_id: Uuid,
    pub(super) header_hash: String,
    pub(super) unit: ComparisonWorkUnit,
    pub(super) registered_samples: usize,
    pub(super) training_hash: String,
    pub(super) training_publication: Option<ComparisonPublicationResponse>,
    pub(super) batches: Vec<ComparisonCandidateBatchPayload>,
    pub(super) result: ComparisonCandidateResult,
    /// Hash of the original internal preparation, not this public projection.
    pub(super) source_content_hash: String,
}

// Shape of src/application/comparison_linear_preparation.rs::ComparisonCandidateResult.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonCandidateResult {
    Calculated {
        statistics: Box<ComparisonStatistics>,
        candidates: Box<ComparisonLinearCandidates>,
    },
    NumericalFailure {
        failure: ComparisonCandidateFailure,
    },
}

// Shape of src/domain/comparison_linear.rs::ComparisonCandidateScore.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonCandidateScore {
    pub(super) penalty: String,
    pub(super) status: ComparisonCandidateScoreStatus,
    pub(super) value: Option<String>,
    pub(super) error: Option<DomainError>,
}

// Shape of src/domain/comparison_linear.rs::ComparisonCandidateScoreStatus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonCandidateScoreStatus {
    Available,
    TrainingUnavailable,
    FitNumericalFailure,
    InputExcluded,
    NumericalFailure,
}

// Shape of src/domain/comparison_linear.rs::ComparisonCandidateSelection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonCandidateSelection {
    NotSelected,
}

// Shape of src/domain/comparison_detection_counts.rs::ComparisonCoverage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonCoverage {
    pub(super) status: ComparisonCoverageStatus,
    pub(super) numerator: usize,
    pub(super) denominator: usize,
    pub(super) value: Option<String>,
}

// Shape of src/domain/comparison_detection_counts.rs::ComparisonCoverageStatus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonCoverageStatus {
    Available,
    IncompletePredictions,
    NoPositiveDenominator,
    NotApplicable,
    ModelUnavailable,
    Unsupported,
}

// Shape of src/domain/comparison_delay.rs::ComparisonDelayStatus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonDelayStatus {
    NoPopulationSamples,
    Unsupported,
    ModelUnavailable,
    Unknown,
    NotTriggered,
    Observed,
    EarlierPredictionUnknown,
}

// Shape of src/domain/comparison_delay.rs::ComparisonDelaySummary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonDelaySummary {
    pub(super) version: String,
    pub(super) detection_summary_hash: String,
    pub(super) registered_samples: usize,
    pub(super) detectors: Vec<ComparisonDetectorIdentity>,
    pub(super) episodes: Vec<ComparisonEpisodeDelay>,
    pub(super) event_lead_lag: Option<String>,
    pub(super) event_lead_lag_reason: String,
    pub(super) research_eligible: bool,
    pub(super) limitations: Vec<String>,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_detection_counts.rs::ComparisonDetectionCounts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonDetectionCounts {
    pub(super) registered: usize,
    pub(super) population: usize,
    pub(super) outside_population: usize,
    pub(super) known_labels: usize,
    pub(super) unknown_labels: usize,
    pub(super) features_available: usize,
    pub(super) prediction_input_eligible: usize,
    pub(super) label_use_eligible: usize,
    pub(super) in_sample: usize,
    pub(super) predicted: usize,
    pub(super) unknown_prediction: usize,
    pub(super) triggered: usize,
    pub(super) not_triggered: usize,
    pub(super) positive: usize,
    pub(super) negative: usize,
    pub(super) unknown_event: usize,
    pub(super) not_applicable_event: usize,
    pub(super) eligible_positive: usize,
    pub(super) eligible_negative: usize,
    pub(super) predictable_eligible_positive: usize,
    pub(super) eligible_positive_without_prediction: usize,
    pub(super) eligible_not_triggered_positive: usize,
    pub(super) eligible_triggered_positive: usize,
    pub(super) eligible_triggered_negative: usize,
    pub(super) triggered_positive: usize,
    pub(super) triggered_negative: usize,
    pub(super) triggered_unknown: usize,
    pub(super) triggered_not_applicable: usize,
    pub(super) evaluation_excluded_triggers: usize,
    pub(super) input_exclusions: BTreeMap<ComparisonCohortExclusion, usize>,
    pub(super) label_exclusions: BTreeMap<ComparisonCohortExclusion, usize>,
    pub(super) event_exclusions: BTreeMap<ComparisonOutcomeEventExclusion, usize>,
    pub(super) prediction_unknown_reasons: BTreeMap<ComparisonTriggerUnknown, usize>,
}

// Shape of src/domain/comparison_detection_counts.rs::ComparisonDetectionMetrics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonDetectionMetrics {
    pub(super) counts: ComparisonDetectionCounts,
    pub(super) conditional_coverage: ComparisonCoverage,
    pub(super) predictable_coverage: ComparisonCoverage,
    /// Actual daily rows expose this count per source date; no cross-stage daily average.
    pub(super) known_false_positive_triggers: Option<usize>,
}

// Shape of src/domain/comparison_delay.rs::ComparisonDetectionPoint.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonDetectionPoint {
    // Field order defines stable selection: actual timestamp first, then original identities.
    pub(super) trigger_at: DateTime<Utc>,
    pub(super) sample_id: String,
    pub(super) snapshot_id: String,
}

// Shape of src/domain/comparison_detection_counts.rs::ComparisonDetectionScopes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonDetectionScopes {
    /// Audit totals only: never a Train/Tune/Calibration/Test mixed performance ratio.
    pub(super) all: ComparisonDetectionCounts,
    pub(super) stages: BTreeMap<ResearchStage, ComparisonDetectionMetrics>,
    pub(super) outside_partitions: ComparisonDetectionCounts,
}

// Shape of src/domain/comparison_detection.rs::ComparisonDetectionSummary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonDetectionSummary {
    pub(super) version: String,
    pub(super) policy_hash: String,
    pub(super) schema_hash: String,
    pub(super) track: ResearchTrack,
    pub(super) declared_sample_count: usize,
    pub(super) source_dates: Vec<NaiveDate>,
    pub(super) plan_hash: String,
    pub(super) input_hash: String,
    pub(super) research_eligible: bool,
    pub(super) limitations: Vec<String>,
    pub(super) detectors: Vec<ComparisonDetectorSummary>,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_delay.rs::ComparisonDetectorDelay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonDetectorDelay {
    pub(super) counts: ComparisonDetectionCounts,
    pub(super) first_observed_trigger: Option<ComparisonDetectionPoint>,
    pub(super) first_unknown_prediction: Option<ComparisonDetectionPoint>,
    pub(super) status: ComparisonDelayStatus,
    /// Exact elapsed natural time from the episode's registered-union reference. Not trading sessions.
    pub(super) relative_microseconds: Option<String>,
}

// Shape of src/domain/comparison_detection.rs::ComparisonDetectorIdentity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonDetectorIdentity {
    pub(super) baseline: ResearchBaseline,
    pub(super) component: ComparisonTriggerComponentKind,
    pub(super) model_hash: String,
    pub(super) tuning_hash: Option<String>,
    pub(super) original_capability: ResearchBaselineCapability,
    pub(super) predictor_available: bool,
}

// Shape of src/domain/comparison_detection.rs::ComparisonDetectorSummary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonDetectorSummary {
    pub(super) identity: ComparisonDetectorIdentity,
    pub(super) total: ComparisonDetectionScopes,
    pub(super) days: BTreeMap<NaiveDate, ComparisonDetectionScopes>,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonDirectoryPayload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonDirectoryPayload {
    pub(super) view: ComparisonView,
}

// Shape of src/domain/comparison_delay.rs::ComparisonEpisodeDelay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonEpisodeDelay {
    pub(super) episode_id: String,
    pub(super) registered: usize,
    pub(super) population: usize,
    pub(super) reference: Option<ComparisonDetectionPoint>,
    /// Only original scopes with samples; None retains rows outside all four partitions.
    pub(super) scopes: Vec<ComparisonStageDelay>,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonExclusionPayload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonExclusionPayload {
    pub(super) context: ComparisonReadContext,
    pub(super) index: ComparisonUnitIndex,
    pub(super) input_page: usize,
    pub(super) source_content_hash: String,
    pub(super) scanned_samples: usize,
    pub(super) next_input_page: Option<usize>,
    pub(super) filter: ComparisonExclusionFilter,
    pub(super) samples: Vec<ComparisonBoundTriggerSample>,
}

// Shape of src/domain/comparison_l2.rs::ComparisonL2Solution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonL2Solution {
    pub(super) version: String,
    pub(super) rules_hash: String,
    pub(super) penalty: String,
    pub(super) training_moments_hash: String,
    pub(super) sample_count: usize,
    pub(super) dimensions: usize,
    pub(super) mean_x: Vec<String>,
    pub(super) mean_y: String,
    pub(super) equation: ComparisonNormalEquation,
    pub(super) pivot_rows: Vec<usize>,
    pub(super) coefficients: Vec<String>,
    pub(super) intercept: String,
    pub(super) residual: ComparisonResidual,
    pub(super) parameter_hash: String,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_linear.rs::ComparisonLinearCandidates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonLinearCandidates {
    pub(super) version: String,
    pub(super) rules_hash: String,
    pub(super) schema_hash: String,
    pub(super) target: ResearchTarget,
    pub(super) original_capability: ResearchBaselineCapability,
    pub(super) scaler: ComparisonScaler,
    pub(super) statistics_hash: String,
    pub(super) registered_samples: usize,
    pub(super) training: ComparisonTrainingEligibility,
    pub(super) candidates: Vec<ComparisonCandidateFit>,
    pub(super) selection: ComparisonCandidateSelection,
    pub(super) parameter_hash: String,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_linear.rs::ComparisonLinearPrediction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonLinearPrediction {
    pub(super) sample_id: String,
    pub(super) model_hash: String,
    pub(super) selection_hash: String,
    pub(super) selection: ComparisonCandidateSelection,
    pub(super) input_exclusions: Vec<ComparisonCohortExclusion>,
    pub(super) in_sample: bool,
    pub(super) label_use_eligible: bool,
    pub(super) transformed: Option<ComparisonScaledRow>,
    pub(super) transform_error: Option<DomainError>,
    pub(super) scores: Vec<ComparisonCandidateScore>,
    pub(super) content_hash: String,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonModelPayload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonModelPayload {
    pub(super) context: ComparisonReadContext,
    pub(super) index: ComparisonUnitIndex,
    pub(super) training: ComparisonTrainingPayload,
    pub(super) model: ComparisonPublishedModelPayload,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonModelPayloadBody.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonModelPayloadBody {
    B0 {
        prepared: Box<PreparedComparisonB0>,
    },
    Linear {
        candidates: Box<ComparisonCandidatePayload>,
        tuning: Box<PreparedComparisonTuning>,
    },
}

// Shape of src/domain/comparison_statistics.rs::ComparisonMoments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonMoments {
    pub(super) eligible_samples: usize,
    pub(super) sample_count: usize,
    pub(super) positive_samples: Option<usize>,
    pub(super) combined_groups: BTreeSet<String>,
    pub(super) sum_x: Vec<String>,
    pub(super) sum_y: String,
    pub(super) sum_xx: Vec<Vec<String>>,
    pub(super) sum_xy: Vec<String>,
    pub(super) sum_yy: String,
}

// Shape of src/domain/comparison_l2.rs::ComparisonNormalEquation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonNormalEquation {
    pub(super) matrix: Vec<Vec<String>>,
    pub(super) right_hand_side: Vec<String>,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_trigger.rs::ComparisonOutcomeEvent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonOutcomeEvent {
    pub(super) state: ComparisonOutcomeEventState,
    /// Does not depend on features or prediction. Stage/in_sample still govern OOS use.
    pub(super) evaluation_eligible: bool,
    pub(super) exclusions: Vec<ComparisonOutcomeEventExclusion>,
}

// Shape of src/domain/comparison_trigger.rs::ComparisonOutcomeEventExclusion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonOutcomeEventExclusion {
    EventNotDefined,
    UnknownLabel,
    OutsidePopulation,
    OutsidePartitions,
    OriginalIsolationExcluded,
}

// Shape of src/domain/comparison_trigger.rs::ComparisonOutcomeEventState.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonOutcomeEventState {
    Positive,
    Negative,
    Unknown,
    NotApplicable,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonPredictionBody.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonPredictionBody {
    pub(super) version: String,
    pub(super) job_id: Uuid,
    pub(super) header_hash: String,
    pub(super) model_set_hash: String,
    pub(super) unit: ComparisonWorkUnit,
    pub(super) input_page_hash: String,
    pub(super) original_page_hash: String,
    pub(super) first_sample: usize,
    pub(super) registered_samples: usize,
    pub(super) schema_hash: String,
    pub(super) policy: ComparisonTriggerPolicy,
    pub(super) model_publications: BTreeMap<ResearchBaseline, ComparisonPublicationResponse>,
    pub(super) samples: Vec<ComparisonBoundTriggerSample>,
    pub(super) source_content_hash: String,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonPredictionPayload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonPredictionPayload {
    pub(super) context: ComparisonReadContext,
    pub(super) index: ComparisonUnitIndex,
    pub(super) input_page: usize,
    pub(super) next_input_page: Option<usize>,
    pub(super) prediction: ComparisonPredictionBody,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonPublicationResponse.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonPublicationResponse {
    pub(super) publication_id: String,
    pub(super) job_id: Uuid,
    pub(super) ordinal: usize,
    pub(super) header_hash: String,
    pub(super) content_hash: String,
    pub(super) build_fingerprint: String,
    pub(super) committed_at: DateTime<Utc>,
    pub(super) receipt_committed_at: DateTime<Utc>,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonPublishedModelPayload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonPublishedModelPayload {
    pub(super) model: ComparisonModelPayloadBody,
    pub(super) publication: ComparisonPublicationResponse,
    pub(super) source_content_hash: String,
}

// Shape of src/domain/comparison_l2.rs::ComparisonResidual.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonResidual {
    pub(super) values: Vec<String>,
    pub(super) infinity_norm: String,
    pub(super) rhs_infinity_norm: String,
    pub(super) limit: String,
}

// Shape of src/domain/comparison_scaling.rs::ComparisonScaleBounds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonScaleBounds {
    pub(super) minimum: String,
    pub(super) maximum: String,
    pub(super) center: String,
    pub(super) range: String,
    pub(super) constant: bool,
}

// Shape of src/domain/comparison_scaling.rs::ComparisonScaleColumn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonScaleColumn {
    pub(super) key: String,
    pub(super) bounds: Option<ComparisonScaleBounds>,
}

// Shape of src/domain/comparison_scaling.rs::ComparisonScaleStatus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonScaleStatus {
    Ready,
    NoTrainingData,
    Unsupported,
}

// Shape of src/domain/comparison_scaling.rs::ComparisonScaledRow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonScaledRow {
    pub(super) sample_id: String,
    pub(super) scaler_hash: String,
    pub(super) feature_selection_hash: String,
    pub(super) scaler_status: ComparisonScaleStatus,
    pub(super) input_exclusions: Vec<ComparisonCohortExclusion>,
    pub(super) in_sample: bool,
    pub(super) label_use_eligible: bool,
    pub(super) values: Option<Vec<String>>,
    pub(super) out_of_range: Vec<String>,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_scaling.rs::ComparisonScaler.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonScaler {
    pub(super) version: String,
    pub(super) schema_hash: String,
    pub(super) training_contract_hash: String,
    pub(super) parameter_hash: String,
    pub(super) baseline: ResearchBaseline,
    pub(super) track: ResearchTrack,
    pub(super) training_samples: usize,
    pub(super) training_input_hash: String,
    pub(super) status: ComparisonScaleStatus,
    pub(super) columns: Vec<ComparisonScaleColumn>,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_delay.rs::ComparisonStageDelay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonStageDelay {
    pub(super) stage: Option<ResearchStage>,
    /// Same fixed eight identities as the summary; an absent model is never removed.
    pub(super) detectors: Vec<ComparisonDetectorDelay>,
}

// Shape of src/domain/comparison_statistics.rs::ComparisonStatistics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonStatistics {
    pub(super) context_hash: String,
    pub(super) registered_samples: usize,
    pub(super) batch_hashes: Vec<String>,
    pub(super) training: ComparisonMoments,
    pub(super) tuning: ComparisonMoments,
    pub(super) content_hash: String,
}

// Shape of src/application/comparison_statistics_preparation.rs::ComparisonStatisticsFailureStage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonStatisticsFailureStage {
    Scaling,
    Statistics,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonSummaryBody.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonSummaryBody {
    pub(super) version: String,
    pub(super) job_id: Uuid,
    pub(super) header_hash: String,
    pub(super) unit: ComparisonWorkUnit,
    pub(super) model_set_hash: String,
    pub(super) training_publication: ComparisonPublicationResponse,
    pub(super) model_publications: BTreeMap<ResearchBaseline, ComparisonPublicationResponse>,
    pub(super) original_counts: ResearchSampleCounts,
    pub(super) prediction_publications: Vec<ComparisonPublicationResponse>,
    pub(super) detection: ComparisonDetectionSummary,
    pub(super) delay: ComparisonDelaySummary,
    pub(super) source_content_hash: String,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonSummaryPayload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonSummaryPayload {
    pub(super) context: ComparisonReadContext,
    pub(super) index: ComparisonUnitIndex,
    pub(super) summary: ComparisonSummaryBody,
}

// Shape of src/application/comparison_training.rs::ComparisonTraining.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonTraining {
    pub(super) version: String,
    pub(super) job_id: Uuid,
    pub(super) header_hash: String,
    pub(super) schema_hash: String,
    pub(super) track: ResearchTrack,
    pub(super) registered_samples: usize,
    pub(super) input_page_hashes: Vec<String>,
    pub(super) scales: BTreeMap<ResearchBaseline, ComparisonTrainingScale>,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_linear.rs::ComparisonTrainingEligibility.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonTrainingEligibility {
    pub(super) eligible_samples: usize,
    pub(super) used_samples: usize,
    pub(super) combined_groups: usize,
    pub(super) positive_samples: Option<usize>,
    pub(super) exclusions: Vec<ComparisonTrainingExclusion>,
}

// Shape of src/domain/comparison_linear.rs::ComparisonTrainingExclusion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonTrainingExclusion {
    Unsupported,
    NoTrainingData,
    InsufficientSamples,
    InsufficientGroups,
    SingleClass,
}

// Shape of src/application/comparison_response_bodies.rs::ComparisonTrainingPayload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonTrainingPayload {
    pub(super) training: ComparisonTraining,
    pub(super) publication: ComparisonPublicationResponse,
}

// Shape of src/application/comparison_training.rs::ComparisonTrainingScale.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonTrainingScale {
    Calculated { scaler: ComparisonScaler },
    NumericalFailure { error: DomainError },
}

// Shape of src/domain/comparison_trigger.rs::ComparisonTriggerComponent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonTriggerComponent {
    pub(super) kind: ComparisonTriggerComponentKind,
    pub(super) score: Option<String>,
    pub(super) state: ComparisonTriggerState,
    pub(super) unknown_reason: Option<ComparisonTriggerUnknown>,
    pub(super) error: Option<DomainError>,
}

// Shape of src/domain/comparison_trigger.rs::ComparisonTriggerComponentKind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "control", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonTriggerComponentKind {
    SelectedLinear,
    B0(ComparisonB0ControlKind),
}

// Shape of src/domain/comparison_trigger.rs::ComparisonTriggerPolicy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonTriggerPolicy {
    pub(super) version: String,
    pub(super) rules_hash: String,
    pub(super) target: ResearchTarget,
    pub(super) score_threshold: ComparisonThreshold,
    pub(super) outcome_event: Option<ComparisonThreshold>,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_trigger.rs::ComparisonTriggerPrediction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonTriggerPrediction {
    PreparationFailure {
        model_hash: String,
        tuning_hash: String,
        failure: ComparisonCandidateFailure,
    },
    Linear {
        prediction: ComparisonLinearPrediction,
        tuning_hash: String,
        tuning_exclusions: Vec<ComparisonTuningExclusion>,
        selected_penalty: Option<String>,
    },
    B0 {
        prediction: ComparisonB0Prediction,
    },
}

// Shape of src/domain/comparison_trigger.rs::ComparisonTriggerRow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonTriggerRow {
    pub(super) version: String,
    pub(super) policy_hash: String,
    pub(super) context: ComparisonFeatureContext,
    pub(super) baseline: ResearchBaseline,
    pub(super) track: ResearchTrack,
    pub(super) original_isolation: ResearchIsolatedSample,
    pub(super) original_label: Option<ResearchLabel>,
    pub(super) cohort: ComparisonModelCohort,
    pub(super) prediction: ComparisonTriggerPrediction,
    pub(super) components: Vec<ComparisonTriggerComponent>,
    pub(super) outcome: ComparisonOutcomeEvent,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_trigger.rs::ComparisonTriggerState.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonTriggerState {
    Triggered,
    NotTriggered,
    Unknown,
}

// Shape of src/domain/comparison_trigger.rs::ComparisonTriggerUnknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonTriggerUnknown {
    ModelNotSelected,
    InputExcluded,
    NoTrainingData,
    TrainingUnavailable,
    FitNumericalFailure,
    PreparationNumericalFailure,
    NumericalFailure,
}

// Shape of src/domain/comparison_tuning.rs::ComparisonTuningExclusion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonTuningExclusion {
    NoFittedCandidate,
    NoTuningData,
    InsufficientSamples,
    InsufficientGroups,
    NoScoredCandidate,
}

// Shape of src/domain/comparison_tuning.rs::ComparisonTuningFailure.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonTuningFailure {
    pub(super) ordinal: usize,
    pub(super) sample_id: String,
    pub(super) error: DomainError,
}

// Shape of src/domain/comparison_tuning.rs::ComparisonTuningLoss.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonTuningLoss {
    pub(super) penalty: String,
    pub(super) status: ComparisonTuningLossStatus,
    pub(super) scored_samples: usize,
    pub(super) failed_samples: usize,
    pub(super) sum_squared_error: Option<String>,
    /// Q12 presentation only. Ranking compares exact totals at the same denominator.
    pub(super) mean_squared_error: Option<String>,
    pub(super) fit_error: Option<DomainError>,
    pub(super) first_failure: Option<ComparisonTuningFailure>,
    pub(super) summary_error: Option<DomainError>,
}

// Shape of src/domain/comparison_tuning.rs::ComparisonTuningLossStatus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonTuningLossStatus {
    Scored,
    NoTuningData,
    TrainingUnavailable,
    FitNumericalFailure,
    NumericalFailure,
}

// Shape of src/application/comparison_tuning_preparation.rs::ComparisonTuningResult.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonTuningResult {
    Calculated {
        selection: Box<ComparisonTuningSelection>,
    },
    /// The original candidate preparation failed before Tune, with no invented selection.
    CandidateNumericalFailure { failure: ComparisonCandidateFailure },
}

// Shape of src/domain/comparison_tuning.rs::ComparisonTuningSelection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonTuningSelection {
    pub(super) version: String,
    pub(super) model_hash: String,
    pub(super) statistics_hash: String,
    pub(super) registered_samples: usize,
    pub(super) eligible_samples: usize,
    pub(super) used_samples: usize,
    pub(super) combined_groups: usize,
    pub(super) losses: Vec<ComparisonTuningLoss>,
    pub(super) status: ComparisonTuningStatus,
    pub(super) exclusions: Vec<ComparisonTuningExclusion>,
    pub(super) selected_penalty: Option<String>,
    pub(super) decision_hash: String,
    pub(super) content_hash: String,
}

// Shape of src/domain/comparison_tuning.rs::ComparisonTuningStatus.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ComparisonTuningStatus {
    Selected,
    NotSelected,
}

// Shape of src/application/comparison_b0_preparation.rs::PreparedComparisonB0.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedComparisonB0 {
    pub(super) version: String,
    pub(super) job_id: Uuid,
    pub(super) header_hash: String,
    pub(super) unit: ComparisonWorkUnit,
    pub(super) input_page_hashes: Vec<String>,
    pub(super) model: ComparisonB0Model,
    pub(super) content_hash: String,
}

// Shape of src/application/comparison_tuning_preparation.rs::PreparedComparisonTuning.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedComparisonTuning {
    pub(super) version: String,
    pub(super) job_id: Uuid,
    pub(super) header_hash: String,
    pub(super) unit: ComparisonWorkUnit,
    pub(super) registered_samples: usize,
    pub(super) candidates_hash: String,
    pub(super) training_hash: String,
    pub(super) input_page_hashes: Vec<String>,
    pub(super) result: ComparisonTuningResult,
    pub(super) content_hash: String,
}
