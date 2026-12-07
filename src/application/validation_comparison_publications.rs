//! Verified publication scope for history auditing, not a replacement numerical report.
use super::{
    comparison_body_queries::{ComparisonSummaryView, check_publication},
    comparison_prediction_preparation::PreparedComparisonPrediction,
    comparison_queries::{ComparisonReadOrigin, ComparisonUnitIndex},
    comparison_statistics_preparation::{
        ComparisonStatisticsFailureStage, PreparedComparisonModelStatistics,
    },
    comparison_statistics_restoration::{
        ComparisonPublication, RestoredComparisonStatistics, RestoredComparisonTraining,
    },
    comparison_work_plan::ComparisonWorkUnit,
    error::Result,
    research_samples::ResearchSampleCounts,
};
use crate::domain::{
    comparison_delay::ComparisonDelaySummary, comparison_detection::ComparisonDetectionSummary,
    comparison_scaling::ComparisonScaleStatus, comparison_statistics::ComparisonMoments,
    comparison_trigger::ComparisonTriggerPolicy, error::DomainError,
    research_capabilities::ResearchBaseline, state_inputs::conflict,
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ValidationMomentSupport {
    eligible_samples: usize,
    sample_count: usize,
    positive_samples: Option<usize>,
    groups: usize,
}
impl ValidationMomentSupport {
    pub(crate) fn eligible_samples(&self) -> usize {
        self.eligible_samples
    }
    pub(crate) fn sample_count(&self) -> usize {
        self.sample_count
    }
}
fn support(value: &ComparisonMoments) -> ValidationMomentSupport {
    ValidationMomentSupport {
        eligible_samples: value.eligible_samples,
        sample_count: value.sample_count,
        positive_samples: value.positive_samples,
        groups: value.combined_groups.len(),
    }
}
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ValidationStatisticsEvidence {
    Calculated {
        scale_status: ComparisonScaleStatus,
        content_hash: String,
        training: ValidationMomentSupport,
        tuning: ValidationMomentSupport,
    },
    NumericalFailure {
        stage: ComparisonStatisticsFailureStage,
        error: DomainError,
    },
}
fn model_evidence(value: &PreparedComparisonModelStatistics) -> ValidationStatisticsEvidence {
    match value {
        PreparedComparisonModelStatistics::Calculated {
            scale_status,
            statistics,
        } => ValidationStatisticsEvidence::Calculated {
            scale_status: *scale_status,
            content_hash: statistics.content_hash().into(),
            training: support(statistics.training()),
            tuning: support(statistics.tuning()),
        },
        PreparedComparisonModelStatistics::NumericalFailure { stage, error } => {
            ValidationStatisticsEvidence::NumericalFailure {
                stage: *stage,
                error: error.clone(),
            }
        }
    }
}
#[derive(Debug, Serialize)]
pub struct ValidationStatisticsPublication {
    receipt: ComparisonPublication,
    unit: ComparisonWorkUnit,
    first_sample: usize,
    samples: usize,
    input_page_hashes: Vec<String>,
    models: BTreeMap<ResearchBaseline, ValidationStatisticsEvidence>,
}
impl ValidationStatisticsPublication {
    pub(crate) fn receipt(&self) -> &ComparisonPublication {
        &self.receipt
    }
    pub(crate) fn first_sample(&self) -> usize {
        self.first_sample
    }
    pub(crate) fn samples(&self) -> usize {
        self.samples
    }
    pub(crate) fn models(&self) -> &BTreeMap<ResearchBaseline, ValidationStatisticsEvidence> {
        &self.models
    }
}
#[derive(Debug, Serialize)]
pub struct ValidationPredictionPublication {
    receipt: ComparisonPublication,
    unit: ComparisonWorkUnit,
    first_sample: usize,
    samples: usize,
    registered_samples: usize,
    input_page_hash: String,
    original_page_hash: String,
    model_set_hash: String,
    policy: ComparisonTriggerPolicy,
    model_publications: BTreeMap<ResearchBaseline, ComparisonPublication>,
}
impl ValidationPredictionPublication {
    pub(crate) fn receipt(&self) -> &ComparisonPublication {
        &self.receipt
    }
    pub(crate) fn first_sample(&self) -> usize {
        self.first_sample
    }
    pub(crate) fn samples(&self) -> usize {
        self.samples
    }
}
#[derive(Debug, Serialize)]
pub struct ValidationSummaryPublication {
    receipt: ComparisonPublication,
    unit: ComparisonWorkUnit,
    original_counts: ResearchSampleCounts,
    training_publication: ComparisonPublication,
    model_publications: BTreeMap<ResearchBaseline, ComparisonPublication>,
    prediction_publications: Vec<ComparisonPublication>,
    detection: ComparisonDetectionSummary,
    delay: ComparisonDelaySummary,
}
impl ValidationSummaryPublication {
    pub(crate) fn receipt(&self) -> &ComparisonPublication {
        &self.receipt
    }
}

/// Only physically restored complete bodies can create this section. Missing publications
/// remain absent; a verified prediction span includes every row, also unknown/failed outputs.
/// ```compile_fail
/// let _: dx::application::validation_comparison_publications::ValidationComparisonPublications = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationComparisonPublications {
    pub(crate) training: Option<Box<RestoredComparisonTraining>>,
    pub(crate) statistics: Vec<ValidationStatisticsPublication>,
    pub(crate) predictions: Vec<ValidationPredictionPublication>,
    pub(crate) summary: Option<Box<ValidationSummaryPublication>>,
}
impl ValidationComparisonPublications {
    pub(crate) fn empty() -> Self {
        Self {
            training: None,
            statistics: vec![],
            predictions: vec![],
            summary: None,
        }
    }
    pub fn training(&self) -> Option<&RestoredComparisonTraining> {
        self.training.as_deref()
    }
    pub fn statistics(&self) -> &[ValidationStatisticsPublication] {
        &self.statistics
    }
    pub fn predictions(&self) -> &[ValidationPredictionPublication] {
        &self.predictions
    }
    pub fn summary(&self) -> Option<&ValidationSummaryPublication> {
        self.summary.as_deref()
    }
}

pub(crate) fn statistics(
    origin: &ComparisonReadOrigin,
    index: &ComparisonUnitIndex,
    value: &RestoredComparisonStatistics,
) -> Result<ValidationStatisticsPublication> {
    let body = value.statistics();
    check_publication(
        origin.registration(),
        &origin.view().context,
        index,
        value.publication(),
        body.content_hash(),
    )?;
    if body.unit() != &index.unit {
        return Err(conflict("validation_statistics_history_unit").into());
    }
    Ok(ValidationStatisticsPublication {
        receipt: value.publication().clone(),
        unit: body.unit().clone(),
        first_sample: body.first_sample(),
        samples: body.samples(),
        input_page_hashes: body.input_page_hashes().to_vec(),
        models: body
            .models()
            .iter()
            .map(|(&b, m)| (b, model_evidence(m)))
            .collect(),
    })
}
pub(crate) fn prediction(
    origin: &ComparisonReadOrigin,
    index: &ComparisonUnitIndex,
    body: &PreparedComparisonPrediction,
    receipt: ComparisonPublication,
) -> Result<ValidationPredictionPublication> {
    check_publication(
        origin.registration(),
        &origin.view().context,
        index,
        &receipt,
        body.content_hash(),
    )?;
    if body.unit() != &index.unit {
        return Err(conflict("validation_prediction_history_unit").into());
    }
    Ok(ValidationPredictionPublication {
        receipt,
        unit: body.unit().clone(),
        first_sample: body.first_sample(),
        samples: body.samples().len(),
        registered_samples: body.registered_samples(),
        input_page_hash: body.input_page_hash().into(),
        original_page_hash: body.original_page_hash().into(),
        model_set_hash: body.model_set_hash().into(),
        policy: body.policy().clone(),
        model_publications: body.model_publications().clone(),
    })
}
pub(crate) fn summary(
    origin: &ComparisonReadOrigin,
    value: &ComparisonSummaryView,
) -> Result<ValidationSummaryPublication> {
    let body = &value.summary;
    if value.context != origin.view().context {
        return Err(conflict("validation_summary_history_context").into());
    }
    check_publication(
        origin.registration(),
        &value.context,
        &value.index,
        value.publication(),
        body.content_hash(),
    )?;
    Ok(ValidationSummaryPublication {
        receipt: value.publication().clone(),
        unit: body.unit().clone(),
        original_counts: body.original_counts().clone(),
        training_publication: body.training_publication().clone(),
        model_publications: body.model_publications().clone(),
        prediction_publications: body.prediction_publications().to_vec(),
        detection: body.detection().clone(),
        delay: body.delay().clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn use_scope_requires_complete_ready_counts_and_preserves_nonready_eligibility() {
        use crate::application::validation_comparison_use_rules::{Selection, statistics};
        use crate::domain::research_partitions::ResearchStage;
        for status in [
            ComparisonScaleStatus::Ready,
            ComparisonScaleStatus::NoTrainingData,
            ComparisonScaleStatus::Unsupported,
        ] {
            let support = |n| ValidationMomentSupport {
                eligible_samples: n,
                sample_count: if status == ComparisonScaleStatus::Ready {
                    n
                } else {
                    0
                },
                positive_samples: None,
                groups: 1,
            };
            let value = ValidationStatisticsEvidence::Calculated {
                scale_status: status,
                content_hash: "a".repeat(64),
                training: support(3),
                tuning: support(2),
            };
            for (stage, count) in [(ResearchStage::Train, 3), (ResearchStage::Tune, 2)] {
                let plan = statistics(&value, stage).unwrap();
                assert_eq!(plan.expected_eligible, Some(count));
                assert_eq!(
                    plan.expected_used,
                    Some(if status == ComparisonScaleStatus::Ready {
                        count
                    } else {
                        0
                    })
                );
                assert_eq!(
                    plan.selection,
                    if status == ComparisonScaleStatus::Ready {
                        Selection::Eligible
                    } else {
                        Selection::None
                    }
                );
            }
            assert!(statistics(&value, ResearchStage::Test).is_err());
            let mut bad = value;
            if let ValidationStatisticsEvidence::Calculated { training, .. } = &mut bad {
                training.sample_count = 1;
            }
            assert!(statistics(&bad, ResearchStage::Train).is_err());
        }
    }
    #[test]
    fn failed_statistics_keep_original_stage_and_full_error_instead_of_zero_support() {
        for stage in [
            ComparisonStatisticsFailureStage::Scaling,
            ComparisonStatisticsFailureStage::Statistics,
        ] {
            let error = DomainError::new(
                "numerical_failure",
                "original_cell",
                "original exact arithmetic failed",
            );
            let original = PreparedComparisonModelStatistics::NumericalFailure {
                stage,
                error: error.clone(),
            };
            let output = serde_json::to_value(model_evidence(&original)).unwrap();
            assert_eq!(output["status"], "numerical_failure");
            assert_eq!(output["stage"], serde_json::to_value(stage).unwrap());
            assert_eq!(output["error"], serde_json::to_value(error).unwrap());
            assert!(output.get("training").is_none() && output.get("tuning").is_none());
        }
    }
    #[test]
    fn support_preserves_eligible_vs_numeric_denominators_and_unknown_vs_zero_class_count() {
        let mut moments = ComparisonMoments {
            eligible_samples: 7,
            sample_count: 5,
            positive_samples: None,
            combined_groups: ["original-group-a".into(), "original-group-b".into()].into(),
            sum_x: vec![],
            sum_y: "0".into(),
            sum_xx: vec![],
            sum_xy: vec![],
            sum_yy: "0".into(),
        };
        let continuous = support(&moments);
        assert_eq!(
            continuous,
            ValidationMomentSupport {
                eligible_samples: 7,
                sample_count: 5,
                positive_samples: None,
                groups: 2
            }
        );
        moments.positive_samples = Some(0);
        let binary = support(&moments);
        assert_eq!(binary.positive_samples, Some(0));
        assert_ne!(binary, continuous);
        assert_eq!(binary.eligible_samples, 7);
        assert_eq!(binary.sample_count, 5);
    }
}
