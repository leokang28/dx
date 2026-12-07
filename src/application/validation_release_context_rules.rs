//! Coarse rule states preserve every original typed gap in the complete borrowed context.
use super::*;
use crate::application::{
    validation_release_matrix::{ValidationReleaseRollingGap, ValidationReleaseStratumGap},
    validation_release_sources::{ValidationModelGap, ValidationSourceGap},
    validation_sensitivity::ValidationSensitivityAssessment as Assessment,
};

pub(super) fn facts<T: Serialize>(
    state: State,
    field: &str,
    gaps: &[T],
) -> Result<(State, Vec<DomainError>)> {
    let reasons = gaps
        .iter()
        .map(|gap| {
            let encoded = serde_json::to_string(gap)
                .map_err(|_| conflict("validation_release_context_gap"))?;
            Ok(DomainError::new("validation_context_gap", field, &encoded))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((state, reasons))
}
pub(super) fn missing(state: State, field: &str, reason: &str) -> (State, Vec<DomainError>) {
    (
        state,
        vec![DomainError::new(
            "validation_context_unavailable",
            field,
            reason,
        )],
    )
}
pub(super) fn terminal(value: &str) -> Result<State> {
    match value {
        "failed" => Ok(State::Failed),
        "cancelled" => Ok(State::Cancelled),
        _ => Err(conflict("validation_release_context_terminal").into()),
    }
}
pub(super) fn source(gaps: &[ValidationSourceGap]) -> State {
    use ValidationSourceGap::*;
    if gaps.contains(&OriginalSourceFailed) {
        State::Failed
    } else if gaps.contains(&ExploratorySource) {
        State::Exploratory
    } else if gaps.contains(&SyntheticEvidence) || gaps.contains(&LimitedFeatureScope) {
        State::Unsupported
    } else if !gaps.is_empty() {
        State::NotMet
    } else {
        State::Met
    }
}
pub(super) fn model(gaps: &[ValidationModelGap]) -> State {
    use ValidationModelGap::*;
    if gaps.iter().any(|g| {
        matches!(
            g,
            HistoricalNumericalFailure
                | TrainingNumericalFailure
                | TuningNumericalFailure
                | OriginalBatchNumericalFailure
        )
    }) {
        State::Failed
    } else if gaps.iter().any(|g| {
        matches!(
            g,
            NoTrainingSamples | HistoricalControlUnavailable | NoFittedCandidate
        )
    }) {
        State::Insufficient
    } else if gaps.contains(&NoSelectedCandidate) {
        State::Unselected
    } else if !gaps.is_empty() {
        State::NotMet
    } else {
        State::Met
    }
}
pub(super) fn scenario(value: Assessment) -> State {
    match value {
        Assessment::OriginalSource
        | Assessment::ThresholdReusesOriginal
        | Assessment::TrainingWindowChanged
        | Assessment::RegisteredModelRulesChanged => State::Met,
        Assessment::FailedOriginalSources => State::Failed,
        Assessment::NoAlternativeSelected => State::Unselected,
        Assessment::ModelVersionSensitivityUnavailable => State::Unsupported,
    }
}
pub(super) fn stratum(gaps: &[ValidationReleaseStratumGap]) -> State {
    use ValidationReleaseStratumGap::*;
    if gaps.contains(&UnsupportedOriginalHistory) {
        State::Unsupported
    } else if gaps.contains(&IncompleteOriginalSources)
        || gaps.contains(&CompleteDependencyCountsUnavailable)
    {
        State::Unknown
    } else if gaps.contains(&NoRepresentedRows) {
        State::Insufficient
    } else {
        State::Met
    }
}
pub(super) fn rolling(gaps: &[ValidationReleaseRollingGap]) -> State {
    use ValidationReleaseRollingGap::*;
    if gaps.contains(&CompleteAuditUnavailable) {
        State::Unknown
    } else if !gaps.is_empty() {
        State::NotMet
    } else {
        State::Met
    }
}
