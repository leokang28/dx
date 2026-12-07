//! All original frozen calibrations from one source traversal and one physical read snapshot.
use super::{
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    validation_calibration::ValidationCalibrationCollector,
    validation_calibration_preparation::{
        CalibrationCompletion, ValidationCalibrationPageReference,
        ValidationCalibrationPreparation, calibration_unit, complete_calibration,
        verify_complete_publication,
    },
    validation_calibration_restoration::RestoredValidationCalibration,
    validation_dependencies::ValidationDependencySource,
    validation_input_reads::ValidationInputUsage,
    validation_input_restoration::ValidationSavedInputReader,
    validation_published_inputs::{
        RestoredValidationPublicationPrefix, ValidationInputPublicationRestoration,
        ValidationPublishedInputQuery, ValidationPublishedInputReader,
        ValidationPublishedInputRepository,
    },
    validation_registered_sources::RegistrationSourceCheck,
    validation_source_preparation::preparation_usage_floor,
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_statistics_registration::{ValidationStatisticsQuery, ValidationStatisticsUsage},
    validation_work_plan::{ValidationStatisticsPlan, ValidationStatisticsWork},
};
use crate::domain::{
    state_inputs::conflict, validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use chrono::{DateTime, Utc};
use std::time::{Duration, Instant};
use uuid::Uuid;
const SCRATCH: usize = 128 * 1024;
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}

pub struct ValidationSourceCalibrationsQuery<'a> {
    pub protocol_id: Uuid,
    pub source_index: usize,
    pub plan: &'a ValidationStatisticsPlan,
    pub encoding: &'a ValidationStatisticsEncoding,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live objects; plan,encoding,source and all collectors/results are charged internally.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}
impl ValidationSourceCalibrationsQuery<'_> {
    pub(super) fn checked_timeout(&self) -> Result<u32> {
        self.previous_usage.validate()?;
        if !(1..=300).contains(&self.timeout_seconds)
            || self.plan.content_hash() != self.encoding.plan_hash()
            || self.plan.protocol_hash() != self.encoding.protocol_hash()
            || self.plan.parent_hash() != self.encoding.parent_hash()
            || self.previous_usage.reference_visits
                < self
                    .encoding
                    .reference_visits()
                    .max(self.plan.reference_visits())
        {
            return Err(conflict("validation_source_calibrations_plan").into());
        }
        Ok(self
            .timeout_seconds
            .min(self.plan.retry().unit_timeout_seconds))
    }
}

/// Full original frozen calibrations, not probability evaluation or SourceComplete authority.
/// ```compile_fail
/// let _: dx::application::validation_source_calibrations::RestoredValidationSourceCalibrations = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(v:&mut dx::application::validation_source_calibrations::RestoredValidationSourceCalibrations) { v.calibrations().clear(); }
/// ```
#[derive(Debug)]
pub struct RestoredValidationSourceCalibrations {
    protocol_id: Uuid,
    source_index: usize,
    source_complete_unit: usize,
    read_at: DateTime<Utc>,
    calibrations: Vec<RestoredValidationCalibration>,
    usage: ValidationStatisticsUsage,
    retained: usize,
}
impl RestoredValidationSourceCalibrations {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn source_complete_unit(&self) -> usize {
        self.source_complete_unit
    }
    pub fn read_at(&self) -> DateTime<Utc> {
        self.read_at
    }
    pub fn calibrations(&self) -> &[RestoredValidationCalibration] {
        &self.calibrations
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

pub async fn restore_validation_source_calibrations(
    store: &impl ValidationPublishedInputRepository,
    query: ValidationSourceCalibrationsQuery<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<RestoredValidationSourceCalibrations> {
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
    let result = Box::pin(restore_source(&reader, q, &bounded)).await;
    let closed = reader.close().await;
    let mut result = result?;
    let usage = closed?;
    result.usage.source_bytes = usage.source_bytes;
    result.usage.reference_visits = usage.reference_visits;
    result.usage.validate()?;
    bounded()?;
    Ok(result)
}

/// Caller-owned reader allows the later probability pass to reuse this exact snapshot and meter.
pub(super) async fn restore_source(
    reader: &(impl ValidationPublishedInputReader + Sync),
    q: &ValidationSourceCalibrationsQuery<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<RestoredValidationSourceCalibrations> {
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
    let (units, source_complete_unit) = selected_units(q.plan.units(), q.source_index, &tick)?;
    let inputs = reader.inputs();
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
    let mut collectors = Vec::with_capacity(8);
    for component in ValidationComponent::ALL {
        tick()?;
        let collector = ValidationCalibrationCollector::new(&source, component)?;
        space(&[
            source.reserved,
            source.retained,
            directories,
            dependencies.retained_bytes(),
            restore.retained_bytes(),
            references,
            collector.retained_bytes(),
            collector_bytes(&collectors)?,
            SCRATCH,
        ])?;
        collectors.push(collector);
    }
    let mut pages = Vec::with_capacity(reader.saved().expected_pages());
    for ordinal in 0..reader.saved().expected_pages() {
        tick()?;
        let held = space(&[
            source.retained_bytes(),
            dependencies.retained_bytes(),
            restore.retained_bytes(),
            collector_bytes(&collectors)?,
            references,
        ])?;
        let raw = reader.page(ordinal, held).await?;
        let page = restore.accept(
            &raw,
            space(&[collector_bytes(&collectors)?, references])?,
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
        for index in 0..collectors.len() {
            let other = collector_bytes(&collectors)? - collectors[index].retained_bytes();
            collectors[index].accept(
                page.prepared().evaluation(),
                space(&[
                    directories,
                    dependencies.retained_bytes(),
                    restore.retained_bytes(),
                    references,
                    raw.retained_bytes(),
                    page.retained_bytes(),
                    other,
                ])?,
                &tick,
            )?;
        }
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
            collector_bytes(&collectors)?,
            references,
        ])?)
        .await?;
    let scan = restore.finish(
        raw.as_ref(),
        space(&[collector_bytes(&collectors)?, references])?,
        &tick,
    )?;
    let RestoredValidationPublicationPrefix::Complete(scan) = scan else {
        return Err(conflict("validation_calibration_incomplete_scan").into());
    };
    drop(raw);
    let mut restored = Vec::<RestoredValidationCalibration>::with_capacity(8);
    // Consume collectors in original component order; account both remaining observations and
    // every already restored result while reading/decoding the next full saved Calibration.
    for (component, unit) in ValidationComponent::ALL.into_iter().zip(units) {
        tick()?;
        let collector = collectors.remove(0);
        let remaining = space(&[
            collector_bytes(&collectors)?,
            result_bytes(&restored)?,
            SCRATCH,
        ])?;
        let other = space(&[
            directories,
            dependencies.retained_bytes(),
            references,
            remaining,
            SCRATCH,
        ])?;
        let stored = reader
            .calibration(
                unit.ordinal,
                space(&[
                    source.retained_bytes(),
                    dependencies.retained_bytes(),
                    collector.retained_bytes(),
                    references,
                    remaining,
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
        drop(collector);
        let usage = reader.usage()?;
        let component_query = ValidationCalibrationPreparation {
            protocol_id: q.protocol_id,
            source_index: q.source_index,
            component,
            plan: q.plan,
            encoding: q.encoding,
            previous_usage: ValidationStatisticsUsage {
                source_bytes: usage.source_bytes,
                reference_visits: usage.reference_visits,
                workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
            },
            reserved_bytes: q.reserved_bytes,
            timeout_seconds: q.timeout_seconds,
        };
        // The extra reference reservation covers the current cloned original page list.
        let result = complete_calibration(
            reader,
            &component_query,
            &source,
            CalibrationCompletion {
                unit,
                scan: &scan,
                pages: pages.clone(),
                calibration,
                saved_body: Some(body),
                publication: Some(stored.publication),
                saved_bytes,
                other: space(&[other, references])?,
                references,
            },
            &tick,
        )?;
        restored.push(RestoredValidationCalibration {
            prepared: result.prepared,
            publication: result
                .publication
                .ok_or_else(|| conflict("validation_calibration_missing_publication"))?,
        });
        space(&[
            source.reserved,
            source.retained,
            directories,
            dependencies.retained_bytes(),
            references,
            collector_bytes(&collectors)?,
            result_bytes(&restored)?,
            SCRATCH,
        ])?;
    }
    if !collectors.is_empty() || restored.len() != ValidationComponent::ALL.len() {
        return Err(conflict("validation_source_calibrations_incomplete").into());
    }
    tick()?;
    let usage = reader.usage()?;
    Ok(RestoredValidationSourceCalibrations {
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        source_complete_unit,
        read_at: reader.statistics().read_at(),
        retained: space(&[result_bytes(&restored)?, SCRATCH])?,
        calibrations: restored,
        usage: ValidationStatisticsUsage {
            source_bytes: usage.source_bytes,
            reference_visits: usage.reference_visits,
            workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
        },
    })
}
fn selected_units<'a>(
    original: &'a [super::validation_work_plan::ValidationStatisticsWorkUnit],
    source_index: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<(
    Vec<&'a super::validation_work_plan::ValidationStatisticsWorkUnit>,
    usize,
)> {
    let units = ValidationComponent::ALL
        .into_iter()
        .map(|component| calibration_unit(original, source_index, component, check))
        .collect::<Result<Vec<_>>>()?;
    let mut completion = None;
    for (ordinal, unit) in original.iter().enumerate() {
        check()?;
        if matches!(unit.work,ValidationStatisticsWork::SourceComplete{source_index: selected} if selected==source_index)
            && (completion.replace(ordinal).is_some()
                || unit.ordinal != ordinal
                || units.iter().any(|c| c.ordinal >= ordinal))
        {
            return Err(conflict("validation_source_calibrations_unit").into());
        }
    }
    let source_complete_unit =
        completion.ok_or_else(|| conflict("validation_source_calibrations_unit"))?;
    check()?;
    Ok((units, source_complete_unit))
}

fn collector_bytes(values: &[ValidationCalibrationCollector<'_, '_>]) -> Result<usize> {
    values
        .iter()
        .try_fold(4096, |sum, v| space(&[sum, v.retained_bytes()]))
}
fn result_bytes(values: &[RestoredValidationCalibration]) -> Result<usize> {
    values
        .iter()
        .try_fold(4096, |sum, v| space(&[sum, v.retained_bytes()]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::validation_work_plan::ValidationStatisticsWorkUnit;
    fn units() -> Vec<ValidationStatisticsWorkUnit> {
        (0..18)
            .map(|ordinal| ValidationStatisticsWorkUnit {
                ordinal,
                work: if ordinal % 9 == 8 {
                    ValidationStatisticsWork::SourceComplete {
                        source_index: ordinal / 9,
                    }
                } else {
                    ValidationStatisticsWork::Calibration {
                        source_index: ordinal / 9,
                        component: ValidationComponent::ALL[ordinal % 9],
                    }
                },
                products: vec![ordinal],
                content_hash: format!("{ordinal:064x}"),
            })
            .collect()
    }
    #[test]
    fn every_source_selects_all_original_components_before_its_own_completion() {
        let u = units();
        for source in 0..2 {
            let (selected, completion) = selected_units(&u, source, &|| Ok(())).unwrap();
            assert_eq!(completion, source * 9 + 8);
            assert_eq!(
                selected.iter().map(|u| u.ordinal).collect::<Vec<_>>(),
                (source * 9..source * 9 + 8).collect::<Vec<_>>()
            );
        }
        assert!(selected_units(&u, 2, &|| Ok(())).is_err());
    }
    #[test]
    fn missing_duplicate_or_early_completion_never_certifies_the_source() {
        for fault in 0..3 {
            let mut u = units();
            match fault {
                0 => {
                    u.remove(8);
                }
                1 => {
                    u.push(ValidationStatisticsWorkUnit {
                        ordinal: 18,
                        work: ValidationStatisticsWork::SourceComplete { source_index: 0 },
                        products: vec![],
                        content_hash: "duplicate".into(),
                    });
                }
                _ => u.swap(7, 8),
            }
            for (i, v) in u.iter_mut().enumerate() {
                v.ordinal = i;
            }
            let error = selected_units(&u, 0, &|| Ok(())).unwrap_err();
            assert!(
                matches!(error,AppError::Domain(ref e) if e.field=="validation_source_calibrations_unit")
            );
        }
        assert_eq!(
            selected_units(&units(), 0, &|| Err(AppError::WorkTimeout))
                .unwrap_err()
                .code(),
            "work_timeout"
        );
    }
}
