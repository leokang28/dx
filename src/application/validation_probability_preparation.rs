//! Actual complete source probabilities from frozen calibrations in the original read snapshot.
pub use super::validation_source_calibrations::ValidationSourceCalibrationsQuery as ValidationProbabilityPreparation;
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    validation_dependencies::ValidationDependencySource,
    validation_input_reads::ValidationInputUsage,
    validation_input_restoration::ValidationSavedInputReader,
    validation_page_audit_preparation::{plan_pairs, source_scopes},
    validation_preparation_encoding::encode,
    validation_published_inputs::{
        RestoredValidationPublicationPrefix, ValidationInputPublicationRestoration,
        ValidationPublishedInputQuery, ValidationPublishedInputReader,
        ValidationPublishedInputRepository,
    },
    validation_registered_sources::RegistrationSourceCheck,
    validation_source_calibrations::{RestoredValidationSourceCalibrations, restore_source},
    validation_source_preparation::ValidationPublishedInputReference,
    validation_statistics_registration::{ValidationStatisticsQuery, ValidationStatisticsUsage},
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;
#[path = "validation_probability_collectors.rs"]
mod collectors;
use collectors::ProbabilityCollectors;
const VERSION: &str = "m4-validation-probability-preparation-v1";
const SCRATCH: usize = 128 * 1024;
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}

/// Complete probabilities and physical references; not an owned receipt or SourceComplete.
/// ```compile_fail
/// let _: dx::application::validation_probability_preparation::PreparedValidationProbabilities = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct PreparedValidationProbabilities {
    protocol_id: Uuid,
    source_index: usize,
    unit_ordinal: usize,
    unit_hash: String,
    content: String,
    content_hash: String,
    read_at: DateTime<Utc>,
    retained: usize,
    usage: ValidationStatisticsUsage,
}
impl PreparedValidationProbabilities {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn unit_ordinal(&self) -> usize {
        self.unit_ordinal
    }
    pub fn unit_hash(&self) -> &str {
        &self.unit_hash
    }
    pub fn content(&self) -> &str {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn read_at(&self) -> DateTime<Utc> {
        self.read_at
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
}
#[derive(Serialize)]
struct CalibrationReference<'a> {
    component: ValidationComponent,
    unit_ordinal: usize,
    unit_hash: &'a str,
    preparation_hash: &'a str,
    calibration_hash: &'a str,
    generation: i64,
    saved_at: DateTime<Utc>,
    committed_at: DateTime<Utc>,
}
#[derive(Serialize)]
struct Body<'a> {
    version: &'static str,
    protocol_id: Uuid,
    source_index: usize,
    statistics_hash: &'a str,
    plan_hash: &'a str,
    unit_ordinal: usize,
    unit_hash: &'a str,
    input: &'a ValidationPublishedInputReference,
    calibrations: Vec<CalibrationReference<'a>>,
    components:
        Vec<super::validation_component_probability::ValidationComponentProbabilityPopulation>,
    pairs: Vec<collectors::PairResult>,
}
pub async fn prepare_validation_probabilities(
    store: &impl ValidationPublishedInputRepository,
    query: ValidationProbabilityPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationProbabilities> {
    check()?;
    let q = &query;
    let timeout = q.checked_timeout()?;
    let deadline = Instant::now() + Duration::from_secs(timeout.into());
    let bounded = || {
        check()?;
        if Instant::now() >= deadline {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    let reader = store
        .published_validation_inputs(
            ValidationPublishedInputQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: q.protocol_id,
                    expected: q.encoding,
                    reserved_bytes: space(&[q.reserved_bytes, q.plan.retained_bytes(), SCRATCH])?,
                    previous_source_bytes: q.previous_usage.source_bytes,
                    previous_visits: q.previous_usage.reference_visits,
                    timeout_seconds: timeout,
                },
                source_index: q.source_index,
            },
            &bounded,
        )
        .await?;
    let result = Box::pin(prepare(&reader, q, &bounded)).await;
    let closed = reader.close().await;
    let mut result = result?;
    let usage = closed?;
    result.usage.source_bytes = usage.source_bytes;
    result.usage.reference_visits = usage.reference_visits;
    result.usage.validate()?;
    bounded()?;
    Ok(result)
}
async fn prepare(
    reader: &(impl ValidationPublishedInputReader + Sync),
    q: &ValidationProbabilityPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationProbabilities> {
    // Restore all originals once; the probability pass inherits this reader, meter and deadline.
    let original = Box::pin(restore_source(reader, q, check)).await?;
    let tick = || {
        check()?;
        reader.account_preparation(ValidationInputUsage {
            source_bytes: 0,
            reference_visits: 1,
        })
    };
    tick()?;
    let inputs = reader.inputs();
    let source = inputs.source(
        space(&[
            q.reserved_bytes,
            q.plan.retained_bytes(),
            q.encoding.retained_bytes(),
            SCRATCH,
        ])?,
        &tick,
    )?;
    let directories = space(&[
        reader.statistics().retained_bytes(),
        reader.saved().retained_bytes(),
        reader.publication().retained_bytes(),
        SCRATCH,
    ])?;
    let dependencies = ValidationDependencySource::bind(
        &source,
        inputs.original().research(),
        space(&[directories, original.retained_bytes()])?,
        &tick,
    )?;
    let common = space(&[
        directories,
        original.retained_bytes(),
        dependencies.retained_bytes(),
        SCRATCH,
    ])?;
    let scopes = source_scopes(
        inputs.registration().document().request(),
        inputs.registration().document().parent().scenarios(),
        q.source_index,
        &tick,
    )?;
    let pairs = plan_pairs(q.plan, &scopes, &tick)?;
    let selection = pairs.values().try_fold(
        space(&[scopes.len() * std::mem::size_of::<usize>(), SCRATCH])?,
        |held, scopes| space(&[held, scopes.capacity() * std::mem::size_of::<usize>(), 512]),
    )?;
    let common = space(&[common, selection])?;
    let mut collectors = ProbabilityCollectors::new(&source, &original, pairs, common, &tick)?;
    let mut restore = ValidationInputPublicationRestoration::new(
        inputs,
        reader.saved(),
        reader.publication(),
        &source,
        &dependencies,
        space(&[
            original.retained_bytes(),
            collectors.owned_bytes()?,
            selection,
        ])?,
        &tick,
    )?;
    let reference = original.calibrations()[0].prepared().input();
    for ordinal in 0..reader.saved().expected_pages() {
        tick()?;
        let raw = reader
            .page(
                ordinal,
                space(&[
                    source.retained_bytes(),
                    dependencies.retained_bytes(),
                    restore.retained_bytes(),
                    original.retained_bytes(),
                    collectors.owned_bytes()?,
                    selection,
                ])?,
            )
            .await?;
        let page = restore.accept(
            &raw,
            space(&[
                original.retained_bytes(),
                collectors.owned_bytes()?,
                selection,
            ])?,
            &tick,
        )?;
        let expected = reference
            .pages()
            .get(ordinal)
            .ok_or_else(|| conflict("validation_probability_original_page"))?;
        if !page.published()
            || page.prepared().content_hash() != expected.content_hash
            || page.unit_ordinal() != Some(expected.unit_ordinal)
            || page.generation() != Some(expected.generation)
            || page.recorded_at() != Some(expected.recorded_at)
        {
            return Err(conflict("validation_probability_original_page").into());
        }
        let held = space(&[
            common,
            restore.retained_bytes(),
            raw.retained_bytes(),
            page.retained_bytes(),
        ])?;
        // Each mapped result retains the original rows and scalar contributions only for this page.
        // The complete-statistics consumer can use these same typed page methods without another fit.
        for index in 0..collectors.component_count() {
            drop(collectors.component_page(index, page.prepared().evaluation(), held, &tick)?);
        }
        for index in 0..collectors.pair_count() {
            drop(collectors.paired_page(index, page.prepared().evaluation(), held, &tick)?);
        }
    }
    let raw = reader
        .scan(space(&[
            source.retained_bytes(),
            dependencies.retained_bytes(),
            restore.retained_bytes(),
            original.retained_bytes(),
            collectors.owned_bytes()?,
            selection,
        ])?)
        .await?;
    let scan = restore.finish(
        raw.as_ref(),
        space(&[
            original.retained_bytes(),
            collectors.owned_bytes()?,
            selection,
        ])?,
        &tick,
    )?;
    let RestoredValidationPublicationPrefix::Complete(scan) = scan else {
        return Err(conflict("validation_probability_complete_scan").into());
    };
    if scan.prepared().content_hash() != reference.scan_hash
        || scan.generation() != reference.scan_generation
        || scan.recorded_at() != reference.scan_recorded_at
    {
        return Err(conflict("validation_probability_original_scan").into());
    }
    drop(raw);
    let (components, pairs, output) = collectors.finish(scan.prepared().scan(), common, &tick)?;
    drop(collectors);
    let unit = &q.plan.units()[original.source_complete_unit()];
    let calibrations = original
        .calibrations()
        .iter()
        .map(|v| CalibrationReference {
            component: v.prepared().component(),
            unit_ordinal: v.prepared().unit_ordinal(),
            unit_hash: v.prepared().unit_hash(),
            preparation_hash: v.prepared().content_hash(),
            calibration_hash: v.prepared().calibration().content_hash(),
            generation: v.publication().generation(),
            saved_at: v.publication().saved_at(),
            committed_at: v.publication().committed_at(),
        })
        .collect();
    let body = Body {
        version: VERSION,
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        statistics_hash: q.encoding.content_hash(),
        plan_hash: q.plan.content_hash(),
        unit_ordinal: unit.ordinal,
        unit_hash: &unit.content_hash,
        input: reference,
        calibrations,
        components,
        pairs,
    };
    let bytes = size(&body, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[
        source.reserved,
        source.retained,
        common,
        output,
        bytes,
        bytes,
        bytes,
        SCRATCH,
    ])?;
    tick()?;
    let root = content_hash(&body)?;
    let content = encode(&body, bytes, &tick)?;
    let retained = space(&[content.capacity(), SCRATCH])?;
    tick()?;
    let usage = reader.usage()?;
    Ok(PreparedValidationProbabilities {
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        unit_ordinal: unit.ordinal,
        unit_hash: unit.content_hash.clone(),
        content,
        content_hash: root,
        read_at: reader.statistics().read_at(),
        retained,
        usage: ValidationStatisticsUsage {
            source_bytes: usage.source_bytes,
            reference_visits: usage.reference_visits,
            workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
        },
    })
}
