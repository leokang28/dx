//! One original Calibration unit from complete physical publications, under one read budget.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    validation_calibration::{ValidationCalibrationCollector, ValidationCalibrationPopulation},
    validation_calibration_restoration::{
        RestoredValidationCalibration, ValidationCalibrationPublication,
    },
    validation_dependencies::ValidationDependencySource,
    validation_input_preparation::Identity,
    validation_input_reads::ValidationInputUsage,
    validation_input_restoration::ValidationSavedInputReader,
    validation_mapping::ValidationCalibrationMap,
    validation_published_inputs::{
        RestoredValidationPublicationPrefix, ValidationInputPublicationRestoration,
        ValidationPublishedInputQuery, ValidationPublishedInputReader,
        ValidationPublishedInputRepository,
    },
    validation_registered_sources::RegistrationSourceCheck,
    validation_release_calibrations::CapturedValidationCalibration,
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_statistics_registration::{ValidationStatisticsQuery, ValidationStatisticsUsage},
    validation_work_plan::{
        ValidationStatisticsPlan, ValidationStatisticsWork, ValidationStatisticsWorkUnit,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;
const VERSION: &str = "m4-validation-calibration-preparation-v1";
const SCRATCH: usize = 128 * 1024;
#[path = "validation_calibration_completion.rs"]
mod completion;
pub(super) use completion::{CalibrationCompletion, complete_calibration};

pub struct ValidationCalibrationPreparation<'a> {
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
    ValidationPublishedInputReference as ValidationCalibrationInputReference,
    ValidationPublishedPageReference as ValidationCalibrationPageReference,
};

/// Complete fit and provenance, never an owned commit or a grant to publish user probabilities.
/// ```compile_fail
/// let _: dx::application::validation_calibration_preparation::PreparedValidationCalibration = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn alter(p: &mut dx::application::validation_calibration_preparation::PreparedValidationCalibration) { p.pages().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedValidationCalibration {
    version: &'static str,
    protocol_id: Uuid,
    source_index: usize,
    statistics_hash: String,
    plan_hash: String,
    unit_ordinal: usize,
    unit_hash: String,
    input: ValidationCalibrationInputReference,
    calibration: ValidationCalibrationPopulation,
    captured: CapturedValidationCalibration,
    content_hash: String,
    #[serde(skip)]
    usage: ValidationStatisticsUsage,
    #[serde(skip)]
    retained: usize,
}
impl PreparedValidationCalibration {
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
        self.calibration.component()
    }
    pub fn unit_ordinal(&self) -> usize {
        self.unit_ordinal
    }
    pub fn unit_hash(&self) -> &str {
        &self.unit_hash
    }
    pub fn input(&self) -> &ValidationCalibrationInputReference {
        &self.input
    }
    pub fn pages(&self) -> &[ValidationCalibrationPageReference] {
        self.input.pages()
    }
    pub fn calibration(&self) -> &ValidationCalibrationPopulation {
        &self.calibration
    }
    pub fn captured(&self) -> &CapturedValidationCalibration {
        &self.captured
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

pub async fn prepare_validation_calibration(
    store: &impl ValidationPublishedInputRepository,
    request: ValidationCalibrationPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationCalibration> {
    Ok(Box::pin(read_calibration(store, request, false, check))
        .await?
        .prepared)
}

/// Restore the actual published Calibration using the original complete source snapshot.
/// Original fitting blocks are preserved; no calibration solver is invoked on this path.
pub async fn restore_validation_calibration(
    store: &impl ValidationPublishedInputRepository,
    request: ValidationCalibrationPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<RestoredValidationCalibration> {
    let result = Box::pin(read_calibration(store, request, true, check)).await?;
    Ok(RestoredValidationCalibration {
        prepared: result.prepared,
        publication: result
            .publication
            .ok_or_else(|| conflict("validation_calibration_missing_publication"))?,
    })
}
pub(super) struct CalibrationRead {
    pub prepared: PreparedValidationCalibration,
    pub publication: Option<ValidationCalibrationPublication>,
}
async fn read_calibration(
    store: &impl ValidationPublishedInputRepository,
    request: ValidationCalibrationPreparation<'_>,
    restore_frozen: bool,
    check: RegistrationSourceCheck<'_>,
) -> Result<CalibrationRead> {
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
        return Err(conflict("validation_calibration_preparation_plan").into());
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
    let result = Box::pin(prepare(&reader, q, restore_frozen, &bounded)).await;
    // Close the original read snapshot on both success and semantic failure.
    let closed = reader.close().await;
    let mut result = result?;
    let usage = closed?;
    result.prepared.usage.source_bytes = usage.source_bytes;
    result.prepared.usage.reference_visits = usage.reference_visits;
    result.prepared.usage.validate()?;
    bounded()?;
    Ok(result)
}
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
pub(super) fn calibration_unit<'a>(
    units: &'a [ValidationStatisticsWorkUnit],
    source: usize,
    component: ValidationComponent,
    check: RegistrationSourceCheck<'_>,
) -> Result<&'a ValidationStatisticsWorkUnit> {
    let mut selected = None;
    let mut seen = std::collections::BTreeSet::new();
    for (ordinal, unit) in units.iter().enumerate() {
        check()?;
        if let ValidationStatisticsWork::Calibration {
            source_index,
            component: c,
        } = unit.work
        {
            if source_index != source {
                continue;
            }
            if unit.ordinal != ordinal || !seen.insert(c) {
                return Err(conflict("validation_calibration_original_units").into());
            }
            if c == component {
                selected = Some(unit);
            }
        }
    }
    if seen.len() != ValidationComponent::ALL.len() {
        return Err(conflict("validation_calibration_original_units").into());
    }
    selected.ok_or_else(|| conflict("validation_calibration_original_unit").into())
}

pub(super) fn verify_complete_publication(
    reader: &(impl ValidationPublishedInputReader + Sync),
    protocol_id: Uuid,
    source_index: usize,
    plan: &ValidationStatisticsPlan,
    encoding: &ValidationStatisticsEncoding,
) -> Result<()> {
    let inputs = reader.inputs();
    let parent = inputs.registration().document().parent();
    if reader.statistics().protocol_id() != protocol_id
        || inputs.source_index() != source_index
        || reader.statistics().content_hash() != encoding.content_hash()
        || plan.protocol_hash() != parent.protocol_hash()
        || plan.parent_hash() != parent.content_hash()
        || plan.retry() != &inputs.registration().document().request().retry
        || reader.publication().published_pages() != reader.saved().expected_pages()
        || reader.saved().saved_pages() != reader.saved().expected_pages()
        || reader.publication().scan_recorded_at().is_none()
    {
        return Err(conflict("validation_calibration_complete_publication").into());
    }
    Ok(())
}

async fn prepare(
    reader: &(impl ValidationPublishedInputReader + Sync),
    q: &ValidationCalibrationPreparation<'_>,
    restore_frozen: bool,
    check: RegistrationSourceCheck<'_>,
) -> Result<CalibrationRead> {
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
    verify_complete_publication(reader, q.protocol_id, q.source_index, q.plan, q.encoding)?;
    let inputs = reader.inputs();
    let unit = calibration_unit(q.plan.units(), q.source_index, q.component, &tick)?;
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
    let mut collector = ValidationCalibrationCollector::new(&source, q.component)?;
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
            return Err(conflict("validation_calibration_unpublished_page").into());
        }
        let receipt = reader
            .statistics()
            .receipts()
            .get(
                page.unit_ordinal()
                    .ok_or_else(|| conflict("validation_calibration_page_receipt"))?,
            )
            .ok_or_else(|| conflict("validation_calibration_page_receipt"))?;
        collector.accept(
            page.prepared().evaluation(),
            space(&[
                directories,
                dependencies.retained_bytes(),
                restore.retained_bytes(),
                references,
                raw.retained_bytes(),
                page.retained_bytes(),
            ])?,
            &tick,
        )?;
        pages.push(ValidationCalibrationPageReference {
            page_ordinal: ordinal,
            unit_ordinal: receipt.ordinal(),
            unit_hash: receipt.unit_hash().into(),
            content_hash: page.prepared().content_hash().into(),
            generation: page
                .generation()
                .ok_or_else(|| conflict("validation_calibration_page_clock"))?,
            recorded_at: page
                .recorded_at()
                .ok_or_else(|| conflict("validation_calibration_page_clock"))?,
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
        return Err(conflict("validation_calibration_incomplete_scan").into());
    };
    drop(raw);
    let other = space(&[
        directories,
        dependencies.retained_bytes(),
        references,
        SCRATCH,
    ])?;
    let (calibration, saved_body, publication, saved_bytes) = if restore_frozen {
        // Read only after the original pages are fully collected, so their source reservation
        // does not already include this new document. Both reads still share the original RR.
        let stored = reader
            .calibration(
                unit.ordinal,
                space(&[
                    source.retained_bytes(),
                    dependencies.retained_bytes(),
                    collector.retained_bytes(),
                    references,
                    SCRATCH,
                ])?,
            )
            .await?;
        let (body, calibration, retained) = stored.document.restore_population(
            &collector,
            scan.prepared().scan(),
            space(&[other, 1024])?,
            &tick,
        )?;
        let saved_bytes = retained - calibration.retained_bytes() + 1024;
        (
            calibration,
            Some(body),
            Some(stored.publication),
            saved_bytes,
        )
    } else {
        (
            collector.finish(scan.prepared().scan(), other, &tick)?,
            None,
            None,
            0,
        )
    };
    drop(collector);
    complete_calibration(
        reader,
        q,
        &source,
        CalibrationCompletion {
            unit,
            scan: &scan,
            pages,
            calibration,
            saved_body,
            publication,
            saved_bytes,
            other,
            references,
        },
        &tick,
    )
}

#[cfg(test)]
#[path = "validation_calibration_preparation_tests.rs"]
mod tests;
