//! Prepare both B0 controls from every original frozen page, independently of matrices.
use super::{
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_samples::size,
    comparison_work_plan::{
        ComparisonStatisticsDependency, ComparisonWorkKind, ComparisonWorkUnit,
    },
    error::{AppError, Result},
    history_inputs::capacity,
    research_pages::ResearchPageProgress,
};
use crate::domain::{
    comparison_b0::{ComparisonB0Builder, ComparisonB0Input, ComparisonB0Model},
    comparison_cohorts::ComparisonCohortInput,
    comparison_rules::ComparisonRules,
    policy::content_hash,
    research_capabilities::ResearchBaseline,
    state_inputs::conflict,
};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

const VERSION: &str = "m4-comparison-b0-preparation-v1";

/// Full frozen-input authority. Publication still requires the current model lease.
/// ```compile_fail
/// let _: dx::application::comparison_b0_preparation::PreparedComparisonB0 =
///     serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedComparisonB0 {
    version: String,
    job_id: Uuid,
    header_hash: String,
    unit: ComparisonWorkUnit,
    input_page_hashes: Vec<String>,
    model: ComparisonB0Model,
    content_hash: String,
}
impl PreparedComparisonB0 {
    pub fn model(&self) -> &ComparisonB0Model {
        &self.model
    }
    pub fn unit(&self) -> &ComparisonWorkUnit {
        &self.unit
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn validate_registration(&self, registration: &ComparisonRegistration) -> Result<()> {
        if self.job_id != registration.job_id()
            || self.header_hash != registration.header().content_hash()
            || registration.header().plan().units().get(self.unit.ordinal) != Some(&self.unit)
        {
            return Err(conflict("comparison_b0_registration").into());
        }
        Ok(())
    }
}

fn workspace(
    builder: &ComparisonB0Builder<'_>,
    next_rows: usize,
    rules: &ComparisonRules,
) -> Result<usize> {
    if next_rows > rules.batch_size {
        return Err(capacity("comparison_b0_workspace").into());
    }
    // Keep the original pool, final model and canonical-hash temporaries together.
    // Next-page identity/response copies are bounded by validated digest/decimal sizes.
    builder
        .retained_bytes(rules.maximum_frozen_bytes)?
        .checked_mul(4)
        .and_then(|n| n.checked_add(next_rows * 1024))
        .and_then(|n| n.checked_add(rules.maximum_sample_bytes * 4))
        .filter(|n| *n <= rules.maximum_frozen_bytes)
        .ok_or_else(|| capacity("comparison_b0_workspace").into())
}

pub async fn prepare_comparison_b0<R: ComparisonRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<PreparedComparisonB0> {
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
) -> Result<PreparedComparisonB0> {
    check()?;
    let header = registration.header();
    let rules = &registration.request().rules;
    let maximum = rules
        .maximum_frozen_bytes
        .checked_sub(reserved_bytes)
        .ok_or_else(|| capacity("comparison_b0_workspace"))?;
    let registration_bytes = size(registration, maximum)?;
    let unit = header
        .plan()
        .units()
        .iter()
        .find(|unit| {
            matches!(
                unit.work,
                ComparisonWorkKind::Model {
                    baseline: ResearchBaseline::B0,
                    statistics: ComparisonStatisticsDependency::NotApplicable
                }
            )
        })
        .ok_or_else(|| conflict("comparison_b0_unit"))?;
    let original = header.original();
    let mut builder = ComparisonB0Builder::new(
        &original.capabilities,
        &original.configuration.target,
        original.configuration.track,
        original.counts.registered,
        rules,
    )?;
    let mut progress = ResearchPageProgress::new(original)?;
    let mut hashes = Vec::with_capacity(header.plan().input_pages().len());
    for expected in header.plan().input_pages() {
        check()?;
        let held = size(&hashes, maximum)? + progress.retained_bytes(maximum)? + 16;
        let reserved = held
            .checked_add(workspace(&builder, expected.samples, rules)?)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity("comparison_b0_workspace"))?;
        let page = repository
            .comparison_input_page_reserved(
                registration,
                expected.ordinal,
                reserved + reserved_bytes,
            )
            .await?;
        check()?;
        // Domain batch encoding coexists with the returned frozen/original page.
        let page_bytes = size(&page, maximum)?;
        if page_bytes
            .checked_mul(2)
            .and_then(|n| n.checked_add(registration_bytes))
            .and_then(|n| n.checked_add(reserved))
            .is_none_or(|n| n > maximum)
        {
            return Err(capacity("comparison_b0_workspace").into());
        }
        if page.frozen.header_hash != header.content_hash()
            || page.frozen.ordinal != expected.ordinal
            || page.frozen.features.len() != expected.samples
        {
            return Err(conflict("comparison_b0_page").into());
        }
        progress.accept(page.original())?;
        let rows: Vec<_> = page
            .frozen
            .features
            .iter()
            .map(|feature| ComparisonB0Input {
                ordinal: feature.original.ordinal,
                row: ComparisonCohortInput {
                    context: &feature.original.context,
                    cells: &feature.cells,
                    isolation: &feature.original.isolation,
                    label: feature.original.outcome.label.as_ref(),
                },
            })
            .collect();
        builder.accept(&rows, &header.sources)?;
        hashes.push(page.frozen.content_hash().to_owned());
        check()?;
        tokio::task::yield_now().await;
    }
    progress.finish()?;
    check()?;
    if size(&(registration, &hashes), maximum)?
        .checked_add(workspace(&builder, 0, rules)?)
        .is_none_or(|n| n > maximum)
    {
        return Err(capacity("comparison_b0_workspace").into());
    }
    let mut prepared = PreparedComparisonB0 {
        version: VERSION.into(),
        job_id: registration.job_id(),
        header_hash: header.content_hash().into(),
        unit: unit.clone(),
        input_page_hashes: hashes,
        model: builder.finish()?,
        content_hash: String::new(),
    };
    if size(&prepared, maximum)?
        .checked_mul(3)
        .and_then(|n| n.checked_add(registration_bytes))
        .is_none_or(|n| n > maximum)
    {
        return Err(capacity("comparison_b0_workspace").into());
    }
    prepared.content_hash = content_hash(&prepared)?;
    prepared.validate_registration(registration)?;
    check()?;
    Ok(prepared)
}

#[cfg(test)]
#[path = "comparison_b0_preparation_tests.rs"]
mod tests;
