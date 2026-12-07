//! Actual Calibration/model binding and bounded original-page probability projection.
use super::{
    comparison_samples::{ComparisonSampleBinding, size},
    comparison_summary_preparation::budget,
    error::Result,
    validation_calibration::ValidationCalibrationPopulation,
    validation_cohorts::{
        ValidationComponentObservation, ValidationEvaluationPurpose, ValidationEvaluationScope,
    },
    validation_evaluation_pages::ValidationEvaluationPage,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_row::ValidationEvaluationRow,
};
use crate::domain::{
    comparison_trigger::{ComparisonTriggerComponent, ComparisonTriggerPolicy},
    policy::content_hash,
    state_inputs::conflict,
    validation_mapping::{ValidationMappedScore, ValidationPavMap},
    validation_pav::ValidationPavStatus,
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-calibrated-page-v1";
const METADATA: usize = 4096;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

/// Original decisions and mathematical mapping; support/release qualification remains separate.
#[derive(Debug, Serialize)]
pub struct ValidationCalibratedRow<'a> {
    #[serde(skip)]
    original_row: &'a ValidationEvaluationRow,
    original: &'a ComparisonSampleBinding,
    original_row_hash: &'a str,
    original_model_row_hash: String,
    component: ValidationComponent,
    purpose: ValidationEvaluationPurpose,
    scope: ValidationEvaluationScope,
    decision: ComparisonTriggerComponent,
    fit_status: ValidationPavStatus,
    mapped: Option<ValidationMappedScore>,
}
impl ValidationCalibratedRow<'_> {
    pub fn original(&self) -> &ValidationEvaluationRow {
        self.original_row
    }
    pub fn component(&self) -> ValidationComponent {
        self.component
    }
    pub fn purpose(&self) -> ValidationEvaluationPurpose {
        self.purpose
    }
    pub fn scope(&self) -> ValidationEvaluationScope {
        self.scope
    }
    pub fn decision(&self) -> &ComparisonTriggerComponent {
        &self.decision
    }
    pub fn fit_status(&self) -> ValidationPavStatus {
        self.fit_status
    }
    pub fn mapped(&self) -> Option<&ValidationMappedScore> {
        self.mapped.as_ref()
    }
    pub fn probability(&self) -> Option<&str> {
        self.mapped
            .as_ref()?
            .block
            .as_ref()
            .map(|b| b.probability.as_str())
    }
}

#[derive(Debug, Serialize)]
struct MappedRows<'a> {
    rows: Vec<ValidationCalibratedRow<'a>>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
}

// Private projection: only the public opaque-source wrapper can grant actual page authority.
fn map_rows<'a>(
    rows: &'a [ValidationEvaluationRow],
    component: ValidationComponent,
    mapping: &ValidationPavMap<'_>,
    rules: &ValidationRules,
    reserved: usize,
    check: Check<'_>,
) -> Result<MappedRows<'a>> {
    check()?;
    let maximum = rules.maximum_frozen_bytes;
    if rows.len() > rules.batch_size {
        return Err(conflict("validation_mapping_page_size").into());
    }
    let held = budget(
        maximum,
        &[
            reserved,
            size(&rows, maximum)?,
            rows.len() * std::mem::size_of::<ValidationCalibratedRow<'_>>(),
            METADATA,
        ],
    )?;
    let numeric = mapping.fit().retained_bytes() + mapping.retained_bytes();
    budget(maximum, &[held, numeric])?;
    let mut result = MappedRows {
        rows: Vec::with_capacity(rows.len()),
        content_hash: String::new(),
        retained: 0,
    };
    let mut output_bytes = 2;
    for row in rows {
        check()?;
        if row.policy() != mapping.fit().original_policy() {
            return Err(conflict("validation_mapping_original_policy").into());
        }
        let observation = ValidationComponentObservation::new(row, component);
        let original = observation.component();
        let temporary = size(row, maximum)?;
        let other = budget(maximum, &[held, output_bytes, temporary, temporary])?;
        // Numeric mapping charges its borrowed PAV and index once. Missing scores still charge both.
        budget(maximum, &[other, numeric])?;
        let mapped = original
            .score()
            .score
            .as_deref()
            .map(|score| mapping.map(score, other, check))
            .transpose()?;
        let mapped = ValidationCalibratedRow {
            original_row: row,
            original: row.original(),
            original_row_hash: row.content_hash(),
            original_model_row_hash: original.model().content_hash().into(),
            component,
            purpose: observation.purpose(),
            scope: observation.scope(),
            decision: original.score().clone(),
            fit_status: mapping.fit().status(),
            mapped,
        };
        output_bytes = budget(maximum, &[output_bytes, size(&mapped, maximum)?, 1])?;
        budget(maximum, &[held, numeric, output_bytes, output_bytes])?;
        result.rows.push(mapped);
    }
    result.retained = budget(
        maximum,
        &[
            output_bytes,
            result.rows.capacity() * std::mem::size_of::<ValidationCalibratedRow<'_>>(),
            METADATA,
        ],
    )?;
    result.content_hash =
        content_hash(&(VERSION, component, mapping.content_hash(), &result.rows))?;
    check()?;
    Ok(result)
}

/// Requires the original complete Calibration result; a numeric fit is insufficient.
/// ```compile_fail
/// use dx::application::{validation_evaluation_source::ValidationEvaluationSource,
///     validation_mapping::ValidationCalibrationMap};
/// use dx::domain::validation_pav::ValidationPavFit;
/// fn bypass(source: &ValidationEvaluationSource<'_>, fit: &ValidationPavFit) {
///     let _ = ValidationCalibrationMap::new(source, fit, 0, &|| Ok(()));
/// }
/// ```
pub struct ValidationCalibrationMap<'s, 'o> {
    source: &'s ValidationEvaluationSource<'o>,
    calibration: &'s ValidationCalibrationPopulation,
    numeric: ValidationPavMap<'s>,
    content_hash: String,
}
impl<'s, 'o> ValidationCalibrationMap<'s, 'o> {
    pub fn new(
        source: &'s ValidationEvaluationSource<'o>,
        calibration: &'s ValidationCalibrationPopulation,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        let view = source.view();
        let scan = calibration.scan();
        let policy = ComparisonTriggerPolicy::new(
            &view.original.configuration.target,
            &view.configuration.score_threshold,
            view.configuration.outcome_event.as_ref(),
            &view.configuration.rules,
        )?;
        if scan.source_hash() != source.content_hash()
            || calibration.original_models_hash() != source.models.content_hash()
            || calibration.track() != view.original.configuration.track
            || calibration.fit().original_policy() != &policy
            || scan.original_counts() != &view.original.counts
            || scan.pages() != view.plan.input_pages().len()
            || scan.model_rows() != view.original.counts.registered * 7
            || scan.components() != view.original.counts.registered * 8
        {
            return Err(conflict("validation_mapping_calibration_source").into());
        }
        let reserved = other_material(source, calibration, extra_reserved)?;
        let numeric = ValidationPavMap::new(calibration.fit(), &source.rules, reserved, check)?;
        let content_hash = content_hash(&(
            VERSION,
            source.content_hash(),
            calibration.content_hash(),
            calibration.component(),
            numeric.content_hash(),
        ))?;
        check()?;
        Ok(Self {
            source,
            calibration,
            numeric,
            content_hash,
        })
    }
    pub fn calibration(&self) -> &ValidationCalibrationPopulation {
        self.calibration
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Own index and metadata only; source and Calibration are borrowed and charged separately.
    pub fn retained_bytes(&self) -> usize {
        self.numeric.retained_bytes() + METADATA
    }
    pub fn map_page<'p>(
        &self,
        page: &'p ValidationEvaluationPage,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationCalibratedPage<'p>> {
        check()?;
        if page.source_hash() != self.source.content_hash() {
            return Err(conflict("validation_mapping_page_source").into());
        }
        let maximum = self.source.rules.maximum_frozen_bytes;
        let envelope = size(page, maximum)?
            .checked_sub(size(&page.rows(), maximum)?)
            .ok_or_else(|| conflict("validation_mapping_page_encoding"))?;
        let reserved = budget(
            maximum,
            &[
                other_material(self.source, self.calibration, extra_reserved)?,
                envelope,
                METADATA,
            ],
        )?;
        let projection = map_rows(
            page.rows(),
            self.calibration.component(),
            &self.numeric,
            &self.source.rules,
            reserved,
            check,
        )?;
        let content_hash = content_hash(&(
            VERSION,
            self.content_hash(),
            page.content_hash(),
            page.ordinal(),
            &projection.content_hash,
        ))?;
        check()?;
        Ok(ValidationCalibratedPage {
            version: VERSION,
            source_hash: self.source.content_hash().into(),
            calibration_hash: self.calibration.content_hash().into(),
            mapping_hash: self.content_hash().into(),
            original_page_hash: page.content_hash(),
            original_page_ordinal: page.ordinal(),
            component: self.calibration.component(),
            projection,
            content_hash,
        })
    }
}

fn other_material(
    source: &ValidationEvaluationSource<'_>,
    calibration: &ValidationCalibrationPopulation,
    extra: usize,
) -> Result<usize> {
    let non_fit = calibration
        .retained_bytes()
        .checked_sub(calibration.fit().retained_bytes())
        .ok_or_else(|| conflict("validation_mapping_calibration_budget"))?;
    budget(
        source.rules.maximum_frozen_bytes,
        &[source.reserved, source.retained, non_fit, extra, METADATA],
    )
}

/// An actual original page projection, not proof of a complete evaluation scan or valid prediction.
/// ```compile_fail
/// let _: dx::application::validation_mapping::ValidationCalibratedPage<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationCalibratedPage<'a> {
    version: &'static str,
    source_hash: String,
    calibration_hash: String,
    mapping_hash: String,
    original_page_hash: &'a str,
    original_page_ordinal: usize,
    component: ValidationComponent,
    projection: MappedRows<'a>,
    content_hash: String,
}
impl<'a> ValidationCalibratedPage<'a> {
    pub fn rows(&self) -> &[ValidationCalibratedRow<'a>] {
        &self.projection.rows
    }
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn calibration_hash(&self) -> &str {
        &self.calibration_hash
    }
    pub fn mapping_hash(&self) -> &str {
        &self.mapping_hash
    }
    pub fn original_page_hash(&self) -> &str {
        self.original_page_hash
    }
    pub fn original_page_ordinal(&self) -> usize {
        self.original_page_ordinal
    }
    pub fn component(&self) -> ValidationComponent {
        self.component
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Owned projection plus conservative serialized output allowance; original input is separate.
    pub fn retained_bytes(&self) -> usize {
        self.projection.retained + METADATA
    }
}

#[cfg(test)]
#[path = "validation_mapping_tests.rs"]
pub(super) mod tests;
