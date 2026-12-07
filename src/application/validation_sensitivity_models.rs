//! Compact original model decisions. No fitting, candidate selection or row prediction.
use super::super::{
    comparison_linear_preparation::{
        ComparisonCandidateBatch, ComparisonCandidateBatchState, ComparisonCandidateResult,
    },
    comparison_model::ComparisonModelInput,
    comparison_tuning_preparation::ComparisonTuningResult,
    comparison_work_plan::ComparisonWorkKind,
};
use super::*;
use crate::domain::{
    comparison_b0::{ComparisonB0Control, ComparisonB0TrainingState},
    comparison_linear::{
        ComparisonCandidateFailure, ComparisonCandidateFitStatus, ComparisonTrainingEligibility,
    },
    error::DomainError,
    research_capabilities::ResearchBaselineCapability,
};
use chrono::{DateTime, Utc};
use serde::Serializer;
use std::fmt;

#[derive(Debug, Serialize)]
pub struct ValidationSensitivityBatch<'a> {
    pub ordinal: usize,
    pub samples: usize,
    pub content_hash: &'a str,
    pub committed_at: DateTime<Utc>,
    pub receipt_committed_at: DateTime<Utc>,
    pub state: &'a ComparisonCandidateBatchState,
}

/// Borrow every original batch; serialization and Debug expose business facts only.
pub struct ValidationSensitivityBatches<'a> {
    original: &'a [ComparisonCandidateBatch],
}
impl<'a> ValidationSensitivityBatches<'a> {
    pub fn iter(&self) -> impl ExactSizeIterator<Item = ValidationSensitivityBatch<'a>> + '_ {
        self.original
            .iter()
            .map(|batch| ValidationSensitivityBatch {
                ordinal: batch.publication.ordinal,
                samples: batch.samples,
                content_hash: &batch.publication.content_hash,
                committed_at: batch.publication.committed_at,
                receipt_committed_at: batch.publication.receipt_committed_at,
                state: &batch.model,
            })
    }
}
impl Serialize for ValidationSensitivityBatches<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}
impl fmt::Debug for ValidationSensitivityBatches<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

#[derive(Debug, Serialize)]
pub struct ValidationSensitivityCandidate<'a> {
    pub penalty: &'a str,
    pub status: ComparisonCandidateFitStatus,
    pub error: Option<&'a DomainError>,
}
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ValidationSensitivityTraining<'a> {
    Calculated {
        candidate_hash: &'a str,
        parameter_hash: &'a str,
        capability: &'a ResearchBaselineCapability,
        eligibility: &'a ComparisonTrainingEligibility,
        candidates: Vec<ValidationSensitivityCandidate<'a>>,
    },
    NumericalFailure {
        failure: &'a ComparisonCandidateFailure,
    },
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationSensitivityModel<'a> {
    B0 {
        model_hash: &'a str,
        parameter_hash: &'a str,
        capability: &'a ResearchBaselineCapability,
        training_samples: usize,
        training_state: ComparisonB0TrainingState,
        historical: &'a ComparisonB0Control,
        /// Random control values/statuses belong to the original per-row predictions.
        /// The training pool is not copied or re-sampled for this audit.
        random_seed: &'a str,
    },
    Linear {
        model_hash: &'a str,
        batches: ValidationSensitivityBatches<'a>,
        training: ValidationSensitivityTraining<'a>,
        tuning: &'a ComparisonTuningResult,
    },
}

pub(super) fn project<'a>(
    input: ValidationSensitivityInput<'a>,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<BTreeMap<ResearchBaseline, ValidationSensitivityModel<'a>>> {
    let mut result = BTreeMap::new();
    for baseline in ResearchBaseline::ALL {
        tick(visits, check)?;
        let original = input
            .models
            .models()
            .get(&baseline)
            .ok_or_else(|| conflict("validation_sensitivity_original_model"))?;
        let index = input.source.evidence().models.iter().find(|entry|
            matches!(entry.unit.work, ComparisonWorkKind::Model { baseline: b, .. } if b == baseline))
            .ok_or_else(|| conflict("validation_sensitivity_original_model_index"))?;
        if index.content_hash != original.content_hash() {
            return Err(conflict("validation_sensitivity_original_model_root").into());
        }
        let diagnostic = match original.model() {
            ComparisonModelInput::B0 { prepared } => {
                if baseline != ResearchBaseline::B0 {
                    return Err(conflict("validation_sensitivity_model_kind").into());
                }
                let model = prepared.model();
                ValidationSensitivityModel::B0 {
                    model_hash: original.content_hash(),
                    parameter_hash: model.parameter_hash(),
                    capability: model.original_capability(),
                    training_samples: model.training_samples(),
                    training_state: model.training_state(),
                    historical: model.historical(),
                    random_seed: model.random_seed(),
                }
            }
            ComparisonModelInput::Linear { candidates, tuning } => {
                if baseline == ResearchBaseline::B0 {
                    return Err(conflict("validation_sensitivity_model_kind").into());
                }
                for _ in candidates.batches() {
                    tick(visits, check)?;
                }
                let training = match candidates.result() {
                    ComparisonCandidateResult::Calculated { candidates, .. } => {
                        let mut fits = Vec::with_capacity(candidates.candidates().len());
                        for fit in candidates.candidates() {
                            tick(visits, check)?;
                            fits.push(ValidationSensitivityCandidate {
                                penalty: &fit.penalty,
                                status: fit.status,
                                error: fit.error.as_ref(),
                            });
                        }
                        ValidationSensitivityTraining::Calculated {
                            candidate_hash: candidates.content_hash(),
                            parameter_hash: candidates.parameter_hash(),
                            capability: candidates.original_capability(),
                            eligibility: candidates.training(),
                            candidates: fits,
                        }
                    }
                    ComparisonCandidateResult::NumericalFailure { failure } => {
                        ValidationSensitivityTraining::NumericalFailure { failure }
                    }
                };
                ValidationSensitivityModel::Linear {
                    model_hash: original.content_hash(),
                    batches: ValidationSensitivityBatches {
                        original: candidates.batches(),
                    },
                    training,
                    tuning: tuning.result(),
                }
            }
        };
        result.insert(baseline, diagnostic);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::{
        comparison_statistics_preparation::ComparisonStatisticsFailureStage,
        comparison_statistics_restoration::ComparisonPublication,
    };
    use crate::domain::comparison_scaling::ComparisonScaleStatus;
    use uuid::Uuid;

    #[test]
    fn all_original_batch_failures_and_publication_clocks_survive_without_owner_credentials() {
        let at: DateTime<Utc> = "2026-12-03T07:00:00.000001Z".parse().unwrap();
        let token = Uuid::from_u128(99);
        let batches: Vec<_> = (0..3)
            .map(|i| ComparisonCandidateBatch {
                samples: 17 + i,
                publication: ComparisonPublication {
                    job_id: Uuid::from_u128(1),
                    ordinal: 3 + i,
                    header_hash: "a".repeat(64),
                    content_hash: format!("{i:064}"),
                    build_fingerprint: "b".repeat(64),
                    generation: 1,
                    owner_token: token,
                    committed_at: at,
                    receipt_committed_at: at + chrono::Duration::microseconds(1),
                },
                model: if i == 1 {
                    ComparisonCandidateBatchState::Calculated {
                        scale_status: ComparisonScaleStatus::NoTrainingData,
                        statistics_hash: "c".repeat(64),
                    }
                } else {
                    ComparisonCandidateBatchState::NumericalFailure {
                        stage: ComparisonStatisticsFailureStage::Statistics,
                        error: DomainError::new(
                            "numeric_failure",
                            &format!("batch-{i}"),
                            &format!("original-failure-{i}"),
                        ),
                    }
                },
            })
            .collect();
        let before = content_hash(&batches).unwrap();
        let projection = ValidationSensitivityBatches { original: &batches };
        let values = serde_json::to_value(&projection).unwrap();
        assert_eq!(values.as_array().unwrap().len(), 3);
        for (i, original) in batches.iter().enumerate() {
            assert_eq!(values[i]["samples"], 17 + i);
            assert_eq!(values[i]["ordinal"], 3 + i);
            assert_eq!(
                values[i]["state"],
                serde_json::to_value(&original.model).unwrap()
            );
            assert_eq!(values[i]["committed_at"], "2026-12-03T07:00:00.000001Z");
            assert_eq!(
                values[i]["receipt_committed_at"],
                "2026-12-03T07:00:00.000002Z"
            );
        }
        for text in [
            serde_json::to_string(&projection).unwrap(),
            format!("{projection:?}"),
        ] {
            assert!(!text.contains("owner_token"));
            assert!(!text.contains(&token.to_string()));
        }
        assert_eq!(before, content_hash(&batches).unwrap());
    }
}
