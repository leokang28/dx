//! Interpret physically restored comparison outcomes without treating eligibility as execution.
use super::{
    comparison_statistics_preparation::ComparisonStatisticsFailureStage,
    comparison_training::ComparisonTrainingScale, error::Result,
    validation_comparison_model_history::ValidationCandidateFitEvidence,
    validation_comparison_publications::ValidationStatisticsEvidence,
};
use crate::domain::{
    comparison_b0::{ComparisonB0Control, ComparisonB0TrainingState},
    comparison_linear::{
        ComparisonCandidateFailure, ComparisonCandidateFitStatus, ComparisonTrainingEligibility,
    },
    comparison_scaling::ComparisonScaleStatus,
    comparison_tuning::{
        ComparisonTuningExclusion, ComparisonTuningLoss, ComparisonTuningLossStatus,
        ComparisonTuningSelection, ComparisonTuningStatus,
    },
    error::DomainError,
    research_partitions::ResearchStage,
    state_inputs::conflict,
};
use serde::Serialize;

/// The original diagnostics remain borrowed from the physically checked history.
#[derive(Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ValidationComparisonUseOutcome<'a> {
    Observed,
    Scaled {
        status: ComparisonScaleStatus,
    },
    ScalingArithmeticFailure {
        error: &'a DomainError,
    },
    Statistics {
        status: ComparisonScaleStatus,
    },
    StatisticsPredecessorFailure {
        error: &'a DomainError,
    },
    StatisticsPartialFailure {
        error: &'a DomainError,
    },
    HistoricalControl {
        training_state: ComparisonB0TrainingState,
        historical: &'a ComparisonB0Control,
    },
    Candidate {
        fit: &'a ValidationCandidateFitEvidence,
    },
    CandidatePredecessorFailure {
        failure: &'a ComparisonCandidateFailure,
    },
    TuningInputs {
        status: ComparisonTuningStatus,
        exclusions: &'a [ComparisonTuningExclusion],
    },
    CandidateScore {
        loss: &'a ComparisonTuningLoss,
        selected: bool,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Selection {
    All,
    KnownLabels,
    Eligible,
    None,
    PossibleEligible,
}
pub(super) struct Plan<'a> {
    pub selection: Selection,
    pub outcome: ValidationComparisonUseOutcome<'a>,
    pub expected_eligible: Option<usize>,
    pub expected_used: Option<usize>,
}
impl<'a> Plan<'a> {
    pub fn new(selection: Selection, outcome: ValidationComparisonUseOutcome<'a>) -> Self {
        Self {
            selection,
            outcome,
            expected_eligible: None,
            expected_used: None,
        }
    }
    pub fn counts(mut self, eligible: usize, used: usize) -> Self {
        self.expected_eligible = Some(eligible);
        self.expected_used = Some(used);
        self
    }
}
pub(super) fn scaler(value: &ComparisonTrainingScale) -> Plan<'_> {
    match value {
        ComparisonTrainingScale::Calculated { scaler } => Plan::new(
            Selection::Eligible,
            ValidationComparisonUseOutcome::Scaled {
                status: scaler.status(),
            },
        )
        .counts(scaler.training_samples(), scaler.training_samples()),
        // Numerical failure is caught only by finish(), after every original row was accepted.
        ComparisonTrainingScale::NumericalFailure { error } => Plan::new(
            Selection::Eligible,
            ValidationComparisonUseOutcome::ScalingArithmeticFailure { error },
        ),
    }
}
pub(super) fn statistics(
    value: &ValidationStatisticsEvidence,
    stage: ResearchStage,
) -> Result<Plan<'_>> {
    match value {
        ValidationStatisticsEvidence::Calculated {
            scale_status,
            training,
            tuning,
            ..
        } => {
            let support = match stage {
                ResearchStage::Train => training,
                ResearchStage::Tune => tuning,
                _ => return Err(conflict("validation_comparison_use_statistics_stage").into()),
            };
            let expected = if *scale_status == ComparisonScaleStatus::Ready {
                support.eligible_samples()
            } else {
                0
            };
            if support.sample_count() != expected {
                return Err(conflict("validation_comparison_use_statistics_count").into());
            }
            Ok(Plan::new(
                if *scale_status == ComparisonScaleStatus::Ready {
                    Selection::Eligible
                } else {
                    Selection::None
                },
                ValidationComparisonUseOutcome::Statistics {
                    status: *scale_status,
                },
            )
            .counts(support.eligible_samples(), expected))
        }
        ValidationStatisticsEvidence::NumericalFailure {
            stage: ComparisonStatisticsFailureStage::Scaling,
            error,
        } => Ok(Plan::new(
            Selection::None,
            ValidationComparisonUseOutcome::StatisticsPredecessorFailure { error },
        )),
        ValidationStatisticsEvidence::NumericalFailure {
            stage: ComparisonStatisticsFailureStage::Statistics,
            error,
        } => Ok(Plan::new(
            Selection::PossibleEligible,
            ValidationComparisonUseOutcome::StatisticsPartialFailure { error },
        )),
    }
}
pub(super) fn candidate<'a>(
    training: &ComparisonTrainingEligibility,
    fit: &'a ValidationCandidateFitEvidence,
) -> Result<Plan<'a>> {
    let executed = fit.status != ComparisonCandidateFitStatus::TrainingUnavailable;
    if executed != training.exclusions.is_empty()
        || executed && training.used_samples != training.eligible_samples
    {
        return Err(conflict("validation_comparison_use_fit_count").into());
    }
    Ok(Plan::new(
        if executed {
            Selection::Eligible
        } else {
            Selection::None
        },
        ValidationComparisonUseOutcome::Candidate { fit },
    )
    .counts(
        training.eligible_samples,
        if executed { training.used_samples } else { 0 },
    ))
}
pub(super) fn tuning_inputs(value: &ComparisonTuningSelection) -> Result<Plan<'_>> {
    if value.used_samples() != 0 && value.used_samples() != value.eligible_samples() {
        return Err(conflict("validation_comparison_use_tuning_count").into());
    }
    Ok(Plan::new(
        if value.used_samples() > 0 {
            Selection::Eligible
        } else {
            Selection::None
        },
        ValidationComparisonUseOutcome::TuningInputs {
            status: value.status(),
            exclusions: value.exclusions(),
        },
    )
    .counts(value.eligible_samples(), value.used_samples()))
}
pub(super) fn score<'a>(
    value: &ComparisonTuningSelection,
    fit: &ValidationCandidateFitEvidence,
    loss: &'a ComparisonTuningLoss,
) -> Result<Plan<'a>> {
    let status = match fit.status {
        ComparisonCandidateFitStatus::Fitted => matches!(
            loss.status,
            ComparisonTuningLossStatus::Scored
                | ComparisonTuningLossStatus::NumericalFailure
                | ComparisonTuningLossStatus::NoTuningData
        ),
        ComparisonCandidateFitStatus::TrainingUnavailable => {
            loss.status == ComparisonTuningLossStatus::TrainingUnavailable
        }
        ComparisonCandidateFitStatus::NumericalFailure => {
            loss.status == ComparisonTuningLossStatus::FitNumericalFailure
        }
    };
    let attempts = loss
        .scored_samples
        .checked_add(loss.failed_samples)
        .ok_or_else(|| conflict("validation_comparison_use_score_count"))?;
    let used = if fit.status == ComparisonCandidateFitStatus::Fitted {
        value.used_samples()
    } else {
        0
    };
    if !status || fit.penalty != loss.penalty || attempts != used {
        return Err(conflict("validation_comparison_use_score_count").into());
    }
    Ok(Plan::new(
        if used > 0 {
            Selection::Eligible
        } else {
            Selection::None
        },
        ValidationComparisonUseOutcome::CandidateScore {
            loss,
            selected: value.selected_penalty() == Some(loss.penalty.as_str()),
        },
    )
    .counts(value.eligible_samples(), used))
}
