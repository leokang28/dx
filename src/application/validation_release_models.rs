//! Model readiness preserves original fitting and Tune decisions; it is not release qualification.
use super::*;
use crate::{
    application::{
        comparison_linear_preparation::ComparisonCandidateBatchState,
        comparison_tuning_preparation::ComparisonTuningResult,
        validation_sensitivity::ValidationSensitivityTraining,
    },
    domain::{
        comparison_b0::{
            ComparisonB0Control, ComparisonB0ControlStatus, ComparisonB0TrainingState,
        },
        comparison_linear::ComparisonCandidateFitStatus,
        comparison_tuning::{ComparisonTuningLossStatus, ComparisonTuningStatus},
        validation_scope::ValidationComponent,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationModelGap {
    NoTrainingSamples,
    HistoricalControlUnavailable,
    HistoricalNumericalFailure,
    TrainingExcluded,
    TrainingNumericalFailure,
    NoFittedCandidate,
    NoSelectedCandidate,
    TuningNumericalFailure,
    OriginalBatchNumericalFailure,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationComponentReadiness {
    pub component: ValidationComponent,
    /// Frozen control/model ready, independent of source capability and per-row prediction support.
    pub model_ready: bool,
    pub selected_penalty: Option<String>,
    pub gaps: Vec<ValidationModelGap>,
}

fn assessed(
    component: ValidationComponent,
    selected: Option<&str>,
    gaps: Vec<ValidationModelGap>,
) -> ValidationComponentReadiness {
    ValidationComponentReadiness {
        component,
        model_ready: gaps.is_empty(),
        selected_penalty: selected.map(str::to_owned),
        gaps,
    }
}

pub(super) fn b0(
    training_samples: usize,
    state: ComparisonB0TrainingState,
    historical: &ComparisonB0Control,
) -> Result<Vec<ValidationComponentReadiness>> {
    use ValidationComponent::*;
    use ValidationModelGap::*;
    if (training_samples == 0) != (state == ComparisonB0TrainingState::NoTrainingData) {
        return Err(conflict("validation_release_b0_training_state").into());
    }
    let mut history = Vec::new();
    let mut random = Vec::new();
    if training_samples == 0 {
        history.push(NoTrainingSamples);
        random.push(NoTrainingSamples);
    }
    match historical.status {
        ComparisonB0ControlStatus::Available => {
            if historical.value.is_none() || historical.error.is_some() || training_samples == 0 {
                return Err(conflict("validation_release_b0_control").into());
            }
        }
        ComparisonB0ControlStatus::NumericalFailure => history.push(HistoricalNumericalFailure),
        ComparisonB0ControlStatus::NoTrainingData => history.push(HistoricalControlUnavailable),
        // InputExcluded belongs to a per-row prediction, never the frozen model control.
        ComparisonB0ControlStatus::InputExcluded => {
            return Err(conflict("validation_release_b0_original_control").into());
        }
    }
    // SingleClass and a failed historical mean do not erase the independent random control.
    Ok(vec![
        assessed(B0Historical, None, history),
        assessed(B0Random, None, random),
    ])
}

pub(super) fn linear(
    component: ValidationComponent,
    training: &ValidationSensitivityTraining<'_>,
    tuning: &ComparisonTuningResult,
    batches: impl IntoIterator<Item = bool>,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<ValidationComponentReadiness> {
    use ValidationModelGap::*;
    let mut gaps = Vec::new();
    let mut batch_failed = false;
    for failed in batches {
        tick(visits, check)?;
        batch_failed |= failed;
    }
    if batch_failed {
        gaps.push(OriginalBatchNumericalFailure);
    }
    let candidates = match training {
        ValidationSensitivityTraining::NumericalFailure { .. } => {
            gaps.push(TrainingNumericalFailure);
            None
        }
        ValidationSensitivityTraining::Calculated {
            eligibility,
            candidates,
            ..
        } => {
            if !eligibility.exclusions.is_empty() {
                gaps.push(TrainingExcluded);
            }
            let mut fitted = false;
            for candidate in candidates {
                tick(visits, check)?;
                fitted |= candidate.status == ComparisonCandidateFitStatus::Fitted;
            }
            if !fitted {
                gaps.push(NoFittedCandidate);
            }
            Some(candidates)
        }
    };
    let selected = match tuning {
        ComparisonTuningResult::CandidateNumericalFailure { .. } => {
            gaps.push(TuningNumericalFailure);
            None
        }
        ComparisonTuningResult::Calculated { selection } => {
            for _ in selection.losses() {
                tick(visits, check)?;
            }
            if selection.status() == ComparisonTuningStatus::Selected {
                let penalty = selection
                    .selected_penalty()
                    .ok_or_else(|| conflict("validation_release_selected_penalty"))?;
                let candidate = candidates
                    .and_then(|c| c.iter().find(|c| c.penalty == penalty))
                    .ok_or_else(|| conflict("validation_release_selected_candidate"))?;
                let loss = selection
                    .losses()
                    .iter()
                    .find(|l| l.penalty == penalty)
                    .ok_or_else(|| conflict("validation_release_selected_loss"))?;
                if !gaps.is_empty()
                    || candidate.status != ComparisonCandidateFitStatus::Fitted
                    || candidate.error.is_some()
                    || !selection.exclusions().is_empty()
                    || loss.status != ComparisonTuningLossStatus::Scored
                    || loss.failed_samples != 0
                    || loss.fit_error.is_some()
                    || loss.first_failure.is_some()
                    || loss.summary_error.is_some()
                {
                    return Err(conflict("validation_release_selected_model").into());
                }
                Some(penalty)
            } else {
                if selection.selected_penalty().is_some() {
                    return Err(conflict("validation_release_unselected_model").into());
                }
                None
            }
        }
    };
    if selected.is_none() {
        gaps.push(NoSelectedCandidate);
    }
    tick(visits, check)?;
    Ok(assessed(component, selected, gaps))
}

pub(super) fn assess(
    baseline: ResearchBaseline,
    original: &ValidationSensitivityModel<'_>,
    capability: &ResearchBaselineCapability,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<Vec<ValidationComponentReadiness>> {
    tick(visits, check)?;
    match original {
        ValidationSensitivityModel::B0 {
            capability: actual,
            training_samples,
            training_state,
            historical,
            ..
        } => {
            if baseline != ResearchBaseline::B0 || *actual != capability {
                return Err(conflict("validation_release_model_capability").into());
            }
            b0(*training_samples, *training_state, historical)
        }
        ValidationSensitivityModel::Linear {
            training,
            tuning,
            batches,
            ..
        } => {
            if baseline == ResearchBaseline::B0 {
                return Err(conflict("validation_release_model_kind").into());
            }
            if let ValidationSensitivityTraining::Calculated {
                capability: actual, ..
            } = training
                && *actual != capability
            {
                return Err(conflict("validation_release_model_capability").into());
            }
            let component = ValidationComponent::ALL
                .into_iter()
                .find(|c| c.baseline() == baseline)
                .ok_or_else(|| conflict("validation_release_model_component"))?;
            let result = linear(
                component,
                training,
                tuning,
                batches.iter().map(|b| {
                    matches!(
                        b.state,
                        ComparisonCandidateBatchState::NumericalFailure { .. }
                    )
                }),
                visits,
                check,
            )?;
            Ok(vec![result])
        }
    }
}
