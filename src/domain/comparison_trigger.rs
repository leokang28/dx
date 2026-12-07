//! Exact registered score decisions, separate from original outcome-event eligibility.
use super::{
    comparison_b0::{
        ComparisonB0ControlKind, ComparisonB0ControlStatus, ComparisonB0Model,
        ComparisonB0Prediction,
    },
    comparison_cohorts::{ComparisonCohortInput, ComparisonModelCohort, select_comparison_sample},
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference, feature_conflict},
    comparison_linear::{
        ComparisonCandidateFailure, ComparisonCandidateFailureStage,
        ComparisonCandidateScoreStatus, ComparisonLinearCandidates, ComparisonLinearPrediction,
    },
    comparison_models::ComparisonModelSchema,
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_statistics::response,
    comparison_tuning::{ComparisonTuningExclusion, ComparisonTuningSelection},
    episode_contract::digest,
    error::{DomainError, Result},
    policy::content_hash,
    research_capabilities::ResearchBaseline,
    research_isolation::ResearchIsolatedSample,
    research_labels::ResearchLabel,
    research_request::{ResearchResponse, ResearchTarget, ResearchTrack},
    state_inputs::bounded_encoding,
};
use serde::Serialize;
use std::collections::BTreeMap;

pub const COMPARISON_TRIGGER_VERSION: &str = "m4-baseline-trigger-v1";

/// The application binds this to the immutable comparison request, not a tuned threshold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonTriggerPolicy {
    version: String,
    rules_hash: String,
    target: ResearchTarget,
    score_threshold: ComparisonThreshold,
    outcome_event: Option<ComparisonThreshold>,
    content_hash: String,
}
impl ComparisonTriggerPolicy {
    pub fn new(
        target: &ResearchTarget,
        score_threshold: &ComparisonThreshold,
        outcome_event: Option<&ComparisonThreshold>,
        rules: &ComparisonRules,
    ) -> Result<Self> {
        rules.validate()?;
        target.validate()?;
        if matches!(target.response, ResearchResponse::Binary { .. }) && outcome_event.is_some() {
            return Err(feature_conflict("comparison_outcome_event"));
        }
        let mut result = Self {
            version: COMPARISON_TRIGGER_VERSION.into(),
            rules_hash: rules.content_hash()?,
            target: target.clone(),
            score_threshold: score_threshold.normalized()?,
            outcome_event: outcome_event
                .map(ComparisonThreshold::normalized)
                .transpose()?,
            content_hash: String::new(),
        };
        result.content_hash = content_hash(&(COMPARISON_TRIGGER_VERSION, &result))?;
        bounded_encoding(&result, rules.maximum_sample_bytes)?;
        Ok(result)
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn target(&self) -> &ResearchTarget {
        &self.target
    }
    pub fn score_threshold(&self) -> &ComparisonThreshold {
        &self.score_threshold
    }
    pub fn outcome_event(&self) -> Option<&ComparisonThreshold> {
        self.outcome_event.as_ref()
    }
}

#[derive(Clone, Copy)]
pub enum ComparisonTriggerModel<'a> {
    Linear {
        model: &'a ComparisonLinearCandidates,
        selection: &'a ComparisonTuningSelection,
    },
    B0(&'a ComparisonB0Model),
    PreparationFailure(ComparisonTriggerFailure<'a>),
}

/// Declaration of an original preparation failure; application verifies its actual publication.
#[derive(Clone, Copy)]
pub struct ComparisonTriggerFailure<'a> {
    pub target: &'a ResearchTarget,
    pub baseline: ResearchBaseline,
    pub track: ResearchTrack,
    pub registered_samples: usize,
    pub schema_hash: &'a str,
    pub model_hash: &'a str,
    pub tuning_hash: &'a str,
    pub failure: &'a ComparisonCandidateFailure,
}
impl ComparisonTriggerFailure<'_> {
    pub(super) fn validate(
        &self,
        schema: &ComparisonModelSchema,
        rules: &ComparisonRules,
    ) -> Result<()> {
        rules.validate()?;
        self.target.validate()?;
        let batch_valid = match self.failure.stage {
            ComparisonCandidateFailureStage::Scaling => self.failure.batch.is_none(),
            ComparisonCandidateFailureStage::Statistics
            | ComparisonCandidateFailureStage::Aggregation => self.failure.batch.is_some_and(|b| {
                b < self
                    .registered_samples
                    .div_ceil(rules.statistics_batch_size)
            }),
        };
        if self.baseline == ResearchBaseline::B0
            || self.schema_hash != schema.content_hash()
            || self.registered_samples == 0
            || self.registered_samples > rules.maximum_samples
            || !digest(self.model_hash)
            || !digest(self.tuning_hash)
            || self.failure.error.code != "numerical_failure"
            || !batch_valid
        {
            return Err(conflict());
        }
        bounded_encoding(self.failure, rules.maximum_sample_bytes)?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonTriggerState {
    Triggered,
    NotTriggered,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonTriggerUnknown {
    ModelNotSelected,
    InputExcluded,
    NoTrainingData,
    TrainingUnavailable,
    FitNumericalFailure,
    PreparationNumericalFailure,
    NumericalFailure,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "control", rename_all = "snake_case")]
pub enum ComparisonTriggerComponentKind {
    SelectedLinear,
    B0(ComparisonB0ControlKind),
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonTriggerComponent {
    pub kind: ComparisonTriggerComponentKind,
    pub score: Option<String>,
    pub state: ComparisonTriggerState,
    pub unknown_reason: Option<ComparisonTriggerUnknown>,
    pub error: Option<DomainError>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonOutcomeEventState {
    Positive,
    Negative,
    Unknown,
    NotApplicable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonOutcomeEventExclusion {
    EventNotDefined,
    UnknownLabel,
    OutsidePopulation,
    OutsidePartitions,
    OriginalIsolationExcluded,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonOutcomeEvent {
    pub state: ComparisonOutcomeEventState,
    /// Does not depend on features or prediction. Stage/in_sample still govern OOS use.
    pub evaluation_eligible: bool,
    pub exclusions: Vec<ComparisonOutcomeEventExclusion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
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

/// Produced only from original model computation; serialized flags are not source proof.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonTriggerRow {
    version: String,
    policy_hash: String,
    context: ComparisonFeatureContext,
    baseline: ResearchBaseline,
    track: ResearchTrack,
    original_isolation: ResearchIsolatedSample,
    original_label: Option<ResearchLabel>,
    cohort: ComparisonModelCohort,
    prediction: ComparisonTriggerPrediction,
    components: Vec<ComparisonTriggerComponent>,
    outcome: ComparisonOutcomeEvent,
    content_hash: String,
}
impl ComparisonTriggerRow {
    pub fn sample_id(&self) -> &str {
        &self.original_isolation.interval.sample_id
    }
    pub fn policy_hash(&self) -> &str {
        &self.policy_hash
    }
    pub fn context(&self) -> &ComparisonFeatureContext {
        &self.context
    }
    pub fn baseline(&self) -> ResearchBaseline {
        self.baseline
    }
    pub fn track(&self) -> ResearchTrack {
        self.track
    }
    pub fn original_isolation(&self) -> &ResearchIsolatedSample {
        &self.original_isolation
    }
    pub fn original_label(&self) -> Option<&ResearchLabel> {
        self.original_label.as_ref()
    }
    pub fn cohort(&self) -> &ComparisonModelCohort {
        &self.cohort
    }
    pub fn prediction(&self) -> &ComparisonTriggerPrediction {
        &self.prediction
    }
    pub fn components(&self) -> &[ComparisonTriggerComponent] {
        &self.components
    }
    pub fn outcome(&self) -> &ComparisonOutcomeEvent {
        &self.outcome
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

fn conflict() -> DomainError {
    feature_conflict("comparison_trigger_context")
}

fn component(
    kind: ComparisonTriggerComponentKind,
    value: Option<&str>,
    unknown: Option<ComparisonTriggerUnknown>,
    error: Option<&DomainError>,
    policy: &ComparisonTriggerPolicy,
) -> Result<ComparisonTriggerComponent> {
    if value.is_some() == unknown.is_some() || value.is_some() && error.is_some() {
        return Err(conflict());
    }
    let state = match value {
        Some(v) if policy.score_threshold.matches(v)? => ComparisonTriggerState::Triggered,
        Some(_) => ComparisonTriggerState::NotTriggered,
        None => ComparisonTriggerState::Unknown,
    };
    Ok(ComparisonTriggerComponent {
        kind,
        score: value.map(str::to_owned),
        state,
        unknown_reason: unknown,
        error: error.cloned(),
    })
}

fn outcome(
    policy: &ComparisonTriggerPolicy,
    input: &ComparisonCohortInput<'_>,
) -> Result<ComparisonOutcomeEvent> {
    let value = input.label.and_then(|l| l.value.as_ref());
    // Validate the original response even when no continuous event has been requested.
    let response = value.map(|v| response(v, &policy.target)).transpose()?;
    let defined = matches!(policy.target.response, ResearchResponse::Binary { .. })
        || policy.outcome_event.is_some();
    let state = if !defined {
        ComparisonOutcomeEventState::NotApplicable
    } else if let Some((y, binary_positive)) = response {
        let positive = match &policy.target.response {
            ResearchResponse::Binary { .. } => binary_positive,
            ResearchResponse::Continuous {} => policy
                .outcome_event
                .as_ref()
                .ok_or_else(conflict)?
                .matches(&y.normalize().to_string())?,
        };
        if positive {
            ComparisonOutcomeEventState::Positive
        } else {
            ComparisonOutcomeEventState::Negative
        }
    } else {
        ComparisonOutcomeEventState::Unknown
    };
    use ComparisonOutcomeEventExclusion::*;
    let mut exclusions = vec![];
    if !defined {
        exclusions.push(EventNotDefined);
    }
    if value.is_none() {
        exclusions.push(UnknownLabel);
    }
    if !input.isolation.interval.population_member {
        exclusions.push(OutsidePopulation);
    }
    if input.isolation.stage.is_none() {
        exclusions.push(OutsidePartitions);
    }
    if !input.isolation.partition_eligible {
        exclusions.push(OriginalIsolationExcluded);
    }
    Ok(ComparisonOutcomeEvent {
        state,
        evaluation_eligible: exclusions.is_empty(),
        exclusions,
    })
}

pub fn evaluate_trigger(
    policy: &ComparisonTriggerPolicy,
    model: ComparisonTriggerModel<'_>,
    schema: &ComparisonModelSchema,
    input: ComparisonCohortInput<'_>,
    sources: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ComparisonTriggerRow> {
    let (target, baseline, track) = match model {
        ComparisonTriggerModel::Linear { model, .. } => (
            model.target(),
            model.scaler().baseline(),
            model.scaler().track(),
        ),
        ComparisonTriggerModel::B0(model) => (model.target(), ResearchBaseline::B0, model.track()),
        ComparisonTriggerModel::PreparationFailure(failed) => {
            failed.validate(schema, rules)?;
            (failed.target, failed.baseline, failed.track)
        }
    };
    if policy.rules_hash != rules.content_hash()?
        || policy.target != *target
        || input.label.is_some_and(|l| l.target != policy.target)
    {
        return Err(conflict());
    }
    let copy = || ComparisonCohortInput {
        context: input.context,
        cells: input.cells,
        isolation: input.isolation,
        label: input.label,
    };
    let cohort = select_comparison_sample(schema, track, copy(), sources, rules)?;
    let event = outcome(policy, &input)?;
    let mut components = vec![];
    let prediction = match model {
        ComparisonTriggerModel::PreparationFailure(failed) => {
            components.push(component(
                ComparisonTriggerComponentKind::SelectedLinear,
                None,
                Some(ComparisonTriggerUnknown::PreparationNumericalFailure),
                Some(&failed.failure.error),
                policy,
            )?);
            ComparisonTriggerPrediction::PreparationFailure {
                model_hash: failed.model_hash.into(),
                tuning_hash: failed.tuning_hash.into(),
                failure: failed.failure.clone(),
            }
        }
        ComparisonTriggerModel::Linear { model, selection } => {
            let selected = selection.selected_candidate(model)?;
            let prediction = model.predict(schema, copy(), sources, rules)?;
            let decision = match selected {
                None => component(
                    ComparisonTriggerComponentKind::SelectedLinear,
                    None,
                    Some(ComparisonTriggerUnknown::ModelNotSelected),
                    None,
                    policy,
                )?,
                Some(candidate) => {
                    let score = prediction
                        .scores
                        .iter()
                        .find(|s| s.penalty == candidate.penalty)
                        .ok_or_else(conflict)?;
                    let unknown = match score.status {
                        ComparisonCandidateScoreStatus::Available => None,
                        ComparisonCandidateScoreStatus::TrainingUnavailable => {
                            Some(ComparisonTriggerUnknown::TrainingUnavailable)
                        }
                        ComparisonCandidateScoreStatus::FitNumericalFailure => {
                            Some(ComparisonTriggerUnknown::FitNumericalFailure)
                        }
                        ComparisonCandidateScoreStatus::InputExcluded => {
                            Some(ComparisonTriggerUnknown::InputExcluded)
                        }
                        ComparisonCandidateScoreStatus::NumericalFailure => {
                            Some(ComparisonTriggerUnknown::NumericalFailure)
                        }
                    };
                    component(
                        ComparisonTriggerComponentKind::SelectedLinear,
                        score.value.as_deref(),
                        unknown,
                        score.error.as_ref(),
                        policy,
                    )?
                }
            };
            components.push(decision);
            ComparisonTriggerPrediction::Linear {
                prediction,
                tuning_hash: selection.content_hash().into(),
                tuning_exclusions: selection.exclusions().to_vec(),
                selected_penalty: selection.selected_penalty().map(str::to_owned),
            }
        }
        ComparisonTriggerModel::B0(model) => {
            let prediction = model.predict(schema, copy(), sources, rules)?;
            for control in [&prediction.historical, &prediction.random] {
                let unknown = match control.status {
                    ComparisonB0ControlStatus::Available => None,
                    ComparisonB0ControlStatus::NoTrainingData => {
                        Some(ComparisonTriggerUnknown::NoTrainingData)
                    }
                    ComparisonB0ControlStatus::NumericalFailure => {
                        Some(ComparisonTriggerUnknown::NumericalFailure)
                    }
                    ComparisonB0ControlStatus::InputExcluded => {
                        Some(ComparisonTriggerUnknown::InputExcluded)
                    }
                };
                components.push(component(
                    ComparisonTriggerComponentKind::B0(control.kind),
                    control.value.as_deref(),
                    unknown,
                    control.error.as_ref(),
                    policy,
                )?);
            }
            ComparisonTriggerPrediction::B0 { prediction }
        }
    };
    let mut result = ComparisonTriggerRow {
        version: COMPARISON_TRIGGER_VERSION.into(),
        policy_hash: policy.content_hash.clone(),
        context: input.context.clone(),
        baseline,
        track,
        original_isolation: input.isolation.clone(),
        original_label: input.label.cloned(),
        cohort: cohort.models[&baseline].clone(),
        prediction,
        components,
        outcome: event,
        content_hash: String::new(),
    };
    result.content_hash = content_hash(&(COMPARISON_TRIGGER_VERSION, &result))?;
    bounded_encoding(&result, rules.maximum_sample_bytes)?;
    Ok(result)
}

#[cfg(test)]
#[path = "comparison_trigger_tests.rs"]
mod tests;
