//! Shared final reconstruction of the original Calibration preparation and publication identity.
use super::*;
use crate::application::{
    validation_evaluation_source::ValidationEvaluationSource,
    validation_published_inputs::RestoredValidationPublicationScan,
};

pub(in crate::application) struct CalibrationCompletion<'a> {
    pub unit: &'a ValidationStatisticsWorkUnit,
    pub scan: &'a RestoredValidationPublicationScan,
    pub pages: Vec<ValidationCalibrationPageReference>,
    pub calibration: ValidationCalibrationPopulation,
    pub saved_body: Option<serde_json::Value>,
    pub publication: Option<ValidationCalibrationPublication>,
    pub saved_bytes: usize,
    pub other: usize,
    pub references: usize,
}

pub(in crate::application) fn complete_calibration(
    reader: &(impl ValidationPublishedInputReader + Sync),
    q: &ValidationCalibrationPreparation<'_>,
    source: &ValidationEvaluationSource<'_>,
    parts: CalibrationCompletion<'_>,
    tick: RegistrationSourceCheck<'_>,
) -> Result<CalibrationRead> {
    let inputs = reader.inputs();
    let CalibrationCompletion {
        unit,
        scan,
        pages,
        calibration,
        saved_body,
        publication,
        saved_bytes,
        other,
        references,
    } = parts;
    let other = space(&[other, saved_bytes])?;
    let held = space(&[source.reserved, source.retained, other])?;
    let mapping = ValidationCalibrationMap::new(source, &calibration, other, &tick)?;
    let captured = CapturedValidationCalibration::capture(
        &mapping,
        &inputs
            .registration()
            .document()
            .request()
            .release
            .calibration,
        reader.usage()?.reference_visits,
        held,
        &tick,
    )?;
    // Both counters cover this same traversal; inherit the larger bound without counting it twice.
    reader.account_preparation(ValidationInputUsage {
        source_bytes: 0,
        reference_visits: captured
            .reference_visits()
            .saturating_sub(reader.usage()?.reference_visits),
    })?;
    drop(mapping);
    let input = ValidationCalibrationInputReference {
        identity: Identity::from_inputs(inputs)?,
        comparison: inputs.original().origin().view().context.clone(),
        source_recorded_at: reader
            .publication()
            .source_recorded_at()
            .ok_or_else(|| conflict("validation_calibration_source_publication"))?,
        pages,
        scan_hash: scan.prepared().content_hash().into(),
        scan_generation: scan.generation(),
        scan_recorded_at: scan.recorded_at(),
    };
    let input_bytes = size(&input, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[
        held,
        calibration.retained_bytes(),
        captured.retained_bytes(),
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
        calibration.content_hash(),
        captured.content_hash(),
    ))?;
    let retained = space(&[
        calibration.retained_bytes(),
        captured.retained_bytes(),
        references,
    ])?;
    space(&[held, retained, SCRATCH])?;
    tick()?;
    let usage = reader.usage()?;
    let result = PreparedValidationCalibration {
        version: VERSION,
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        statistics_hash: q.encoding.content_hash().into(),
        plan_hash: q.plan.content_hash().into(),
        unit_ordinal: unit.ordinal,
        unit_hash: unit.content_hash.clone(),
        input,
        calibration,
        captured,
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
    if let (Some(body), Some(point)) = (&saved_body, &publication)
        && (body["content_hash"] != result.content_hash
            || point.protocol_id() != result.protocol_id()
            || point.source_index() != result.source_index()
            || point.unit_ordinal() != result.unit_ordinal()
            || point.content_hash() != result.content_hash())
    {
        return Err(conflict("validation_calibration_restored_preparation").into());
    }
    tick()?;
    Ok(CalibrationRead {
        prepared: result,
        publication,
    })
}
