//! One original raw-diagnostics unit from complete physical publications, under one read budget.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    validation_dependencies::ValidationDependencySource,
    validation_input_preparation::Identity,
    validation_input_reads::ValidationInputUsage,
    validation_input_restoration::ValidationSavedInputReader,
    validation_published_inputs::{
        RestoredValidationPublicationPrefix, ValidationInputPublicationRestoration,
        ValidationPublishedInputQuery, ValidationPublishedInputReader,
        ValidationPublishedInputRepository,
    },
    validation_registered_sources::RegistrationSourceCheck,
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_statistics_registration::{ValidationStatisticsQuery, ValidationStatisticsUsage},
    validation_work_plan::{
        ValidationStatisticsPlan, ValidationStatisticsWork, ValidationStatisticsWorkUnit,
    },
};
use crate::domain::{
    comparison_trigger::ComparisonTriggerPolicy, policy::content_hash, state_inputs::conflict,
    validation_rules::ValidationRules, validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;
const VERSION: &str = "m4-validation-raw-preparation-v1";
const SCRATCH: usize = 128 * 1024;

pub struct ValidationRawDiagnosticsPreparation<'a> {
    pub protocol_id: Uuid,
    pub source_index: usize,
    pub component: ValidationComponent,
    pub plan: &'a ValidationStatisticsPlan,
    pub encoding: &'a ValidationStatisticsEncoding,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live objects, excluding the plan, encoding and this operation's reader.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}
use super::validation_source_preparation::preparation_usage_floor;
pub use super::validation_source_preparation::{
    ValidationPublishedInputReference as ValidationRawInputReference,
    ValidationPublishedPageReference as ValidationRawPageReference,
};
#[path = "validation_raw_state.rs"]
mod state;
use state::RawState;
pub use state::{ValidationRawDiagnosticsPopulation, ValidationRawPurposeDiagnostics};

/// Complete original scores and counts, never an owned commit or independent Test qualification.
/// ```compile_fail
/// let _: dx::application::validation_raw_diagnostics::PreparedValidationRawDiagnostics = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn alter(p: &mut dx::application::validation_raw_diagnostics::PreparedValidationRawDiagnostics) { p.pages().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedValidationRawDiagnostics {
    version: &'static str,
    protocol_id: Uuid,
    source_index: usize,
    statistics_hash: String,
    plan_hash: String,
    unit_ordinal: usize,
    unit_hash: String,
    input: ValidationRawInputReference,
    diagnostics: ValidationRawDiagnosticsPopulation,
    content_hash: String,
    #[serde(skip)]
    usage: ValidationStatisticsUsage,
    #[serde(skip)]
    retained: usize,
}
impl PreparedValidationRawDiagnostics {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn statistics_hash(&self) -> &str {
        &self.statistics_hash
    }
    pub fn plan_hash(&self) -> &str {
        &self.plan_hash
    }
    pub fn component(&self) -> ValidationComponent {
        self.diagnostics.component()
    }
    pub fn unit_ordinal(&self) -> usize {
        self.unit_ordinal
    }
    pub fn unit_hash(&self) -> &str {
        &self.unit_hash
    }
    pub fn input(&self) -> &ValidationRawInputReference {
        &self.input
    }
    pub fn pages(&self) -> &[ValidationRawPageReference] {
        self.input.pages()
    }
    pub fn diagnostics(&self) -> &ValidationRawDiagnosticsPopulation {
        &self.diagnostics
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
}

pub async fn prepare_validation_raw_diagnostics(
    store: &impl ValidationPublishedInputRepository,
    request: ValidationRawDiagnosticsPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationRawDiagnostics> {
    check()?;
    let q = &request;
    q.previous_usage.validate()?;
    if !(1..=300).contains(&q.timeout_seconds)
        || q.plan.content_hash() != q.encoding.plan_hash()
        || q.plan.protocol_hash() != q.encoding.protocol_hash()
        || q.plan.parent_hash() != q.encoding.parent_hash()
        || q.previous_usage.reference_visits
            < q.encoding.reference_visits().max(q.plan.reference_visits())
    {
        return Err(conflict("validation_raw_preparation_plan").into());
    }
    let deadline = Instant::now()
        + Duration::from_secs(
            q.timeout_seconds
                .min(q.plan.retry().unit_timeout_seconds)
                .into(),
        );
    let bounded = || {
        check()?;
        if Instant::now() >= deadline {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    let reserved = space(&[q.reserved_bytes, q.plan.retained_bytes(), SCRATCH])?;
    let reader = store
        .published_validation_inputs(
            ValidationPublishedInputQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: q.protocol_id,
                    expected: q.encoding,
                    reserved_bytes: reserved,
                    previous_source_bytes: q.previous_usage.source_bytes,
                    previous_visits: q.previous_usage.reference_visits,
                    timeout_seconds: q.timeout_seconds.min(q.plan.retry().unit_timeout_seconds),
                },
                source_index: q.source_index,
            },
            &bounded,
        )
        .await?;
    let result = Box::pin(prepare(&reader, q, &bounded)).await;
    // Close the original read snapshot on both success and semantic failure.
    let closed = reader.close().await;
    let mut result = result?;
    let usage = closed?;
    result.usage.source_bytes = usage.source_bytes;
    result.usage.reference_visits = usage.reference_visits;
    result.usage.validate()?;
    bounded()?;
    Ok(result)
}
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn raw_unit<'a>(
    units: &'a [ValidationStatisticsWorkUnit],
    source: usize,
    component: ValidationComponent,
    check: RegistrationSourceCheck<'_>,
) -> Result<&'a ValidationStatisticsWorkUnit> {
    let mut selected = None;
    let mut seen = std::collections::BTreeSet::new();
    for (ordinal, unit) in units.iter().enumerate() {
        check()?;
        if let ValidationStatisticsWork::SourceRawDiagnostics {
            source_index,
            component: c,
        } = unit.work
        {
            if source_index != source {
                continue;
            }
            if unit.ordinal != ordinal
                || !seen.insert(c)
                || !units.get(ordinal + 1).is_some_and(|next| {
                    next.ordinal == ordinal + 1
                        && matches!(next.work, ValidationStatisticsWork::Calibration {
                            source_index: next_source, component: next_component
                        } if next_source == source && next_component == c)
                })
            {
                return Err(conflict("validation_raw_original_units").into());
            }
            if c == component {
                selected = Some(unit);
            }
        }
    }
    if seen.len() != ValidationComponent::ALL.len() {
        return Err(conflict("validation_raw_original_units").into());
    }
    selected.ok_or_else(|| conflict("validation_raw_original_unit").into())
}

async fn prepare(
    reader: &(impl ValidationPublishedInputReader + Sync),
    q: &ValidationRawDiagnosticsPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationRawDiagnostics> {
    let original = reader.usage()?;
    reader.account_preparation(preparation_usage_floor(
        q.previous_usage,
        reader.statistics().durable_usage(),
        original,
    )?)?;
    let tick = || {
        check()?;
        reader.account_preparation(ValidationInputUsage {
            source_bytes: 0,
            reference_visits: 1,
        })
    };
    tick()?;
    let inputs = reader.inputs();
    let parent = inputs.registration().document().parent();
    if reader.statistics().protocol_id() != q.protocol_id
        || inputs.source_index() != q.source_index
        || reader.statistics().content_hash() != q.encoding.content_hash()
        || q.plan.protocol_hash() != parent.protocol_hash()
        || q.plan.parent_hash() != parent.content_hash()
        || q.plan.retry() != &inputs.registration().document().request().retry
        || reader.publication().published_pages() != reader.saved().expected_pages()
        || reader.saved().saved_pages() != reader.saved().expected_pages()
        || reader.publication().scan_recorded_at().is_none()
    {
        return Err(conflict("validation_raw_complete_publication").into());
    }
    let unit = raw_unit(q.plan.units(), q.source_index, q.component, &tick)?;
    let external = space(&[
        q.reserved_bytes,
        q.plan.retained_bytes(),
        q.encoding.retained_bytes(),
        SCRATCH,
    ])?;
    let directories = space(&[
        reader.statistics().retained_bytes(),
        reader.saved().retained_bytes(),
        reader.publication().retained_bytes(),
    ])?;
    let references = space(&[reader.saved().expected_pages() * 512, SCRATCH])?;
    let source = inputs.source(external, &tick)?;
    let dependencies = ValidationDependencySource::bind(
        &source,
        inputs.original().research(),
        space(&[directories, references])?,
        &tick,
    )?;
    let mut restore = ValidationInputPublicationRestoration::new(
        inputs,
        reader.saved(),
        reader.publication(),
        &source,
        &dependencies,
        references,
        &tick,
    )?;
    space(&[
        source.reserved,
        source.retained,
        directories,
        dependencies.retained_bytes(),
        restore.retained_bytes(),
        references,
        SCRATCH * 2,
    ])?;
    let view = source.view();
    let policy = ComparisonTriggerPolicy::new(
        &view.original.configuration.target,
        &view.configuration.score_threshold,
        view.configuration.outcome_event.as_ref(),
        &view.configuration.rules,
    )?;
    let mut collector = RawState::new(
        source.content_hash(),
        policy,
        view.original.configuration.track,
        q.component,
        view.original.counts.registered,
        &source.rules,
    )?;
    let mut pages = Vec::with_capacity(reader.saved().expected_pages());
    for ordinal in 0..reader.saved().expected_pages() {
        tick()?;
        let held = space(&[
            source.retained_bytes(),
            dependencies.retained_bytes(),
            restore.retained_bytes(),
            collector.retained_bytes(),
            references,
        ])?;
        let raw = reader.page(ordinal, held).await?;
        let page = restore.accept(
            &raw,
            space(&[collector.retained_bytes(), references])?,
            &tick,
        )?;
        if !page.published() {
            return Err(conflict("validation_raw_unpublished_page").into());
        }
        let receipt = reader
            .statistics()
            .receipts()
            .get(
                page.unit_ordinal()
                    .ok_or_else(|| conflict("validation_raw_page_receipt"))?,
            )
            .ok_or_else(|| conflict("validation_raw_page_receipt"))?;
        collector = collector.accept(
            page.prepared().evaluation().rows(),
            page.prepared().evaluation().content_hash(),
            space(&[
                source.reserved,
                source.retained,
                directories,
                dependencies.retained_bytes(),
                restore.retained_bytes(),
                references,
                raw.retained_bytes(),
                page.retained_bytes(),
            ])?,
            &tick,
        )?;
        pages.push(ValidationRawPageReference {
            page_ordinal: ordinal,
            unit_ordinal: receipt.ordinal(),
            unit_hash: receipt.unit_hash().into(),
            content_hash: page.prepared().content_hash().into(),
            generation: page
                .generation()
                .ok_or_else(|| conflict("validation_raw_page_clock"))?,
            recorded_at: page
                .recorded_at()
                .ok_or_else(|| conflict("validation_raw_page_clock"))?,
        });
    }
    let raw = reader
        .scan(space(&[
            source.retained_bytes(),
            dependencies.retained_bytes(),
            restore.retained_bytes(),
            collector.retained_bytes(),
            references,
        ])?)
        .await?;
    let restored = restore.finish(
        raw.as_ref(),
        space(&[collector.retained_bytes(), references])?,
        &tick,
    )?;
    let RestoredValidationPublicationPrefix::Complete(scan) = restored else {
        return Err(conflict("validation_raw_incomplete_scan").into());
    };
    drop(raw);
    let other = space(&[
        directories,
        dependencies.retained_bytes(),
        references,
        SCRATCH,
    ])?;
    let held = space(&[source.reserved, source.retained, other])?;
    if scan.prepared().scan().original_counts() != &source.view().original.counts {
        return Err(conflict("validation_raw_original_counts").into());
    }
    let diagnostics = collector.finish(scan.prepared().scan(), held, &tick)?;
    let input = ValidationRawInputReference {
        identity: Identity::from_inputs(inputs)?,
        comparison: inputs.original().origin().view().context.clone(),
        source_recorded_at: reader
            .publication()
            .source_recorded_at()
            .ok_or_else(|| conflict("validation_raw_source_publication"))?,
        pages,
        scan_hash: scan.prepared().content_hash().into(),
        scan_generation: scan.generation(),
        scan_recorded_at: scan.recorded_at(),
    };
    let input_bytes = size(&input, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[
        held,
        diagnostics.retained_bytes(),
        input_bytes,
        input_bytes,
        SCRATCH,
    ])?;
    let root = content_hash(&(
        VERSION,
        q.protocol_id,
        q.source_index,
        q.encoding.content_hash(),
        q.plan.content_hash(),
        unit.ordinal,
        &unit.content_hash,
        &input,
        diagnostics.content_hash(),
    ))?;
    let retained = space(&[diagnostics.retained_bytes(), references])?;
    space(&[held, retained, SCRATCH])?;
    tick()?;
    let usage = reader.usage()?;
    let result = PreparedValidationRawDiagnostics {
        version: VERSION,
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        statistics_hash: q.encoding.content_hash().into(),
        plan_hash: q.plan.content_hash().into(),
        unit_ordinal: unit.ordinal,
        unit_hash: unit.content_hash.clone(),
        input,
        diagnostics,
        content_hash: root,
        // Nested original algorithms enforce the fixed workspace ceiling; retain that conservative bound.
        usage: ValidationStatisticsUsage {
            source_bytes: usage.source_bytes,
            reference_visits: usage.reference_visits,
            workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
        },
        retained,
    };
    let encoded = size(&result, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[held, result.retained_bytes(), encoded, SCRATCH])?;
    tick()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_raw_preparation_tests.rs"]
mod tests;
