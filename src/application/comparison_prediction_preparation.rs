//! One original prediction page, using the complete physically verified model set.
use super::{
    comparison_detection::ComparisonBoundTriggerSample,
    comparison_detection_models::input,
    comparison_linear_preparation::ComparisonCandidateResult,
    comparison_model::ComparisonModelInput,
    comparison_model_restoration::RestoredComparisonModels,
    comparison_runs::{ComparisonInputPage, ComparisonRegistration, ComparisonRepository},
    comparison_samples::size,
    comparison_statistics_restoration::ComparisonPublication,
    comparison_tuning_preparation::ComparisonTuningResult,
    comparison_work_plan::{ComparisonWorkKind, ComparisonWorkUnit},
    error::{AppError, Result},
    history_inputs::capacity,
};
use crate::domain::{
    comparison_models::{ComparisonModelSchema, comparison_model_schema},
    comparison_trigger::{
        ComparisonTriggerFailure, ComparisonTriggerModel, ComparisonTriggerPolicy, evaluate_trigger,
    },
    policy::content_hash,
    research_capabilities::ResearchBaseline,
    state_inputs::conflict,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use uuid::Uuid;

/// Complete computed page; actual publication and checkpoint advancement are separate.
/// ```compile_fail
/// let _: dx::application::comparison_prediction_preparation::PreparedComparisonPrediction = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedComparisonPrediction {
    version: String,
    job_id: Uuid,
    header_hash: String,
    model_set_hash: String,
    unit: ComparisonWorkUnit,
    input_page_hash: String,
    original_page_hash: String,
    first_sample: usize,
    registered_samples: usize,
    schema_hash: String,
    policy: ComparisonTriggerPolicy,
    model_publications: BTreeMap<ResearchBaseline, ComparisonPublication>,
    samples: Vec<ComparisonBoundTriggerSample>,
    content_hash: String,
}
impl PreparedComparisonPrediction {
    pub(crate) fn version(&self) -> &str {
        &self.version
    }
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn header_hash(&self) -> &str {
        &self.header_hash
    }
    pub fn original_page_hash(&self) -> &str {
        &self.original_page_hash
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn schema_hash(&self) -> &str {
        &self.schema_hash
    }
    pub fn policy(&self) -> &ComparisonTriggerPolicy {
        &self.policy
    }
    pub fn unit(&self) -> &ComparisonWorkUnit {
        &self.unit
    }
    pub fn samples(&self) -> &[ComparisonBoundTriggerSample] {
        &self.samples
    }
    pub fn input_page_hash(&self) -> &str {
        &self.input_page_hash
    }
    pub fn model_set_hash(&self) -> &str {
        &self.model_set_hash
    }
    pub fn first_sample(&self) -> usize {
        self.first_sample
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn model_publications(&self) -> &BTreeMap<ResearchBaseline, ComparisonPublication> {
        &self.model_publications
    }
    pub fn validate_context(
        &self,
        reg: &ComparisonRegistration,
        models: &RestoredComparisonModels,
    ) -> Result<()> {
        models.validate_registration(reg)?;
        let ComparisonWorkKind::Prediction {
            input_page,
            models: baselines,
        } = self.unit.work
        else {
            return Err(conflict("comparison_prediction_unit").into());
        };
        let header = reg.header();
        let expected = header
            .plan()
            .input_pages()
            .get(input_page)
            .ok_or_else(|| conflict("comparison_prediction_page"))?;
        if self.job_id != reg.job_id()
            || self.header_hash != header.content_hash()
            || self.model_set_hash != models.content_hash()
            || header.plan().units().get(self.unit.ordinal) != Some(&self.unit)
            || baselines != ResearchBaseline::ALL
            || self.registered_samples != header.plan().registered_samples()
            || self.first_sample != expected.first_sample
            || self.samples.len() != expected.samples
            || self.original_page_hash != header.original().batches[input_page].plan.content_hash
            || self.model_publications.len() != ResearchBaseline::ALL.len()
            || models
                .models()
                .iter()
                .any(|(b, m)| self.model_publications.get(b) != Some(m.publication()))
        {
            return Err(conflict("comparison_prediction_context").into());
        }
        Ok(())
    }
}

pub(super) fn trigger_models<'a>(
    reg: &'a ComparisonRegistration,
    models: &'a RestoredComparisonModels,
    schema: &'a ComparisonModelSchema,
) -> Result<Vec<ComparisonTriggerModel<'a>>> {
    let original = reg.header().original();
    ResearchBaseline::ALL
        .into_iter()
        .map(|baseline| {
            let model = models
                .models()
                .get(&baseline)
                .ok_or_else(|| conflict("comparison_prediction_models"))?;
            Ok(match model.model() {
                ComparisonModelInput::B0 { prepared } => {
                    ComparisonTriggerModel::B0(prepared.model())
                }
                ComparisonModelInput::Linear { candidates, tuning } => {
                    match (candidates.result(), tuning.result()) {
                        (
                            ComparisonCandidateResult::Calculated {
                                candidates: model, ..
                            },
                            ComparisonTuningResult::Calculated { selection },
                        ) => ComparisonTriggerModel::Linear { model, selection },
                        (
                            ComparisonCandidateResult::NumericalFailure { failure },
                            ComparisonTuningResult::CandidateNumericalFailure { failure: selected },
                        ) if failure == selected => {
                            ComparisonTriggerModel::PreparationFailure(ComparisonTriggerFailure {
                                target: &original.configuration.target,
                                baseline,
                                track: original.configuration.track,
                                registered_samples: header_count(reg),
                                schema_hash: schema.content_hash(),
                                model_hash: candidates.content_hash(),
                                tuning_hash: tuning.content_hash(),
                                failure,
                            })
                        }
                        _ => return Err(conflict("comparison_prediction_failure").into()),
                    }
                }
            })
        })
        .collect()
}
fn header_count(reg: &ComparisonRegistration) -> usize {
    reg.header().plan().registered_samples()
}
fn budget(maximum: usize, parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, v| {
        n.checked_add(*v)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity("comparison_prediction_workspace").into())
    })
}

pub async fn prepare_comparison_prediction<R: ComparisonRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    models: &RestoredComparisonModels,
    unit_ordinal: usize,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonPrediction> {
    let timeout = Duration::from_secs(reg.request().retry.unit_timeout_seconds.into());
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
            reg,
            models,
            unit_ordinal,
            reserved_bytes,
            &check,
            false,
        ),
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
    .map(|(prediction, _)| prediction)
}

/// Keep the actual page for a caller that will verify publication in the same snapshot.
/// The original prediction timeout and the caller's deadline both apply. Retained
/// input is included in the space needed for final canonical encoding.
pub(crate) async fn prepare_comparison_prediction_with_input<R: ComparisonRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    models: &RestoredComparisonModels,
    ordinal: usize,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<(
    PreparedComparisonPrediction,
    Option<Box<ComparisonInputPage>>,
)> {
    let timeout = Duration::from_secs(reg.request().retry.unit_timeout_seconds.into());
    let deadline = Instant::now() + timeout;
    let bounded = || {
        check()?;
        if Instant::now() >= deadline {
            return Err(AppError::WorkTimeout);
        }
        Ok(())
    };
    tokio::time::timeout(
        timeout,
        prepare(repository, reg, models, ordinal, reserved, &bounded, true),
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
}
async fn prepare<R: ComparisonRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    models: &RestoredComparisonModels,
    ordinal: usize,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
    keep_input: bool,
) -> Result<(
    PreparedComparisonPrediction,
    Option<Box<ComparisonInputPage>>,
)> {
    check()?;
    let header = reg.header();
    let rules = &reg.request().rules;
    let maximum = rules
        .maximum_frozen_bytes
        .checked_sub(reserved)
        .ok_or_else(|| capacity("comparison_prediction_workspace"))?;
    size(&(reg, models), maximum)?;
    models.validate_registration(reg)?;
    let unit = header
        .plan()
        .units()
        .get(ordinal)
        .ok_or_else(|| conflict("comparison_prediction_unit"))?;
    let ComparisonWorkKind::Prediction {
        input_page,
        models: baselines,
    } = unit.work
    else {
        return Err(conflict("comparison_prediction_unit").into());
    };
    if baselines != ResearchBaseline::ALL {
        return Err(conflict("comparison_prediction_models").into());
    }
    let expected = &header.plan().input_pages()[input_page];
    let schema = comparison_model_schema(&header.original().capabilities, rules)?;
    let policy = ComparisonTriggerPolicy::new(
        &header.original().configuration.target,
        &reg.request().score_threshold,
        reg.request().outcome_event.as_ref(),
        rules,
    )?;
    let triggers = trigger_models(reg, models, &schema)?;
    let mut result = PreparedComparisonPrediction {
        version: "m4-comparison-prediction-preparation-v1".into(),
        job_id: reg.job_id(),
        header_hash: header.content_hash().into(),
        model_set_hash: models.content_hash().into(),
        unit: unit.clone(),
        input_page_hash: String::new(),
        original_page_hash: header.original().batches[input_page]
            .plan
            .content_hash
            .clone(),
        first_sample: expected.first_sample,
        registered_samples: header_count(reg),
        schema_hash: schema.content_hash().into(),
        policy,
        model_publications: models
            .models()
            .iter()
            .map(|(b, m)| (*b, m.publication().clone()))
            .collect(),
        samples: Vec::with_capacity(expected.samples),
        content_hash: String::new(),
    };
    // Per-model canonical validation and per-row cohort/score intermediates coexist.
    let largest_model = models
        .models()
        .values()
        .map(|m| size(&m.model(), maximum))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .max()
        .unwrap_or(0);
    let scratch = budget(
        maximum,
        &[largest_model, largest_model, rules.maximum_sample_bytes * 8],
    )?;
    let held = budget(
        maximum,
        &[size(&(models, &schema, &result), maximum)?, scratch, 512],
    )?;
    let page = repository
        .comparison_input_page_reserved(
            reg,
            input_page,
            budget(rules.maximum_frozen_bytes, &[reserved, held])?,
        )
        .await?;
    check()?;
    let base = budget(maximum, &[held, size(&(reg, &page), maximum)?])?;
    if page.frozen.header_hash != header.content_hash()
        || page.frozen.ordinal != input_page
        || page.original.batch.ordinal != input_page
        || page.original.batch.content_hash != result.original_page_hash
        || page.frozen.original_page_hash != result.original_page_hash
        || page.frozen.features.len() != expected.samples
        || page.frozen.cohorts.len() != expected.samples
    {
        return Err(conflict("comparison_prediction_page").into());
    }
    result.input_page_hash = page.frozen.content_hash().into();
    let mut output_bytes = 0usize;
    for (offset, (feature, cohort)) in page
        .frozen
        .features
        .iter()
        .zip(&page.frozen.cohorts)
        .enumerate()
    {
        check()?;
        if feature.original.ordinal != expected.first_sample + offset
            || cohort.ordinal != feature.original.ordinal
            || cohort.feature_row_hash != feature.content_hash
            || cohort.original_sample_hash != feature.original.original_sample_hash
        {
            return Err(conflict("comparison_prediction_sample").into());
        }
        let mut rows = Vec::with_capacity(triggers.len());
        for &model in &triggers {
            check()?;
            let row = evaluate_trigger(
                &result.policy,
                model,
                &schema,
                input(feature),
                &header.sources,
                rules,
            )?;
            if cohort.selection.models.get(&row.baseline()) != Some(row.cohort()) {
                return Err(conflict("comparison_prediction_cohort").into());
            }
            rows.push(row);
            tokio::task::yield_now().await;
        }
        let row = ComparisonBoundTriggerSample {
            ordinal: feature.original.ordinal,
            original_sample_hash: feature.original.original_sample_hash.clone(),
            feature_row_hash: feature.content_hash.clone(),
            snapshot_id: feature.original.snapshot_id.clone(),
            episode_id: feature.original.episode_id.clone(),
            triggers: rows,
        };
        output_bytes = budget(
            rules.maximum_batch_bytes,
            &[output_bytes, size(&row, rules.maximum_sample_bytes)?, 1],
        )?;
        budget(maximum, &[base, output_bytes])?;
        result.samples.push(row);
    }
    let input = keep_input.then(|| Box::new(page));
    let input_bytes = input.as_ref().map_or(Ok(0), |page| size(page, maximum))?;
    let bytes = size(&result, rules.maximum_batch_bytes)?;
    budget(
        maximum,
        &[
            size(&(reg, models, &schema), maximum)?,
            bytes,
            bytes,
            bytes,
            256,
            input_bytes,
        ],
    )?;
    result.content_hash = content_hash(&result)?;
    result.validate_context(reg, models)?;
    check()?;
    Ok((result, input))
}
