//! One model's complete committed statistics and fixed candidates; Tune is separate.
use super::{
    comparison_runs::ComparisonRegistration,
    comparison_samples::size,
    comparison_statistics_preparation::{
        ComparisonStatisticsFailureStage, PreparedComparisonModelStatistics,
    },
    comparison_statistics_restoration::{
        ComparisonPublication, ComparisonStatisticsReadRepository, RestoredComparisonTraining,
        restore_comparison_statistics, restore_comparison_training,
    },
    comparison_training::{
        ComparisonTraining, ComparisonTrainingScale, prepare_comparison_training_reserved,
    },
    comparison_work_plan::{
        ComparisonStatisticsDependency, ComparisonWorkKind, ComparisonWorkUnit,
    },
    error::{AppError, Result},
    history_inputs::capacity,
};
use crate::domain::{
    comparison_linear::{
        ComparisonLinearCandidates, fit_b1_candidates, fit_b2_candidates, fit_b3_candidates,
        fit_b4_candidates, fit_b5_candidates, fit_b6_candidates,
    },
    comparison_models::{ComparisonModelSchema, comparison_model_schema},
    comparison_rules::ComparisonRules,
    comparison_scaling::ComparisonScaleStatus,
    comparison_statistics::{
        ComparisonStatistics, ComparisonStatisticsBuilder, ComparisonStatisticsContext,
    },
    error::DomainError,
    policy::content_hash,
    research_capabilities::{ResearchBaseline, ResearchCapabilities},
    state_inputs::conflict,
};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

const VERSION: &str = "m4-comparison-linear-preparation-v1";

pub use crate::domain::comparison_linear::{
    ComparisonCandidateFailure, ComparisonCandidateFailureStage,
};
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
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
#[derive(Debug, Serialize)]
pub struct ComparisonCandidateBatch {
    pub samples: usize,
    pub publication: ComparisonPublication,
    pub model: ComparisonCandidateBatchState,
}
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ComparisonCandidateResult {
    Calculated {
        statistics: Box<ComparisonStatistics>,
        candidates: Box<ComparisonLinearCandidates>,
    },
    NumericalFailure {
        failure: ComparisonCandidateFailure,
    },
}

/// Actual complete inputs, still unselected and unpublished.
/// ```compile_fail
/// let _: dx::application::comparison_linear_preparation::PreparedComparisonCandidates = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedComparisonCandidates {
    version: String,
    job_id: Uuid,
    header_hash: String,
    unit: ComparisonWorkUnit,
    registered_samples: usize,
    training_hash: String,
    /// None only for a complete zero-sample preparation, never a fabricated receipt.
    training_publication: Option<ComparisonPublication>,
    batches: Vec<ComparisonCandidateBatch>,
    result: ComparisonCandidateResult,
    content_hash: String,
}
impl PreparedComparisonCandidates {
    pub(crate) fn version(&self) -> &str {
        &self.version
    }
    pub(crate) fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub(crate) fn header_hash(&self) -> &str {
        &self.header_hash
    }
    pub fn result(&self) -> &ComparisonCandidateResult {
        &self.result
    }
    pub fn unit(&self) -> &ComparisonWorkUnit {
        &self.unit
    }
    pub fn batches(&self) -> &[ComparisonCandidateBatch] {
        &self.batches
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn training_hash(&self) -> &str {
        &self.training_hash
    }
    pub(crate) fn training_publication(&self) -> Option<&ComparisonPublication> {
        self.training_publication.as_ref()
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn validate_registration(&self, reg: &ComparisonRegistration) -> Result<()> {
        if self.job_id != reg.job_id()
            || self.header_hash != reg.header().content_hash()
            || reg.header().plan().units().get(self.unit.ordinal) != Some(&self.unit)
        {
            return Err(conflict("comparison_candidates_registration").into());
        }
        Ok(())
    }
}

pub(super) struct Aggregation<'a> {
    context: Option<ComparisonStatisticsContext<'a>>,
    builder: Option<ComparisonStatisticsBuilder<'a>>,
    failure: Option<ComparisonCandidateFailure>,
    next: usize,
    expected: usize,
}
impl<'a> Aggregation<'a> {
    pub(super) fn new(
        schema: &'a ComparisonModelSchema,
        scale: &'a ComparisonTrainingScale,
        reg_count: usize,
        target: &'a crate::domain::research_request::ResearchTarget,
        rules: &'a ComparisonRules,
    ) -> Result<Self> {
        let (context, builder, failure) = match scale {
            ComparisonTrainingScale::Calculated { scaler } => {
                let context = ComparisonStatisticsContext {
                    schema,
                    scaler,
                    target,
                    expected_samples: reg_count,
                    rules,
                };
                (
                    Some(context),
                    Some(ComparisonStatisticsBuilder::new(context)?),
                    None,
                )
            }
            ComparisonTrainingScale::NumericalFailure { error } => (
                None,
                None,
                Some(ComparisonCandidateFailure {
                    stage: ComparisonCandidateFailureStage::Scaling,
                    batch: None,
                    error: error.clone(),
                }),
            ),
        };
        Ok(Self {
            context,
            builder,
            failure,
            next: 0,
            expected: reg_count.div_ceil(rules.statistics_batch_size),
        })
    }
    pub(super) fn workspace(&self, rules: &ComparisonRules) -> Result<usize> {
        let state = match &self.builder {
            Some(builder) => builder.retained_bytes(rules.maximum_frozen_bytes)?,
            None => size(&self.failure, rules.maximum_frozen_bytes)?,
        };
        // Aggregate snapshots, exact solve matrices and hash encodings coexist.
        state
            .checked_mul(4)
            .and_then(|n| n.checked_add(rules.statistics_batch_size * 1024))
            .and_then(|n| n.checked_add(rules.maximum_sample_bytes * 8))
            .filter(|n| *n <= rules.maximum_frozen_bytes)
            .ok_or_else(|| capacity("comparison_candidates_workspace").into())
    }
    pub(super) fn accept(
        &mut self,
        ordinal: usize,
        value: &PreparedComparisonModelStatistics,
    ) -> Result<ComparisonCandidateBatchState> {
        if ordinal != self.next || self.next >= self.expected {
            return Err(conflict("comparison_candidates_batches").into());
        }
        let state = match value {
            PreparedComparisonModelStatistics::Calculated {
                scale_status,
                statistics,
            } => {
                if self
                    .context
                    .is_none_or(|ctx| ctx.scaler.status() != *scale_status)
                {
                    return Err(conflict("comparison_candidates_scale").into());
                }
                if let Some(builder) = self.builder.as_mut()
                    && let Err(error) = builder.accept(statistics)
                {
                    if error.code != "numerical_failure" {
                        return Err(error.into());
                    }
                    self.failure = Some(ComparisonCandidateFailure {
                        stage: ComparisonCandidateFailureStage::Aggregation,
                        batch: Some(ordinal),
                        error,
                    });
                    self.builder = None;
                }
                ComparisonCandidateBatchState::Calculated {
                    scale_status: *scale_status,
                    statistics_hash: statistics.content_hash().into(),
                }
            }
            PreparedComparisonModelStatistics::NumericalFailure { stage, error } => {
                if error.code != "numerical_failure"
                    || (*stage == ComparisonStatisticsFailureStage::Scaling)
                        != self.context.is_none()
                {
                    return Err(conflict("comparison_candidates_failure").into());
                }
                if self.failure.is_none() {
                    self.failure = Some(ComparisonCandidateFailure {
                        stage: ComparisonCandidateFailureStage::Statistics,
                        batch: Some(ordinal),
                        error: error.clone(),
                    });
                }
                self.builder = None;
                ComparisonCandidateBatchState::NumericalFailure {
                    stage: *stage,
                    error: error.clone(),
                }
            }
        };
        self.next += 1;
        Ok(state)
    }
    pub(super) fn finish(
        self,
        baseline: ResearchBaseline,
        capabilities: &ResearchCapabilities,
    ) -> Result<ComparisonCandidateResult> {
        if self.next != self.expected {
            return Err(conflict("comparison_candidates_incomplete").into());
        }
        if let Some(failure) = self.failure {
            return Ok(ComparisonCandidateResult::NumericalFailure { failure });
        }
        let context = self
            .context
            .ok_or_else(|| conflict("comparison_candidates_context"))?;
        let statistics = self
            .builder
            .ok_or_else(|| conflict("comparison_candidates_context"))?
            .finish()?;
        let candidates = match baseline {
            ResearchBaseline::B1 => fit_b1_candidates(capabilities, context, &statistics),
            ResearchBaseline::B2 => fit_b2_candidates(capabilities, context, &statistics),
            ResearchBaseline::B3 => fit_b3_candidates(capabilities, context, &statistics),
            ResearchBaseline::B4 => fit_b4_candidates(capabilities, context, &statistics),
            ResearchBaseline::B5 => fit_b5_candidates(capabilities, context, &statistics),
            ResearchBaseline::B6 => fit_b6_candidates(capabilities, context, &statistics),
            ResearchBaseline::B0 => return Err(conflict("comparison_candidates_baseline").into()),
        }?;
        Ok(ComparisonCandidateResult::Calculated {
            statistics: Box::new(statistics),
            candidates: Box::new(candidates),
        })
    }
}

enum TrainingInput {
    Published(RestoredComparisonTraining),
    Empty(ComparisonTraining),
}
impl TrainingInput {
    fn training(&self) -> &ComparisonTraining {
        match self {
            Self::Published(value) => value.training(),
            Self::Empty(value) => value,
        }
    }
    fn publication(&self) -> Option<&ComparisonPublication> {
        match self {
            Self::Published(value) => Some(value.publication()),
            Self::Empty(_) => None,
        }
    }
}

pub async fn prepare_comparison_candidates<R: ComparisonStatisticsReadRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    baseline: ResearchBaseline,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonCandidates> {
    let timeout = Duration::from_secs(registration.request().retry.unit_timeout_seconds.into());
    let deadline = Instant::now() + timeout;
    let check = || {
        check()?;
        if Instant::now() >= deadline {
            return Err(AppError::WorkTimeout);
        }
        Ok(())
    };
    tokio::time::timeout(
        timeout,
        prepare(repository, registration, baseline, reserved_bytes, &check),
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
}

async fn prepare<R: ComparisonStatisticsReadRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    baseline: ResearchBaseline,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonCandidates> {
    check()?;
    let header = reg.header();
    let rules = &reg.request().rules;
    let maximum = rules
        .maximum_frozen_bytes
        .checked_sub(reserved_bytes)
        .ok_or_else(|| capacity("comparison_candidates_workspace"))?;
    size(reg, maximum)?;
    let count = header.plan().registered_samples();
    let expected = count.div_ceil(rules.statistics_batch_size);
    let unit = header.plan().units().iter().find(|u| matches!(u.work,
        ComparisonWorkKind::Model { baseline: b, statistics: ComparisonStatisticsDependency::CompleteBatches { batches } } if b == baseline && batches == expected
    )).ok_or_else(|| conflict("comparison_candidates_unit"))?;
    let training = if count == 0 {
        // No statistical publication exists for an empty input. Model persistence
        // will verify/create its first Train in the separate atomic model task.
        TrainingInput::Empty(
            prepare_comparison_training_reserved(repository, reg, reserved_bytes, check).await?,
        )
    } else {
        TrainingInput::Published(
            restore_comparison_training(repository, reg, reserved_bytes, check).await?,
        )
    };
    check()?;
    let original = header.original();
    let schema = comparison_model_schema(&original.capabilities, rules)?;
    let scale = training
        .training()
        .scales()
        .get(&baseline)
        .ok_or_else(|| conflict("comparison_candidates_scale"))?;
    let mut aggregate =
        Aggregation::new(&schema, scale, count, &original.configuration.target, rules)?;
    let mut batches = Vec::with_capacity(expected);
    let mut samples = 0;
    for ordinal in 0..expected {
        check()?;
        let held = size(&(&schema, &batches), maximum)? + 16;
        let reserved = held
            .checked_add(aggregate.workspace(rules)?)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity("comparison_candidates_workspace"))?;
        let TrainingInput::Published(published) = &training else {
            return Err(conflict("comparison_candidates_publication").into());
        };
        let restored = restore_comparison_statistics(
            repository,
            reg,
            published,
            ordinal,
            reserved + reserved_bytes,
            check,
        )
        .await?;
        check()?;
        size(
            &(reg, training.training(), training.publication(), &restored),
            maximum
                .checked_sub(reserved)
                .ok_or_else(|| capacity("comparison_candidates_workspace"))?,
        )?;
        let batch = restored.statistics();
        let value = batch
            .models()
            .get(&baseline)
            .ok_or_else(|| conflict("comparison_candidates_baseline"))?;
        let model = aggregate.accept(ordinal, value)?;
        samples += batch.samples();
        batches.push(ComparisonCandidateBatch {
            samples: batch.samples(),
            publication: restored.publication().clone(),
            model,
        });
        check()?;
        tokio::task::yield_now().await;
    }
    if samples != count {
        return Err(conflict("comparison_candidates_samples").into());
    }
    let held = size(
        &(
            reg,
            training.training(),
            training.publication(),
            &schema,
            &batches,
        ),
        maximum,
    )?;
    if held
        .checked_add(aggregate.workspace(rules)?)
        .is_none_or(|n| n > maximum)
    {
        return Err(capacity("comparison_candidates_workspace").into());
    }
    check()?;
    let result = aggregate.finish(baseline, &original.capabilities)?;
    let prepared = CandidatePreparationContext {
        reg,
        training: training.training(),
        publication: training.publication(),
        schema: &schema,
        unit,
    }
    .freeze(batches, result, maximum)?;
    check()?;
    Ok(prepared)
}

/// Same canonical envelope for independent preparation and complete-set recovery.
pub(super) struct CandidatePreparationContext<'a> {
    pub reg: &'a ComparisonRegistration,
    pub training: &'a ComparisonTraining,
    pub publication: Option<&'a ComparisonPublication>,
    pub schema: &'a ComparisonModelSchema,
    pub unit: &'a ComparisonWorkUnit,
}
impl CandidatePreparationContext<'_> {
    pub(super) fn freeze(
        &self,
        batches: Vec<ComparisonCandidateBatch>,
        result: ComparisonCandidateResult,
        maximum: usize,
    ) -> Result<PreparedComparisonCandidates> {
        let reg = self.reg;
        let mut prepared = PreparedComparisonCandidates {
            version: VERSION.into(),
            job_id: reg.job_id(),
            header_hash: reg.header().content_hash().into(),
            unit: self.unit.clone(),
            registered_samples: reg.header().plan().registered_samples(),
            training_hash: self.training.content_hash().into(),
            training_publication: self.publication.cloned(),
            batches,
            result,
            content_hash: String::new(),
        };
        let held = size(
            &(reg, self.training, self.publication, self.schema),
            maximum,
        )?;
        if size(&prepared, maximum)?
            .checked_mul(3)
            .and_then(|n| n.checked_add(held))
            .is_none_or(|n| n > maximum)
        {
            return Err(capacity("comparison_candidates_workspace").into());
        }
        prepared.content_hash = content_hash(&prepared)?;
        prepared.validate_registration(reg)?;
        Ok(prepared)
    }
}

#[cfg(test)]
#[path = "comparison_linear_preparation_tests.rs"]
mod tests;
