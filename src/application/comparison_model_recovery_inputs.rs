//! Shared complete-set preparation; original per-model arithmetic and envelopes stay canonical.
use super::{
    comparison_linear_preparation::{
        Aggregation, CandidatePreparationContext, ComparisonCandidateBatch,
        ComparisonCandidateResult, PreparedComparisonCandidates,
    },
    comparison_runs::ComparisonRegistration,
    comparison_samples::size,
    comparison_statistics_preparation::PreparedComparisonModelStatistics,
    comparison_statistics_restoration::{
        ComparisonStatisticsReadRepository, RestoredComparisonTraining,
        restore_comparison_statistics,
    },
    comparison_tuning_preparation::{
        ComparisonTuningResult, PreparedComparisonTuning, freeze_tuning, verify_model,
    },
    comparison_work_plan::{ComparisonStatisticsDependency, ComparisonWorkKind},
    error::Result,
    history_inputs::capacity,
};
use crate::domain::{
    comparison_cohorts::ComparisonCohortInput,
    comparison_models::comparison_model_schema,
    comparison_scaling::ComparisonScalingInput,
    comparison_statistics::{ComparisonStatisticsContext, ComparisonStatisticsInput},
    comparison_tuning::ComparisonTuningBuilder,
    research_capabilities::ResearchBaseline,
    state_inputs::conflict,
};
use std::collections::BTreeMap;

pub(super) fn budget(maximum: usize, parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, v| {
        n.checked_add(*v)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity("comparison_model_restoration_workspace").into())
    })
}

pub(super) async fn candidates<R: ComparisonStatisticsReadRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    training: &RestoredComparisonTraining,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<BTreeMap<ResearchBaseline, PreparedComparisonCandidates>> {
    check()?;
    training.validate_registration(reg)?;
    let rules = &reg.request().rules;
    let maximum = rules
        .maximum_frozen_bytes
        .checked_sub(reserved)
        .ok_or_else(|| capacity("comparison_model_restoration_workspace"))?;
    let header = reg.header();
    let original = header.original();
    let count = header.plan().registered_samples();
    let batches_count = count.div_ceil(rules.statistics_batch_size);
    let schema = comparison_model_schema(&original.capabilities, rules)?;
    if training
        .training()
        .scales()
        .keys()
        .copied()
        .collect::<Vec<_>>()
        != ResearchBaseline::ALL[1..]
    {
        return Err(conflict("comparison_model_restoration_scales").into());
    }
    let mut aggregates = BTreeMap::new();
    let mut batches = BTreeMap::new();
    for &b in &ResearchBaseline::ALL[1..] {
        aggregates.insert(
            b,
            Aggregation::new(
                &schema,
                &training.training().scales()[&b],
                count,
                &original.configuration.target,
                rules,
            )?,
        );
        batches.insert(b, Vec::with_capacity(batches_count));
    }
    let mut samples = 0;
    for ordinal in 0..batches_count {
        check()?;
        let spaces = aggregates
            .values()
            .map(|a| a.workspace(rules))
            .collect::<Result<Vec<_>>>()?;
        let reserve = budget(
            maximum,
            &[
                size(&(&schema, &batches), maximum)?,
                budget(maximum, &spaces)?,
                256,
            ],
        )?;
        let restored = restore_comparison_statistics(
            repository,
            reg,
            training,
            ordinal,
            reserved + reserve,
            check,
        )
        .await?;
        check()?;
        size(&(reg, training, &restored), maximum - reserve)?;
        for (&b, aggregate) in &mut aggregates {
            check()?;
            let actual = restored
                .statistics()
                .models()
                .get(&b)
                .ok_or_else(|| conflict("comparison_model_restoration_batch"))?;
            let state = aggregate.accept(ordinal, actual)?;
            batches
                .get_mut(&b)
                .ok_or_else(|| conflict("comparison_model_restoration_baseline"))?
                .push(ComparisonCandidateBatch {
                    samples: restored.statistics().samples(),
                    publication: restored.publication().clone(),
                    model: state,
                });
            tokio::task::yield_now().await;
        }
        samples += restored.statistics().samples();
    }
    if samples != count {
        return Err(conflict("comparison_model_restoration_samples").into());
    }
    let mut results = BTreeMap::new();
    while let Some((baseline, aggregate)) = aggregates.pop_first() {
        check()?;
        let spaces = aggregates
            .values()
            .map(|a| a.workspace(rules))
            .collect::<Result<Vec<_>>>()?;
        let other = budget(
            maximum,
            &[
                size(&(&batches, &results), maximum)?,
                budget(maximum, &spaces)?,
            ],
        )?;
        budget(
            maximum,
            &[
                other,
                size(&(reg, training, &schema), maximum)?,
                aggregate.workspace(rules)?,
            ],
        )?;
        let result = aggregate.finish(baseline, &original.capabilities)?;
        let unit=header.plan().units().iter().find(|u|matches!(u.work,
            ComparisonWorkKind::Model{baseline:b, statistics:ComparisonStatisticsDependency::CompleteBatches{batches}}
            if b==baseline && batches==batches_count)).ok_or_else(||conflict("comparison_model_restoration_unit"))?;
        let prepared = CandidatePreparationContext {
            reg,
            training: training.training(),
            publication: (count > 0).then_some(training.publication()),
            schema: &schema,
            unit,
        }
        .freeze(
            batches
                .remove(&baseline)
                .ok_or_else(|| conflict("comparison_model_restoration_baseline"))?,
            result,
            maximum - other,
        )?;
        results.insert(baseline, prepared);
        check()?;
        tokio::task::yield_now().await;
    }
    size(&(reg, training, &results), maximum)?;
    Ok(results)
}

pub(super) async fn tuning<R: ComparisonStatisticsReadRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    training: &RestoredComparisonTraining,
    candidates: &BTreeMap<ResearchBaseline, PreparedComparisonCandidates>,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<BTreeMap<ResearchBaseline, PreparedComparisonTuning>> {
    check()?;
    training.validate_registration(reg)?;
    let rules = &reg.request().rules;
    let maximum = rules
        .maximum_frozen_bytes
        .checked_sub(reserved)
        .ok_or_else(|| capacity("comparison_model_restoration_workspace"))?;
    let header = reg.header();
    let original = header.original();
    let count = header.plan().registered_samples();
    let schema = comparison_model_schema(&original.capabilities, rules)?;
    if candidates.keys().copied().collect::<Vec<_>>() != ResearchBaseline::ALL[1..] {
        return Err(conflict("comparison_model_restoration_baselines").into());
    }
    let mut tuners = BTreeMap::new();
    for (&b, c) in candidates {
        c.validate_registration(reg)?;
        if c.training_hash() != training.training().content_hash()
            || c.registered_samples() != count
            || c.training_publication() != (count > 0).then_some(training.publication())
            || c.batches().len() != count.div_ceil(rules.statistics_batch_size)
            || !matches!(c.unit().work,ComparisonWorkKind::Model{baseline,..} if baseline==b)
        {
            return Err(conflict("comparison_model_restoration_candidates").into());
        }
        let tuner = match c.result() {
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
        tuners.insert(b, tuner);
    }
    let mut hashes = Vec::with_capacity(header.plan().input_pages().len());
    let mut samples = 0usize;
    for ordinal in 0..count.div_ceil(rules.statistics_batch_size) {
        check()?;
        let tuner_sizes = tuners
            .values()
            .map(|t| {
                t.as_ref()
                    .map_or(Ok(0), |t| t.retained_bytes(maximum).map_err(Into::into))
            })
            .collect::<Result<Vec<_>>>()?;
        let tuner_space = budget(maximum, &tuner_sizes)?;
        let held = size(&(candidates, &schema, &hashes), maximum)?;
        let scratch = rules.maximum_sample_bytes * 3;
        let reserve = budget(
            maximum,
            &[held, tuner_space, tuner_space, tuner_space, scratch, 256],
        )?;
        let restored = restore_comparison_statistics(
            repository,
            reg,
            training,
            ordinal,
            reserved + reserve,
            check,
        )
        .await?;
        let statistics = restored.statistics();
        let ComparisonWorkKind::Statistics { input_pages, .. } = &statistics.unit().work else {
            return Err(conflict("comparison_model_restoration_statistics_unit").into());
        };
        if input_pages.len() != statistics.input_page_hashes().len() {
            return Err(conflict("comparison_model_restoration_pages").into());
        }
        let mut pending = BTreeMap::new();
        for (&b, tuner) in &mut tuners {
            check()?;
            let expected = &candidates[&b].batches()[ordinal];
            if restored.publication() != &expected.publication
                || statistics.samples() != expected.samples
            {
                return Err(conflict("comparison_model_restoration_statistics_publication").into());
            }
            let model = statistics
                .models()
                .get(&b)
                .ok_or_else(|| conflict("comparison_model_restoration_model"))?;
            verify_model(&expected.model, model)?;
            let value = match (tuner, model) {
                (Some(t), PreparedComparisonModelStatistics::Calculated { statistics, .. }) => {
                    Some(t.begin_batch(statistics)?)
                }
                (None, _) => None,
                _ => return Err(conflict("comparison_model_restoration_model").into()),
            };
            pending.insert(b, value);
        }
        let first_sample = samples;
        for (&page_ordinal, expected_hash) in input_pages.iter().zip(statistics.input_page_hashes())
        {
            check()?;
            let expected = header
                .plan()
                .input_pages()
                .get(page_ordinal)
                .ok_or_else(|| conflict("comparison_model_restoration_page"))?;
            let pending_sizes = pending
                .values()
                .map(|p| {
                    p.as_ref()
                        .map_or(Ok(0), |p| p.retained_bytes(maximum).map_err(Into::into))
                })
                .collect::<Result<Vec<_>>>()?;
            let pending_space = budget(maximum, &pending_sizes)?;
            let growth = expected.samples * 67 * 3 * 6;
            let reserve = budget(
                maximum,
                &[
                    size(
                        &(candidates, &schema, &hashes, training, &restored),
                        maximum,
                    )?,
                    tuner_space,
                    tuner_space,
                    tuner_space,
                    pending_space,
                    pending_space,
                    pending_space,
                    growth,
                    growth,
                    growth,
                    scratch,
                    256,
                ],
            )?;
            let page = repository
                .comparison_input_page_reserved(reg, page_ordinal, reserved + reserve)
                .await?;
            check()?;
            size(&(reg, &page), maximum - reserve)?;
            if page.frozen.header_hash != header.content_hash()
                || page.frozen.ordinal != page_ordinal
                || page_ordinal != hashes.len()
                || page.frozen.content_hash() != expected_hash
                || page.frozen.features.len() != expected.samples
                || page.frozen.cohorts.len() != expected.samples
                || expected.first_sample != samples
            {
                return Err(conflict("comparison_model_restoration_page").into());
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
            for p in pending.values_mut().flatten() {
                check()?;
                p.accept(&rows, &header.sources)?;
                tokio::task::yield_now().await;
            }
            samples += expected.samples;
            hashes.push(page.frozen.content_hash().to_owned());
        }
        if samples - first_sample != statistics.samples() {
            return Err(conflict("comparison_model_restoration_batch_samples").into());
        }
        for p in pending.into_values().flatten() {
            check()?;
            p.finish()?;
        }
    }
    if samples != count || hashes.len() != header.plan().input_pages().len() {
        return Err(conflict("comparison_model_restoration_incomplete").into());
    }
    let mut results = BTreeMap::new();
    while let Some((b, tuner)) = tuners.pop_first() {
        check()?;
        let spaces = tuners
            .values()
            .map(|t| {
                t.as_ref()
                    .map_or(Ok(0), |t| t.retained_bytes(maximum).map_err(Into::into))
            })
            .collect::<Result<Vec<_>>>()?;
        let still_live = budget(maximum, &spaces)?;
        let current = tuner
            .as_ref()
            .map_or(Ok(0), |t| t.retained_bytes(maximum))?;
        let held = budget(
            maximum,
            &[
                size(
                    &(reg, candidates, training, &schema, &hashes, &results),
                    maximum,
                )?,
                still_live,
                still_live,
                still_live,
                current,
                current,
                current,
                rules.maximum_sample_bytes * 3,
            ],
        )?;
        let c = &candidates[&b];
        let result = match (tuner, c.result()) {
            (Some(t), ComparisonCandidateResult::Calculated { .. }) => {
                ComparisonTuningResult::Calculated {
                    selection: Box::new(t.finish()?),
                }
            }
            (None, ComparisonCandidateResult::NumericalFailure { failure }) => {
                ComparisonTuningResult::CandidateNumericalFailure {
                    failure: failure.clone(),
                }
            }
            _ => return Err(conflict("comparison_model_restoration_result").into()),
        };
        let prepared = freeze_tuning(reg, c, hashes.clone(), result, maximum, held)?;
        results.insert(b, prepared);
        check()?;
        tokio::task::yield_now().await;
    }
    size(&(reg, training, candidates, &results), maximum)?;
    Ok(results)
}
