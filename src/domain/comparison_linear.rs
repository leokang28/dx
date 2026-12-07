//! Qualified candidate fits and scores. Selection remains a separate Tune-only operation.
use super::{
    comparison_cohorts::{
        ComparisonCohortExclusion, ComparisonCohortInput, select_comparison_sample,
    },
    comparison_features::{ComparisonSourceReference, feature_conflict},
    comparison_l2::{ComparisonL2Solution, solve_training_l2},
    comparison_models::{ComparisonModelSchema, comparison_model_schema},
    comparison_rules::{ComparisonRules, normalized_target},
    comparison_scaling::{ComparisonScaleStatus, ComparisonScaledRow, ComparisonScaler},
    comparison_statistics::{ComparisonStatistics, ComparisonStatisticsContext},
    error::{DomainError, Result},
    policy::content_hash,
    research_capabilities::{
        ResearchBaseline, ResearchBaselineCapability, ResearchCapabilities,
        ResearchCapabilityStatus,
    },
    research_request::ResearchTarget,
    state_inputs::bounded_encoding,
    state_numeric::{number, product, store, sum},
};
use serde::Serialize;
use std::collections::BTreeMap;

pub const COMPARISON_LINEAR_VERSION: &str = "m4-baseline-linear-candidates-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonCandidateFailureStage {
    Scaling,
    Statistics,
    Aggregation,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonCandidateFailure {
    pub stage: ComparisonCandidateFailureStage,
    pub batch: Option<usize>,
    pub error: DomainError,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonTrainingExclusion {
    Unsupported,
    NoTrainingData,
    InsufficientSamples,
    InsufficientGroups,
    SingleClass,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonTrainingEligibility {
    pub eligible_samples: usize,
    pub used_samples: usize,
    pub combined_groups: usize,
    pub positive_samples: Option<usize>,
    pub exclusions: Vec<ComparisonTrainingExclusion>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonCandidateFitStatus {
    Fitted,
    TrainingUnavailable,
    NumericalFailure,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonCandidateFit {
    pub penalty: String,
    pub status: ComparisonCandidateFitStatus,
    pub solution: Option<ComparisonL2Solution>,
    pub error: Option<DomainError>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonCandidateSelection {
    NotSelected,
}

/// Only an eligible original context and complete immutable statistics can create candidates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonLinearCandidates {
    version: String,
    rules_hash: String,
    schema_hash: String,
    target: ResearchTarget,
    original_capability: ResearchBaselineCapability,
    scaler: ComparisonScaler,
    statistics_hash: String,
    registered_samples: usize,
    training: ComparisonTrainingEligibility,
    candidates: Vec<ComparisonCandidateFit>,
    selection: ComparisonCandidateSelection,
    parameter_hash: String,
    content_hash: String,
}
impl ComparisonLinearCandidates {
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn target(&self) -> &ResearchTarget {
        &self.target
    }

    pub fn training(&self) -> &ComparisonTrainingEligibility {
        &self.training
    }
    pub fn candidates(&self) -> &[ComparisonCandidateFit] {
        &self.candidates
    }
    pub fn selection(&self) -> ComparisonCandidateSelection {
        self.selection
    }
    pub fn original_capability(&self) -> &ResearchBaselineCapability {
        &self.original_capability
    }
    pub fn scaler(&self) -> &ComparisonScaler {
        &self.scaler
    }
    pub fn parameter_hash(&self) -> &str {
        &self.parameter_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    pub(crate) fn validate_statistics(
        &self,
        context: ComparisonStatisticsContext<'_>,
        statistics: &ComparisonStatistics,
    ) -> Result<()> {
        statistics.validate_context(context)?;
        if self.rules_hash != context.rules.content_hash()?
            || self.schema_hash != context.schema.content_hash()
            || self.target != *context.target
            || self.scaler != *context.scaler
            || self.statistics_hash != statistics.content_hash()
            || self.registered_samples != statistics.registered_samples()
        {
            return Err(conflict());
        }
        Ok(())
    }

    /// Scores for all registered candidates, never a selected model or calibrated probability.
    pub fn predict(
        &self,
        schema: &ComparisonModelSchema,
        input: ComparisonCohortInput<'_>,
        sources: &BTreeMap<String, ComparisonSourceReference>,
        rules: &ComparisonRules,
    ) -> Result<ComparisonLinearPrediction> {
        if self.rules_hash != rules.content_hash()?
            || self.schema_hash != schema.content_hash()
            || input.label.is_some_and(|l| l.target != self.target)
        {
            return Err(conflict());
        }
        let selection = select_comparison_sample(
            schema,
            self.scaler.track(),
            ComparisonCohortInput {
                context: input.context,
                cells: input.cells,
                isolation: input.isolation,
                label: input.label,
            },
            sources,
            rules,
        )?;
        let selected = &selection.models[&self.scaler.baseline()];
        let (transformed, transform_error) = if selected.prediction_input_eligible
            && self
                .candidates
                .iter()
                .any(|c| c.status == ComparisonCandidateFitStatus::Fitted)
        {
            match self.scaler.transform(schema, input, sources, rules) {
                Ok(row) => (Some(row), None),
                Err(e) if e.code == "numerical_failure" => (None, Some(e)),
                Err(e) => return Err(e),
            }
        } else {
            (None, None)
        };
        let mut scores = Vec::with_capacity(self.candidates.len());
        for candidate in &self.candidates {
            let mut score = ComparisonCandidateScore {
                penalty: candidate.penalty.clone(),
                status: ComparisonCandidateScoreStatus::TrainingUnavailable,
                value: None,
                error: candidate.error.clone(),
            };
            match candidate.status {
                ComparisonCandidateFitStatus::TrainingUnavailable => {}
                ComparisonCandidateFitStatus::NumericalFailure => {
                    score.status = ComparisonCandidateScoreStatus::FitNumericalFailure;
                }
                ComparisonCandidateFitStatus::Fitted if !selected.prediction_input_eligible => {
                    score.status = ComparisonCandidateScoreStatus::InputExcluded;
                }
                ComparisonCandidateFitStatus::Fitted => {
                    let result = match &transform_error {
                        Some(e) => Err(e.clone()),
                        None => linear_score(
                            candidate
                                .solution
                                .as_ref()
                                .expect("fitted candidate has solution"),
                            transformed
                                .as_ref()
                                .and_then(|r| r.values.as_deref())
                                .ok_or_else(conflict)?,
                        ),
                    };
                    match result {
                        Ok(value) => {
                            score.status = ComparisonCandidateScoreStatus::Available;
                            score.value = Some(value);
                        }
                        Err(e) if e.code == "numerical_failure" => {
                            score.status = ComparisonCandidateScoreStatus::NumericalFailure;
                            score.error = Some(e);
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            scores.push(score);
        }
        let mut result = ComparisonLinearPrediction {
            sample_id: selection.sample_id,
            model_hash: self.content_hash.clone(),
            selection_hash: selection.content_hash,
            selection: self.selection,
            input_exclusions: selected.prediction_exclusions.clone(),
            in_sample: selected.in_sample,
            label_use_eligible: selected.label_use_eligible,
            transformed,
            transform_error,
            scores,
            content_hash: String::new(),
        };
        result.content_hash = content_hash(&(COMPARISON_LINEAR_VERSION, &result))?;
        bounded_encoding(&result, rules.maximum_sample_bytes)?;
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonCandidateScoreStatus {
    Available,
    TrainingUnavailable,
    FitNumericalFailure,
    InputExcluded,
    NumericalFailure,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonCandidateScore {
    pub penalty: String,
    pub status: ComparisonCandidateScoreStatus,
    pub value: Option<String>,
    pub error: Option<DomainError>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonLinearPrediction {
    pub sample_id: String,
    pub model_hash: String,
    pub selection_hash: String,
    pub selection: ComparisonCandidateSelection,
    pub input_exclusions: Vec<ComparisonCohortExclusion>,
    pub in_sample: bool,
    pub label_use_eligible: bool,
    pub transformed: Option<ComparisonScaledRow>,
    pub transform_error: Option<DomainError>,
    pub scores: Vec<ComparisonCandidateScore>,
    pub content_hash: String,
}

fn conflict() -> DomainError {
    feature_conflict("comparison_linear_context")
}
fn linear_score(solution: &ComparisonL2Solution, values: &[String]) -> Result<String> {
    if solution.coefficients().len() != values.len() {
        return Err(conflict());
    }
    let calculate = || {
        let mut value = number(solution.intercept())?;
        for (coefficient, x) in solution.coefficients().iter().zip(values) {
            let term = number(&store(product(number(coefficient)?, number(x)?)?))?;
            value = sum([value, term])?;
        }
        Ok::<_, DomainError>(value.normalize().to_string())
    };
    calculate()
        .map_err(|e| DomainError::new("numerical_failure", "comparison_linear_score", &e.reason))
}

/// Application consumers bind all inputs to one original frozen population before calling.
pub fn fit_b1_candidates(
    original: &ResearchCapabilities,
    context: ComparisonStatisticsContext<'_>,
    statistics: &ComparisonStatistics,
) -> Result<ComparisonLinearCandidates> {
    fit_linear_candidates(ResearchBaseline::B1, original, context, statistics)
}

/// B2 retains all B1 columns plus the registered market proxy, including source limitations.
pub fn fit_b2_candidates(
    original: &ResearchCapabilities,
    context: ComparisonStatisticsContext<'_>,
    statistics: &ComparisonStatistics,
) -> Result<ComparisonLinearCandidates> {
    fit_linear_candidates(ResearchBaseline::B2, original, context, statistics)
}

/// B3 requires historical concept capability; numeric columns never upgrade a missing source.
pub fn fit_b3_candidates(
    original: &ResearchCapabilities,
    context: ComparisonStatisticsContext<'_>,
    statistics: &ComparisonStatistics,
) -> Result<ComparisonLinearCandidates> {
    fit_linear_candidates(ResearchBaseline::B3, original, context, statistics)
}

/// B4 independently extends B2 with the registered complete-window news fields.
pub fn fit_b4_candidates(
    original: &ResearchCapabilities,
    context: ComparisonStatisticsContext<'_>,
    statistics: &ComparisonStatistics,
) -> Result<ComparisonLinearCandidates> {
    fit_linear_candidates(ResearchBaseline::B4, original, context, statistics)
}

/// B5 independently extends B2 with complete original group analytics and limitations.
pub fn fit_b5_candidates(
    original: &ResearchCapabilities,
    context: ComparisonStatisticsContext<'_>,
    statistics: &ComparisonStatistics,
) -> Result<ComparisonLinearCandidates> {
    fit_linear_candidates(ResearchBaseline::B5, original, context, statistics)
}

/// B6 retains the complete dynamic/state intersection and range-wide optional member column.
pub fn fit_b6_candidates(
    original: &ResearchCapabilities,
    context: ComparisonStatisticsContext<'_>,
    statistics: &ComparisonStatistics,
) -> Result<ComparisonLinearCandidates> {
    fit_linear_candidates(ResearchBaseline::B6, original, context, statistics)
}

fn fit_linear_candidates(
    baseline: ResearchBaseline,
    original: &ResearchCapabilities,
    context: ComparisonStatisticsContext<'_>,
    statistics: &ComparisonStatistics,
) -> Result<ComparisonLinearCandidates> {
    let schema = comparison_model_schema(original, context.rules)?;
    let target = normalized_target(context.target)?;
    if schema != *context.schema
        || context.scaler.baseline() != baseline
        || target.response != original.response
    {
        return Err(conflict());
    }
    statistics.validate_context(context)?;
    let capability = schema.model(baseline).capability();
    let moments = statistics.training();
    use ComparisonTrainingExclusion::*;
    let mut exclusions = vec![];
    if capability.status == ResearchCapabilityStatus::Unsupported {
        exclusions.push(Unsupported);
    }
    if moments.sample_count == 0 {
        exclusions.push(NoTrainingData);
    }
    if moments.sample_count < context.rules.minimum_training_samples {
        exclusions.push(InsufficientSamples);
    }
    if moments.combined_groups.len() < context.rules.minimum_training_groups {
        exclusions.push(InsufficientGroups);
    }
    if moments.sample_count > 0
        && moments
            .positive_samples
            .is_some_and(|n| n == 0 || n == moments.sample_count)
    {
        exclusions.push(SingleClass);
    }
    let training = ComparisonTrainingEligibility {
        eligible_samples: moments.eligible_samples,
        used_samples: moments.sample_count,
        combined_groups: moments.combined_groups.len(),
        positive_samples: moments.positive_samples,
        exclusions,
    };
    if training.exclusions.is_empty() && context.scaler.status() != ComparisonScaleStatus::Ready {
        return Err(conflict());
    }
    let mut candidates = Vec::with_capacity(context.rules.penalties.len());
    for penalty in &context.rules.penalties {
        let mut candidate = ComparisonCandidateFit {
            penalty: penalty.clone(),
            status: ComparisonCandidateFitStatus::TrainingUnavailable,
            solution: None,
            error: None,
        };
        if training.exclusions.is_empty() {
            match solve_training_l2(moments, penalty, context.rules) {
                Ok(solution) => {
                    candidate.status = ComparisonCandidateFitStatus::Fitted;
                    candidate.solution = Some(solution);
                }
                Err(e) if e.code == "numerical_failure" => {
                    candidate.status = ComparisonCandidateFitStatus::NumericalFailure;
                    candidate.error = Some(e);
                }
                Err(e) => return Err(e),
            }
        }
        candidates.push(candidate);
    }
    let parameters: Vec<_> = candidates
        .iter()
        .map(|c| {
            (
                &c.penalty,
                c.status,
                c.solution.as_ref().map(|s| s.parameter_hash()),
                &c.error,
            )
        })
        .collect();
    let parameter_hash = content_hash(&(
        COMPARISON_LINEAR_VERSION,
        context.rules.content_hash()?,
        &target,
        schema.model(baseline).definitions(),
        context.scaler.track(),
        context.scaler.parameter_hash(),
        &training,
        parameters,
    ))?;
    let mut result = ComparisonLinearCandidates {
        version: COMPARISON_LINEAR_VERSION.into(),
        rules_hash: context.rules.content_hash()?,
        schema_hash: schema.content_hash().into(),
        target: context.target.clone(),
        original_capability: capability.clone(),
        scaler: context.scaler.clone(),
        statistics_hash: statistics.content_hash().into(),
        registered_samples: statistics.registered_samples(),
        training,
        candidates,
        selection: ComparisonCandidateSelection::NotSelected,
        parameter_hash,
        content_hash: String::new(),
    };
    result.content_hash = content_hash(&(COMPARISON_LINEAR_VERSION, &result))?;
    bounded_encoding(&result, context.rules.maximum_frozen_bytes)?;
    Ok(result)
}

#[cfg(test)]
#[path = "comparison_linear_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "comparison_b2_fit_tests.rs"]
mod b2_tests;

#[cfg(test)]
#[path = "comparison_b3_fit_tests.rs"]
mod b3_tests;

#[cfg(test)]
#[path = "comparison_b4_fit_tests.rs"]
mod b4_tests;

#[cfg(test)]
#[path = "comparison_b5_fit_tests.rs"]
mod b5_tests;

#[cfg(test)]
#[path = "comparison_b6_fit_tests.rs"]
pub(crate) mod b6_tests;

#[cfg(test)]
#[path = "comparison_b6_proof_fit_tests.rs"]
pub(crate) mod proof_tests;
