//! Complete original detection and delay, derived only from physically published predictions.
use super::{
    comparison_model_restoration::{RestoredComparisonModels, restore_comparison_models},
    comparison_prediction_preparation::{PreparedComparisonPrediction, trigger_models},
    comparison_prediction_publication::ComparisonPredictionReadRepository,
    comparison_runs::ComparisonRegistration,
    comparison_samples::size,
    comparison_statistics_restoration::ComparisonPublication,
    comparison_work_plan::{ComparisonWorkKind, ComparisonWorkUnit},
    error::{AppError, Result},
    history_inputs::capacity,
    research_samples::ResearchSampleCounts,
};
use crate::domain::{
    comparison_delay::{ComparisonDelayBuilder, ComparisonDelayInput, ComparisonDelaySummary},
    comparison_detection::{
        ComparisonDetectionBuilder, ComparisonDetectionContext, ComparisonDetectionSample,
        ComparisonDetectionSummary,
    },
    comparison_models::comparison_model_schema,
    comparison_trigger::ComparisonTriggerPolicy,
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

/// Complete preparation; actual final publication and terminal transition are separate.
/// ```compile_fail
/// let _: dx::application::comparison_summary_preparation::PreparedComparisonSummary = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedComparisonSummary {
    version: String,
    job_id: Uuid,
    header_hash: String,
    unit: ComparisonWorkUnit,
    model_set_hash: String,
    training_publication: ComparisonPublication,
    model_publications: BTreeMap<ResearchBaseline, ComparisonPublication>,
    original_counts: ResearchSampleCounts,
    prediction_publications: Vec<ComparisonPublication>,
    detection: ComparisonDetectionSummary,
    delay: ComparisonDelaySummary,
    content_hash: String,
    // Private runtime proof retained for the actual writer, never JSON authority.
    #[serde(skip)]
    models: RestoredComparisonModels,
}
impl PreparedComparisonSummary {
    pub(crate) fn version(&self) -> &str {
        &self.version
    }
    pub(crate) fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub(crate) fn header_hash(&self) -> &str {
        &self.header_hash
    }
    pub(crate) fn training_publication(&self) -> &ComparisonPublication {
        &self.training_publication
    }
    pub(crate) fn model_publications(&self) -> &BTreeMap<ResearchBaseline, ComparisonPublication> {
        &self.model_publications
    }
    pub(crate) fn original_counts(&self) -> &ResearchSampleCounts {
        &self.original_counts
    }
    pub fn unit(&self) -> &ComparisonWorkUnit {
        &self.unit
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn detection(&self) -> &ComparisonDetectionSummary {
        &self.detection
    }
    pub fn delay(&self) -> &ComparisonDelaySummary {
        &self.delay
    }
    pub fn prediction_publications(&self) -> &[ComparisonPublication] {
        &self.prediction_publications
    }
    pub fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        size(&(self, &self.models), maximum)
    }
    pub(crate) fn models(&self) -> &RestoredComparisonModels {
        &self.models
    }
    pub(crate) fn model_set_hash(&self) -> &str {
        &self.model_set_hash
    }
    pub(crate) fn validate_registration(&self, reg: &ComparisonRegistration) -> Result<()> {
        self.models.validate_registration(reg)?;
        if self.job_id != reg.job_id()
            || self.header_hash != reg.header().content_hash()
            || reg.header().plan().units().last() != Some(&self.unit)
            || self.unit.work != ComparisonWorkKind::Summary
            || self.original_counts != reg.header().original().counts
            || self.model_set_hash != self.models.content_hash()
            || &self.training_publication != self.models.training().publication()
            || self.prediction_publications.len() != reg.header().plan().input_pages().len()
        {
            return Err(conflict("comparison_summary_registration").into());
        }
        Ok(())
    }
}
pub(crate) fn budget(maximum: usize, parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, v| {
        n.checked_add(*v)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity("comparison_summary_workspace").into())
    })
}

pub async fn prepare_comparison_summary<R: ComparisonPredictionReadRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonSummary> {
    let timeout = Duration::from_secs(reg.request().retry.unit_timeout_seconds.into());
    let deadline = Instant::now() + timeout;
    let check = || {
        check()?;
        if Instant::now() >= deadline {
            return Err(AppError::WorkTimeout);
        }
        Ok(())
    };
    tokio::time::timeout(timeout, prepare(repository, reg, reserved_bytes, &check))
        .await
        .map_err(|_| AppError::WorkTimeout)?
}

async fn published<R: ComparisonPredictionReadRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    models: &RestoredComparisonModels,
    ordinal: usize,
    expected: Option<&ComparisonPublication>,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<(PreparedComparisonPrediction, ComparisonPublication)> {
    check()?;
    let (page, actual) = repository
        .comparison_published_prediction(reg, models, ordinal, reserved, check)
        .await?;
    actual.validate_binding(reg, ordinal, page.content_hash())?;
    if expected.is_some_and(|original| original != &actual) {
        return Err(conflict("comparison_summary_prediction_publication").into());
    }
    check()?;
    Ok((page, actual))
}

async fn prepare<R: ComparisonPredictionReadRepository + Sync>(
    repository: &R,
    reg: &ComparisonRegistration,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonSummary> {
    check()?;
    let maximum = reg.request().rules.maximum_frozen_bytes;
    budget(maximum, &[reserved, size(reg, maximum)?])?;
    let unit = reg
        .header()
        .plan()
        .units()
        .last()
        .ok_or_else(|| conflict("comparison_summary_unit"))?;
    if unit.work != ComparisonWorkKind::Summary {
        return Err(conflict("comparison_summary_unit").into());
    }
    // Restore once for the whole summary, including the real first Train and seven
    // model publications when the original experiment contains zero input pages.
    let models = restore_comparison_models(repository, reg, reserved, check).await?;
    let base = budget(maximum, &[reserved, size(&(reg, &models), maximum)?])?;
    let units: Vec<_> = reg
        .header()
        .plan()
        .units()
        .iter()
        .filter(|u| matches!(u.work, ComparisonWorkKind::Prediction { .. }))
        .collect();
    if units.len() != reg.header().plan().input_pages().len() {
        return Err(conflict("comparison_summary_units").into());
    }
    let mut samples = Vec::new();
    let mut publications = Vec::new();
    for unit in &units {
        let held = budget(
            maximum,
            &[
                reserved,
                size(&(&samples, &publications, &units), maximum)?,
                4096,
            ],
        )?;
        let (page, publication) =
            published(repository, reg, &models, unit.ordinal, None, held, check).await?;
        let metadata: Vec<_> = page
            .samples()
            .iter()
            .map(|row| ComparisonDetectionSample {
                sample_id: row.triggers[0].sample_id().into(),
                trigger_at: row.triggers[0].context().trigger_at,
            })
            .collect();
        if page.first_sample() != samples.len() {
            return Err(conflict("comparison_summary_order").into());
        }
        budget(
            maximum,
            &[
                base,
                size(
                    &(
                        &samples,
                        &publications,
                        &page,
                        &metadata,
                        &publication,
                        &units,
                    ),
                    maximum,
                )?,
            ],
        )?;
        samples.extend(metadata);
        publications.push(publication);
    }
    if samples.len() != reg.header().plan().registered_samples() {
        return Err(conflict("comparison_summary_complete_samples").into());
    }
    let schema =
        comparison_model_schema(&reg.header().original().capabilities, &reg.request().rules)?;
    let policy = ComparisonTriggerPolicy::new(
        &reg.header().original().configuration.target,
        &reg.request().score_threshold,
        reg.request().outcome_event.as_ref(),
        &reg.request().rules,
    )?;
    let dates: Vec<_> = reg
        .header()
        .original()
        .capabilities
        .sources
        .iter()
        .map(|s| {
            s.as_of
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .date_naive()
        })
        .collect();
    let triggers = trigger_models(reg, &models, &schema)?;
    let scratch = reg.request().rules.maximum_sample_bytes * 8;
    let shared = size(&(&schema, &policy, &dates, &publications, &units), maximum)?;
    let mut detector = ComparisonDetectionBuilder::new_reserved(
        ComparisonDetectionContext {
            policy: &policy,
            schema: &schema,
            track: reg.header().original().configuration.track,
            samples: &samples,
            source_dates: &dates,
            rules: &reg.request().rules,
        },
        &triggers,
        budget(maximum, &[base, shared, size(&samples, maximum)?, scratch])?,
    )?;
    drop(samples);
    for (unit, expected) in units.iter().zip(&publications) {
        let held = budget(
            maximum,
            &[reserved, shared, detector.retained_bytes(maximum)?, scratch],
        )?;
        let (page, _) = published(
            repository,
            reg,
            &models,
            unit.ordinal,
            Some(expected),
            held,
            check,
        )
        .await?;
        let rows: Vec<_> = page
            .samples()
            .iter()
            .map(|s| s.triggers.as_slice())
            .collect();
        detector.accept_rows(&rows)?;
        budget(
            maximum,
            &[
                base,
                shared,
                detector.retained_bytes(maximum)?,
                size(&page, maximum)?,
                scratch,
            ],
        )?;
        check()?;
    }
    // Finishing materializes metrics, then canonical JSON and its encoding.
    let retained = detector.retained_bytes(maximum)?;
    budget(
        maximum,
        &[
            base, shared, retained, retained, retained, retained, scratch,
        ],
    )?;
    let detection = detector.finish()?;
    let mut delay = ComparisonDelayBuilder::new(&detection);
    let shared = budget(maximum, &[shared, size(&detection, maximum)?])?;
    for (unit, expected) in units.iter().zip(&publications) {
        // The old episode subset can be cloned atomically while accepting a page.
        let retained = delay.workspace_bytes(maximum)?;
        let held = budget(maximum, &[reserved, shared, retained, retained, scratch])?;
        let (page, _) = published(
            repository,
            reg,
            &models,
            unit.ordinal,
            Some(expected),
            held,
            check,
        )
        .await?;
        let inputs: Vec<_> = page
            .samples()
            .iter()
            .map(|s| ComparisonDelayInput {
                episode_id: &s.episode_id,
                snapshot_id: &s.snapshot_id,
                rows: &s.triggers,
            })
            .collect();
        delay.accept(&inputs)?;
        budget(
            maximum,
            &[
                base,
                shared,
                delay.workspace_bytes(maximum)?,
                size(&page, maximum)?,
                scratch,
            ],
        )?;
        check()?;
    }
    let retained = delay.workspace_bytes(maximum)?;
    budget(
        maximum,
        &[
            base, shared, retained, retained, retained, retained, scratch,
        ],
    )?;
    let delay = delay.finish()?;
    let mut result = PreparedComparisonSummary {
        version: "m4-comparison-summary-preparation-v1".into(),
        job_id: reg.job_id(),
        header_hash: reg.header().content_hash().into(),
        unit: unit.clone(),
        model_set_hash: models.content_hash().into(),
        training_publication: models.training().publication().clone(),
        model_publications: models
            .models()
            .iter()
            .map(|(b, m)| (*b, m.publication().clone()))
            .collect(),
        original_counts: reg.header().original().counts.clone(),
        prediction_publications: publications,
        detection,
        delay,
        content_hash: String::new(),
        models,
    };
    budget(
        maximum,
        &[
            base,
            size(&(&result, &schema, &policy, &dates, &units), maximum)?,
        ],
    )?;
    let output_bytes = size(&result, maximum)?;
    budget(
        maximum,
        &[
            base,
            size(&(&schema, &policy, &dates, &units), maximum)?,
            output_bytes,
            output_bytes,
            output_bytes,
            256,
        ],
    )?;
    result.content_hash = content_hash(&result)?;
    budget(
        maximum,
        &[
            base,
            size(&(&result, &schema, &policy, &dates, &units), maximum)?,
        ],
    )?;
    check()?;
    Ok(result)
}
