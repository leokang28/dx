//! Tune over actual original publications and one frozen page at a time.
use super::{
    comparison_linear_preparation::{
        ComparisonCandidateBatchState, ComparisonCandidateFailure, ComparisonCandidateResult,
        PreparedComparisonCandidates,
    },
    comparison_runs::ComparisonRegistration,
    comparison_samples::size,
    comparison_statistics_preparation::PreparedComparisonModelStatistics,
    comparison_statistics_restoration::{
        ComparisonStatisticsReadRepository, restore_comparison_statistics,
        restore_comparison_training,
    },
    comparison_work_plan::{
        ComparisonStatisticsDependency, ComparisonWorkKind, ComparisonWorkUnit,
    },
    error::{AppError, Result},
    history_inputs::capacity,
};
use crate::domain::{
    comparison_cohorts::ComparisonCohortInput,
    comparison_models::comparison_model_schema,
    comparison_scaling::ComparisonScalingInput,
    comparison_statistics::{ComparisonStatisticsContext, ComparisonStatisticsInput},
    comparison_tuning::{ComparisonTuningBuilder, ComparisonTuningSelection},
    policy::content_hash,
    state_inputs::conflict,
};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ComparisonTuningResult {
    Calculated {
        selection: Box<ComparisonTuningSelection>,
    },
    /// The original candidate preparation failed before Tune, with no invented selection.
    CandidateNumericalFailure { failure: ComparisonCandidateFailure },
}

/// Complete read-only preparation; actual model publication remains separate.
/// ```compile_fail
/// let _: dx::application::comparison_tuning_preparation::PreparedComparisonTuning = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedComparisonTuning {
    version: String,
    job_id: Uuid,
    header_hash: String,
    unit: ComparisonWorkUnit,
    registered_samples: usize,
    candidates_hash: String,
    training_hash: String,
    input_page_hashes: Vec<String>,
    result: ComparisonTuningResult,
    content_hash: String,
}
impl PreparedComparisonTuning {
    pub fn result(&self) -> &ComparisonTuningResult {
        &self.result
    }
    pub fn unit(&self) -> &ComparisonWorkUnit {
        &self.unit
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn input_page_hashes(&self) -> &[String] {
        &self.input_page_hashes
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn validate_context(
        &self,
        reg: &ComparisonRegistration,
        candidates: &PreparedComparisonCandidates,
    ) -> Result<()> {
        candidates.validate_registration(reg)?;
        if self.job_id != reg.job_id()
            || self.header_hash != reg.header().content_hash()
            || self.unit != *candidates.unit()
            || self.candidates_hash != candidates.content_hash()
            || self.training_hash != candidates.training_hash()
            || self.registered_samples != candidates.registered_samples()
        {
            return Err(conflict("comparison_tuning_preparation").into());
        }
        Ok(())
    }
}

pub async fn prepare_comparison_tuning<R: ComparisonStatisticsReadRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    candidates: &PreparedComparisonCandidates,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonTuning> {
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
        prepare(repository, registration, candidates, reserved_bytes, &check),
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
}

fn workspace(maximum: usize, parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |total, n| {
        total
            .checked_add(*n)
            .filter(|v| *v <= maximum)
            .ok_or_else(|| capacity("comparison_tuning_workspace").into())
    })
}
fn repeated(maximum: usize, bytes: usize) -> Result<usize> {
    workspace(maximum, &[bytes, bytes, bytes])
}
pub(super) fn verify_model(
    expected: &ComparisonCandidateBatchState,
    actual: &PreparedComparisonModelStatistics,
) -> Result<()> {
    let same = match (expected, actual) {
        (
            ComparisonCandidateBatchState::Calculated {
                scale_status: a,
                statistics_hash,
            },
            PreparedComparisonModelStatistics::Calculated {
                scale_status: b,
                statistics,
            },
        ) => a == b && statistics_hash == statistics.content_hash(),
        (
            ComparisonCandidateBatchState::NumericalFailure { stage: a, error: x },
            PreparedComparisonModelStatistics::NumericalFailure { stage: b, error: y },
        ) => a == b && x == y,
        _ => false,
    };
    if !same {
        return Err(conflict("comparison_tuning_original_model").into());
    }
    Ok(())
}

async fn prepare<R: ComparisonStatisticsReadRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    candidates: &PreparedComparisonCandidates,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonTuning> {
    check()?;
    candidates.validate_registration(reg)?;
    let header = reg.header();
    let rules = &reg.request().rules;
    let maximum = rules
        .maximum_frozen_bytes
        .checked_sub(reserved_bytes)
        .ok_or_else(|| capacity("comparison_tuning_workspace"))?;
    size(&(reg, candidates), maximum)?;
    let count = header.plan().registered_samples();
    let ComparisonWorkKind::Model {
        baseline,
        statistics: ComparisonStatisticsDependency::CompleteBatches { batches },
    } = &candidates.unit().work
    else {
        return Err(conflict("comparison_tuning_unit").into());
    };
    if *batches != count.div_ceil(rules.statistics_batch_size)
        || candidates.batches().len() != *batches
        || candidates.registered_samples() != count
    {
        return Err(conflict("comparison_tuning_count").into());
    }
    let training = if count == 0 {
        if candidates.training_publication().is_some() {
            return Err(conflict("comparison_tuning_publication").into());
        }
        None
    } else {
        let held = workspace(maximum, &[size(candidates, maximum)?, 32])?;
        let training =
            restore_comparison_training(repository, reg, reserved_bytes + held, check).await?;
        if Some(training.publication()) != candidates.training_publication()
            || training.training().content_hash() != candidates.training_hash()
        {
            return Err(conflict("comparison_tuning_training_publication").into());
        }
        Some(training)
    };
    let original = header.original();
    let schema = comparison_model_schema(&original.capabilities, rules)?;
    let mut tuner = match candidates.result() {
        ComparisonCandidateResult::Calculated {
            statistics,
            candidates: model,
        } => Some(ComparisonTuningBuilder::new(
            model,
            ComparisonStatisticsContext {
                schema: &schema,
                scaler: model.scaler(),
                target: &original.configuration.target,
                expected_samples: count,
                rules,
            },
            statistics,
        )?),
        ComparisonCandidateResult::NumericalFailure { .. } => None,
    };
    let mut hashes = Vec::with_capacity(header.plan().input_pages().len());
    let mut samples = 0usize;
    for (ordinal, expected) in candidates.batches().iter().enumerate() {
        check()?;
        // Restoration already counts the registration and original Train. Its
        // caller must reserve the still-borrowed candidate and Tune state.
        let tuner_bytes = tuner
            .as_ref()
            .map_or(Ok(0), |t| t.retained_bytes(maximum))?;
        let held = size(&(candidates, &schema, &hashes), maximum)?;
        let scratch = repeated(maximum, rules.maximum_sample_bytes)?;
        let reserve = workspace(
            maximum,
            &[held, repeated(maximum, tuner_bytes)?, scratch, 256],
        )?;
        let training = training
            .as_ref()
            .ok_or_else(|| conflict("comparison_tuning_publication"))?;
        let restored = restore_comparison_statistics(
            repository,
            reg,
            training,
            ordinal,
            reserved_bytes + reserve,
            check,
        )
        .await?;
        check()?;
        let statistics = restored.statistics();
        if restored.publication() != &expected.publication
            || statistics.samples() != expected.samples
        {
            return Err(conflict("comparison_tuning_statistics_publication").into());
        }
        let model = statistics
            .models()
            .get(baseline)
            .ok_or_else(|| conflict("comparison_tuning_model"))?;
        verify_model(&expected.model, model)?;
        let ComparisonWorkKind::Statistics { input_pages, .. } = &statistics.unit().work else {
            return Err(conflict("comparison_tuning_statistics_unit").into());
        };
        if input_pages.len() != statistics.input_page_hashes().len() {
            return Err(conflict("comparison_tuning_pages").into());
        }
        // The temporary batch borrows the main builder; its owned state is
        // accounted separately without counting those same references again.
        let mut pending = match (&mut tuner, model) {
            (Some(tuner), PreparedComparisonModelStatistics::Calculated { statistics, .. }) => {
                Some(tuner.begin_batch(statistics)?)
            }
            (None, _) => None,
            _ => return Err(conflict("comparison_tuning_model").into()),
        };
        let first_sample = samples;
        for (&page_ordinal, expected_hash) in input_pages.iter().zip(statistics.input_page_hashes())
        {
            check()?;
            let expected_page = header
                .plan()
                .input_pages()
                .get(page_ordinal)
                .ok_or_else(|| conflict("comparison_tuning_page"))?;
            let pending_bytes = pending
                .as_ref()
                .map_or(Ok(0), |p| p.retained_bytes(maximum))?;
            let held = size(
                &(candidates, &schema, &hashes, training, &restored),
                maximum,
            )?;
            // Transactional loss/ID/group clones and the current row encoding
            // coexist. New identity/group strings have fixed SHA256 length.
            let growth = expected_page.samples * 67 * 3;
            let reserve = workspace(
                maximum,
                &[
                    held,
                    repeated(maximum, tuner_bytes)?,
                    repeated(maximum, pending_bytes)?,
                    repeated(maximum, growth)?,
                    scratch,
                    256,
                ],
            )?;
            let page = repository
                .comparison_input_page_reserved(reg, page_ordinal, reserved_bytes + reserve)
                .await?;
            check()?;
            size(&(reg, &page), maximum - reserve)?;
            if page.frozen.header_hash != header.content_hash()
                || page.frozen.ordinal != page_ordinal
                || page_ordinal != hashes.len()
                || page.frozen.content_hash() != expected_hash
                || page.frozen.features.len() != expected_page.samples
                || page.frozen.cohorts.len() != expected_page.samples
                || expected_page.first_sample != samples
            {
                return Err(conflict("comparison_tuning_page").into());
            }
            if let Some(pending) = &mut pending {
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
                pending.accept(&rows, &header.sources)?;
            }
            samples += expected_page.samples;
            hashes.push(page.frozen.content_hash().to_owned());
            check()?;
            tokio::task::yield_now().await;
        }
        if samples - first_sample != expected.samples {
            return Err(conflict("comparison_tuning_batch_count").into());
        }
        if let Some(pending) = pending {
            pending.finish()?;
        }
        check()?;
        tokio::task::yield_now().await;
    }
    if samples != count || hashes.len() != header.plan().input_pages().len() {
        return Err(conflict("comparison_tuning_incomplete").into());
    }
    let held = size(&(reg, candidates, &schema, &training, &hashes), maximum)?;
    let tuner_bytes = tuner
        .as_ref()
        .map_or(Ok(0), |t| t.retained_bytes(maximum))?;
    workspace(
        maximum,
        &[
            held,
            repeated(maximum, tuner_bytes)?,
            repeated(maximum, rules.maximum_sample_bytes)?,
        ],
    )?;
    check()?;
    let result = match (tuner, candidates.result()) {
        (Some(tuner), ComparisonCandidateResult::Calculated { .. }) => {
            ComparisonTuningResult::Calculated {
                selection: Box::new(tuner.finish()?),
            }
        }
        (None, ComparisonCandidateResult::NumericalFailure { failure }) => {
            ComparisonTuningResult::CandidateNumericalFailure {
                failure: failure.clone(),
            }
        }
        _ => return Err(conflict("comparison_tuning_result").into()),
    };
    let prepared = freeze_tuning(reg, candidates, hashes, result, maximum, held)?;
    check()?;
    Ok(prepared)
}

/// Preserve the original selection envelope without granting publication authority.
pub(super) fn freeze_tuning(
    reg: &ComparisonRegistration,
    candidates: &PreparedComparisonCandidates,
    hashes: Vec<String>,
    result: ComparisonTuningResult,
    maximum: usize,
    held: usize,
) -> Result<PreparedComparisonTuning> {
    let mut prepared = PreparedComparisonTuning {
        version: "m4-comparison-tuning-preparation-v1".into(),
        job_id: reg.job_id(),
        header_hash: reg.header().content_hash().into(),
        unit: candidates.unit().clone(),
        registered_samples: reg.header().plan().registered_samples(),
        candidates_hash: candidates.content_hash().into(),
        training_hash: candidates.training_hash().into(),
        input_page_hashes: hashes,
        result,
        content_hash: String::new(),
    };
    workspace(
        maximum,
        &[held, repeated(maximum, size(&prepared, maximum)?)?],
    )?;
    prepared.content_hash = content_hash(&prepared)?;
    prepared.validate_context(reg, candidates)?;
    Ok(prepared)
}
