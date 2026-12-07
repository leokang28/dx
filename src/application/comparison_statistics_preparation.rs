//! Compute one complete original statistics unit without holding both input pages.
use super::{
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_samples::size,
    comparison_training::{ComparisonTraining, ComparisonTrainingScale},
    comparison_work_plan::{ComparisonWorkKind, ComparisonWorkUnit},
    error::{AppError, Result},
};
use crate::domain::{
    comparison_cohorts::ComparisonCohortInput,
    comparison_models::{ComparisonModelSchema, comparison_model_schema},
    comparison_rules::ComparisonRules,
    comparison_scaling::{ComparisonScaleStatus, ComparisonScalingInput},
    comparison_statistics::{
        ComparisonStatisticsBatch, ComparisonStatisticsBatchBuilder, ComparisonStatisticsContext,
        ComparisonStatisticsInput,
    },
    error::DomainError,
    policy::content_hash,
    research_capabilities::ResearchBaseline,
    research_request::ResearchTarget,
    state_inputs::conflict,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use uuid::Uuid;

const VERSION: &str = "m4-comparison-statistics-preparation-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonStatisticsFailureStage {
    Scaling,
    Statistics,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PreparedComparisonModelStatistics {
    Calculated {
        scale_status: ComparisonScaleStatus,
        statistics: Box<ComparisonStatisticsBatch>,
    },
    NumericalFailure {
        stage: ComparisonStatisticsFailureStage,
        error: DomainError,
    },
}

/// Complete computed evidence, bound to the actual frozen registration and Train.
/// Receipt/checkpoint atomicity is a separate persistence responsibility.
/// ```compile_fail
/// let _: dx::application::comparison_statistics_preparation::PreparedComparisonStatistics =
///     serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedComparisonStatistics {
    version: String,
    job_id: Uuid,
    header_hash: String,
    training_hash: String,
    unit: ComparisonWorkUnit,
    first_sample: usize,
    samples: usize,
    input_page_hashes: Vec<String>,
    models: BTreeMap<ResearchBaseline, PreparedComparisonModelStatistics>,
    content_hash: String,
}
impl PreparedComparisonStatistics {
    pub fn unit(&self) -> &ComparisonWorkUnit {
        &self.unit
    }
    pub fn samples(&self) -> usize {
        self.samples
    }
    pub(crate) fn first_sample(&self) -> usize {
        self.first_sample
    }
    pub(crate) fn input_page_hashes(&self) -> &[String] {
        &self.input_page_hashes
    }
    pub fn models(&self) -> &BTreeMap<ResearchBaseline, PreparedComparisonModelStatistics> {
        &self.models
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn validate_context(
        &self,
        registration: &ComparisonRegistration,
        training: &ComparisonTraining,
    ) -> Result<()> {
        training.validate_registration(registration)?;
        if self.job_id != registration.job_id()
            || self.header_hash != registration.header().content_hash()
            || self.training_hash != training.content_hash()
            || registration.header().plan().units().get(self.unit.ordinal) != Some(&self.unit)
        {
            return Err(conflict("comparison_statistics_preparation").into());
        }
        Ok(())
    }
}

enum ModelState<'a> {
    Active {
        scale_status: ComparisonScaleStatus,
        builder: Box<ComparisonStatisticsBatchBuilder<'a>>,
    },
    Failed {
        stage: ComparisonStatisticsFailureStage,
        error: DomainError,
    },
}
struct StatisticsSet<'a> {
    models: BTreeMap<ResearchBaseline, ModelState<'a>>,
    rules: &'a ComparisonRules,
}
impl<'a> StatisticsSet<'a> {
    fn new(
        schema: &'a ComparisonModelSchema,
        scales: &'a BTreeMap<ResearchBaseline, ComparisonTrainingScale>,
        expected_samples: usize,
        target: &'a ResearchTarget,
        rules: &'a ComparisonRules,
        batch: usize,
    ) -> Result<Self> {
        if scales.keys().copied().collect::<Vec<_>>() != ResearchBaseline::ALL[1..] {
            return Err(conflict("comparison_statistics_models").into());
        }
        let models = scales
            .iter()
            .map(|(&baseline, scale)| {
                let state = match scale {
                    ComparisonTrainingScale::Calculated { scaler } => ModelState::Active {
                        scale_status: scaler.status(),
                        builder: Box::new(ComparisonStatisticsBatchBuilder::new(
                            ComparisonStatisticsContext {
                                schema,
                                scaler,
                                target,
                                expected_samples,
                                rules,
                            },
                            batch,
                        )?),
                    },
                    ComparisonTrainingScale::NumericalFailure { error } => ModelState::Failed {
                        stage: ComparisonStatisticsFailureStage::Scaling,
                        error: error.clone(),
                    },
                };
                Ok((baseline, state))
            })
            .collect::<Result<_>>()?;
        Ok(Self { models, rules })
    }
    fn workspace(&self, next_rows: usize) -> Result<usize> {
        if next_rows > self.rules.batch_size {
            return Err(capacity());
        }
        let maximum = self.rules.maximum_frozen_bytes;
        let mut bytes = self.rules.maximum_sample_bytes * 3;
        for state in self.models.values() {
            let retained = match state {
                ModelState::Active { builder, .. } => builder.retained_bytes(maximum)?,
                ModelState::Failed { stage, error } => size(&(stage, error), maximum)?,
            };
            // Existing, transactional clone and final encoding coexist. Each new
            // row may add an ID and a Train or Tune dependency-group digest.
            bytes = bytes
                .checked_add(retained * 3)
                .and_then(|n| n.checked_add(next_rows * 67 * 2 * 3))
                .filter(|n| *n <= maximum)
                .ok_or_else(capacity)?;
        }
        Ok(bytes)
    }
    fn finish(self) -> Result<BTreeMap<ResearchBaseline, PreparedComparisonModelStatistics>> {
        self.models
            .into_iter()
            .map(|(baseline, state)| {
                let value = match state {
                    ModelState::Active {
                        scale_status,
                        builder,
                    } => PreparedComparisonModelStatistics::Calculated {
                        scale_status,
                        statistics: Box::new((*builder).finish()?),
                    },
                    ModelState::Failed { stage, error } => {
                        PreparedComparisonModelStatistics::NumericalFailure { stage, error }
                    }
                };
                Ok((baseline, value))
            })
            .collect()
    }
}
impl ModelState<'_> {
    fn accept(
        &mut self,
        rows: &[ComparisonStatisticsInput<'_>],
        sources: &BTreeMap<String, crate::domain::comparison_features::ComparisonSourceReference>,
    ) -> Result<()> {
        if let Self::Active { builder, .. } = self {
            match builder.accept(rows, sources) {
                Ok(()) => {}
                Err(error) if error.code == "numerical_failure" => {
                    *self = Self::Failed {
                        stage: ComparisonStatisticsFailureStage::Statistics,
                        error,
                    };
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}
fn capacity() -> AppError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_statistics_workspace",
        "statistics preparation exceeds registered shared workspace",
    )
    .into()
}

pub async fn prepare_comparison_statistics<R: ComparisonRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    training: &ComparisonTraining,
    unit_ordinal: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonStatistics> {
    prepare_comparison_statistics_reserved(
        repository,
        registration,
        training,
        unit_ordinal,
        0,
        check,
    )
    .await
}

/// The caller's still-live aggregates share the original preparation allowance.
pub async fn prepare_comparison_statistics_reserved<R: ComparisonRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    training: &ComparisonTraining,
    unit_ordinal: usize,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonStatistics> {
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
        prepare(
            repository,
            registration,
            training,
            unit_ordinal,
            reserved_bytes,
            &check,
        ),
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
}
async fn prepare<R: ComparisonRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    training: &ComparisonTraining,
    ordinal: usize,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonStatistics> {
    check()?;
    training.validate_registration(registration)?;
    let header = registration.header();
    let unit = header
        .plan()
        .units()
        .get(ordinal)
        .ok_or_else(|| conflict("comparison_statistics_unit"))?;
    let ComparisonWorkKind::Statistics {
        batch, input_pages, ..
    } = &unit.work
    else {
        return Err(conflict("comparison_statistics_unit").into());
    };
    let rules = &registration.request().rules;
    let maximum = rules
        .maximum_frozen_bytes
        .checked_sub(reserved_bytes)
        .ok_or_else(capacity)?;
    size(&(registration, training), maximum)?;
    let original = header.original();
    let schema = comparison_model_schema(&original.capabilities, rules)?;
    let mut set = StatisticsSet::new(
        &schema,
        training.scales(),
        original.counts.registered,
        &original.configuration.target,
        rules,
        *batch,
    )?;
    let first_sample = batch * rules.statistics_batch_size;
    let expected_samples =
        (original.counts.registered - first_sample).min(rules.statistics_batch_size);
    let mut samples = 0;
    let mut input_bytes: usize = 2;
    let mut hashes = Vec::with_capacity(input_pages.len());
    for &page_ordinal in input_pages {
        check()?;
        let expected = &header.plan().input_pages()[page_ordinal];
        let held = size(&(training, &schema, unit, &hashes), maximum)?;
        let reserved = held
            .checked_add(set.workspace(expected.samples)?)
            .and_then(|n| n.checked_add(256))
            .filter(|n| *n <= maximum)
            .ok_or_else(capacity)?;
        let page = repository
            .comparison_input_page_reserved(registration, page_ordinal, reserved + reserved_bytes)
            .await?;
        check()?;
        size(
            &(registration, &page),
            maximum.checked_sub(reserved).ok_or_else(capacity)?,
        )?;
        if page.frozen.header_hash != header.content_hash()
            || page.frozen.ordinal != page_ordinal
            || page.frozen.features.len() != expected.samples
            || page.frozen.cohorts.len() != expected.samples
            || expected.first_sample != first_sample + samples
        {
            return Err(conflict("comparison_statistics_page").into());
        }
        let rows: Vec<_> = page
            .frozen
            .features
            .iter()
            .zip(&page.frozen.cohorts)
            .map(|(f, c)| ComparisonStatisticsInput {
                sample: ComparisonScalingInput {
                    ordinal: f.original.ordinal,
                    row: ComparisonCohortInput {
                        context: &f.original.context,
                        cells: &f.cells,
                        isolation: &f.original.isolation,
                        label: f.original.outcome.label.as_ref(),
                    },
                },
                dependency: &c.original_dependency,
            })
            .collect();
        // Preserve the original complete-unit encoding limit even when every
        // model already failed. Repository authority still validates each page.
        for row in &rows {
            let bytes = size(
                &(
                    row.sample.ordinal,
                    row.sample.row.context,
                    row.sample.row.cells,
                    row.sample.row.isolation,
                    row.sample.row.label,
                    row.dependency,
                ),
                rules.maximum_sample_bytes,
            )?;
            input_bytes = input_bytes
                .checked_add(bytes + usize::from(samples > 0))
                .filter(|n| *n <= rules.maximum_batch_bytes)
                .ok_or_else(capacity)?;
            samples += 1;
        }
        for state in set.models.values_mut() {
            check()?;
            state.accept(&rows, &header.sources)?;
            tokio::task::yield_now().await;
        }
        hashes.push(page.frozen.content_hash().to_owned());
    }
    if samples != expected_samples {
        return Err(conflict("comparison_statistics_complete").into());
    }
    check()?;
    let context_bytes = size(&(registration, training, &schema), maximum)?;
    let workspace = set.workspace(0)?;
    if context_bytes
        .checked_add(size(&hashes, maximum)?)
        .and_then(|n| n.checked_add(workspace))
        .is_none_or(|n| n > maximum)
    {
        return Err(capacity());
    }
    let mut result = PreparedComparisonStatistics {
        version: VERSION.into(),
        job_id: registration.job_id(),
        header_hash: header.content_hash().into(),
        training_hash: training.content_hash().into(),
        unit: unit.clone(),
        first_sample,
        samples,
        input_page_hashes: hashes,
        models: set.finish()?,
        content_hash: String::new(),
    };
    if size(&result, maximum)?
        .checked_mul(3)
        .and_then(|n| n.checked_add(context_bytes))
        .is_none_or(|n| n > maximum)
    {
        return Err(capacity());
    }
    result.content_hash = content_hash(&result)?;
    size(&(registration, training, &schema, &result), maximum)?;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "comparison_statistics_preparation_tests.rs"]
mod tests;
