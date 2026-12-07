//! Full frozen-input preparation before any bounded sufficient-statistics unit.
use super::{
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_samples::size,
    error::{AppError, Result},
    research_pages::ResearchPageProgress,
};
use crate::domain::{
    comparison_cohorts::ComparisonCohortInput,
    comparison_models::{ComparisonModelSchema, comparison_model_schema},
    comparison_rules::ComparisonRules,
    comparison_scaling::{ComparisonScaler, ComparisonScalingBuilder, ComparisonScalingInput},
    error::DomainError,
    policy::content_hash,
    research_capabilities::ResearchBaseline,
    research_request::ResearchTrack,
    state_inputs::conflict,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use uuid::Uuid;

const VERSION: &str = "m4-comparison-training-context-v1";

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ComparisonTrainingScale {
    Calculated { scaler: ComparisonScaler },
    NumericalFailure { error: DomainError },
}

/// Complete original input authority, separate from model fitting and publication.
/// ```compile_fail
/// let _: dx::application::comparison_training::ComparisonTraining =
///     serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ComparisonTraining {
    version: String,
    job_id: Uuid,
    header_hash: String,
    schema_hash: String,
    track: ResearchTrack,
    registered_samples: usize,
    input_page_hashes: Vec<String>,
    scales: BTreeMap<ResearchBaseline, ComparisonTrainingScale>,
    content_hash: String,
}
impl ComparisonTraining {
    pub fn scales(&self) -> &BTreeMap<ResearchBaseline, ComparisonTrainingScale> {
        &self.scales
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn validate_registration(&self, registration: &ComparisonRegistration) -> Result<()> {
        if self.job_id != registration.job_id()
            || self.header_hash != registration.header().content_hash()
        {
            return Err(conflict("comparison_training_registration").into());
        }
        Ok(())
    }
}

struct ScaleSet<'a> {
    builders: BTreeMap<ResearchBaseline, ComparisonScalingBuilder<'a>>,
    schema: &'a ComparisonModelSchema,
    rules: &'a ComparisonRules,
}
impl<'a> ScaleSet<'a> {
    fn new(
        schema: &'a ComparisonModelSchema,
        track: ResearchTrack,
        count: usize,
        rules: &'a ComparisonRules,
    ) -> Result<Self> {
        let builders = ResearchBaseline::ALL[1..]
            .iter()
            .map(|&b| {
                Ok((
                    b,
                    ComparisonScalingBuilder::new(schema, track, b, count, rules)?,
                ))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            builders,
            schema,
            rules,
        })
    }
    fn workspace(&self, next_rows: usize) -> Result<usize> {
        let maximum = self.rules.maximum_frozen_bytes;
        if next_rows > self.rules.batch_size {
            return Err(capacity());
        }
        let mut bytes = self.rules.maximum_sample_bytes;
        for (baseline, builder) in &self.builders {
            // Two copies cover local transactional state and final serialization.
            // IDs are verified 64-character digests; one comma adds the 67th byte.
            // A column reserves all decimal strings, key and temporary bounds.
            bytes = bytes
                .checked_add(builder.retained_bytes(maximum)? * 2)
                .and_then(|n| n.checked_add(next_rows * 67 * 2))
                .and_then(|n| n.checked_add(self.schema.model(*baseline).columns().len() * 1024))
                .filter(|n| *n <= maximum)
                .ok_or_else(capacity)?;
        }
        Ok(bytes)
    }
    fn finish(self) -> Result<BTreeMap<ResearchBaseline, ComparisonTrainingScale>> {
        self.builders
            .into_iter()
            .map(|(baseline, builder)| {
                let scale = match builder.finish() {
                    Ok(scaler) => ComparisonTrainingScale::Calculated { scaler },
                    Err(error) if error.code == "numerical_failure" => {
                        ComparisonTrainingScale::NumericalFailure { error }
                    }
                    Err(error) => return Err(error.into()),
                };
                Ok((baseline, scale))
            })
            .collect()
    }
}
fn capacity() -> AppError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_training_workspace",
        "training preparation exceeds registered shared workspace",
    )
    .into()
}

/// No writes, no filtered-page alternative, and no external source lookup. All
/// future statistics units reuse the same original full-Train parameter identity.
pub async fn prepare_comparison_training<R: ComparisonRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ComparisonTraining> {
    prepare_comparison_training_reserved(repository, registration, 0, check).await
}

/// Reserve caller-owned model state throughout input reads and final encoding.
pub async fn prepare_comparison_training_reserved<R: ComparisonRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ComparisonTraining> {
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
        prepare(repository, registration, reserved_bytes, &check),
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
}

async fn prepare<R: ComparisonRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ComparisonTraining> {
    check()?;
    let header = registration.header();
    let rules = &registration.request().rules;
    let maximum = rules
        .maximum_frozen_bytes
        .checked_sub(reserved_bytes)
        .ok_or_else(capacity)?;
    size(registration, maximum)?;
    let original = header.original();
    let schema = comparison_model_schema(&original.capabilities, rules)?;
    let mut set = ScaleSet::new(
        &schema,
        original.configuration.track,
        original.counts.registered,
        rules,
    )?;
    let mut progress = ResearchPageProgress::new(original)?;
    let mut hashes = Vec::with_capacity(header.plan().input_pages().len());
    for expected in header.plan().input_pages() {
        check()?;
        let held = size(&(&schema, &hashes), maximum)? + progress.retained_bytes(maximum)? + 16;
        let reserved = held
            .checked_add(set.workspace(expected.samples)?)
            .filter(|n| *n <= maximum)
            .ok_or_else(capacity)?;
        let page = repository
            .comparison_input_page_reserved(
                registration,
                expected.ordinal,
                reserved + reserved_bytes,
            )
            .await?;
        check()?;
        size(
            &(registration, &page),
            maximum.checked_sub(reserved).ok_or_else(capacity)?,
        )?;
        // The repository's privately constructed page already verified every
        // numeric row and original root. Rebind that authority to this scan.
        if page.frozen.header_hash != header.content_hash()
            || page.frozen.ordinal != expected.ordinal
            || page.frozen.features.len() != expected.samples
        {
            return Err(conflict("comparison_training_page").into());
        }
        progress.accept(page.original())?;
        let rows: Vec<_> = page
            .frozen
            .features
            .iter()
            .map(|f| ComparisonScalingInput {
                ordinal: f.original.ordinal,
                row: ComparisonCohortInput {
                    context: &f.original.context,
                    cells: &f.cells,
                    isolation: &f.original.isolation,
                    label: f.original.outcome.label.as_ref(),
                },
            })
            .collect();
        for builder in set.builders.values_mut() {
            check()?;
            builder.accept(&rows, &header.sources)?;
            tokio::task::yield_now().await;
        }
        hashes.push(page.frozen.content_hash().to_owned());
    }
    progress.finish()?;
    check()?;
    let held = size(&(registration, &schema, &hashes), maximum)?;
    if held
        .checked_add(set.workspace(0)?)
        .is_none_or(|n| n > maximum)
    {
        return Err(capacity());
    }
    let mut result = ComparisonTraining {
        version: VERSION.into(),
        job_id: registration.job_id(),
        header_hash: header.content_hash().into(),
        schema_hash: schema.content_hash().into(),
        track: original.configuration.track,
        registered_samples: original.counts.registered,
        input_page_hashes: hashes,
        scales: set.finish()?,
        content_hash: String::new(),
    };
    // The complete result, canonical JSON value and encoded hash bytes coexist.
    let bytes = size(&result, maximum)?;
    let context_bytes = size(&(registration, &schema), maximum)?;
    if bytes
        .checked_mul(3)
        .and_then(|n| n.checked_add(context_bytes))
        .is_none_or(|n| n > maximum)
    {
        return Err(capacity());
    }
    result.content_hash = content_hash(&result)?;
    size(&(registration, &schema, &result), maximum)?;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "comparison_training_tests.rs"]
mod tests;
