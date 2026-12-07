//! Complete single-component probability evaluation, independent of declared contrast membership.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_calibration::ValidationCalibrationPopulation,
    validation_cohorts::ValidationEvaluationPurpose,
    validation_evaluation_pages::{ValidationEvaluationPage, ValidationEvaluationScan},
    validation_evaluation_source::ValidationEvaluationSource,
    validation_mapping::{ValidationCalibratedPage, ValidationCalibrationMap},
    validation_probability::{
        Check, SCRATCH, ValidationProbabilityCoverage, ValidationProbabilitySideEvaluation,
    },
};
use crate::domain::{
    policy::content_hash, research_request::ResearchTrack, state_inputs::conflict,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;
const VERSION: &str = "m4-validation-component-probability-v1";
#[path = "validation_component_probability_state.rs"]
mod state;
use state::ComponentState;
pub use state::{
    ValidationComponentProbabilityRow, ValidationComponentPurposeProbability,
    ValidationComponentTestReliability,
};

/// The component comes from its actual complete Calibration, never from an arbitrary companion.
/// ```compile_fail
/// use dx::application::{validation_evaluation_source::ValidationEvaluationSource,
/// validation_component_probability::ValidationComponentProbabilityCollector};
/// fn bypass(source: &ValidationEvaluationSource<'_>) {
///     let _ = ValidationComponentProbabilityCollector::new(source, "0.5", 0, &|| Ok(()));
/// }
/// ```
pub struct ValidationComponentProbabilityCollector<'s, 'o> {
    source: &'s ValidationEvaluationSource<'o>,
    mapping: ValidationCalibrationMap<'s, 'o>,
    state: ComponentState,
}
impl<'s, 'o> ValidationComponentProbabilityCollector<'s, 'o> {
    pub fn new(
        source: &'s ValidationEvaluationSource<'o>,
        calibration: &'s ValidationCalibrationPopulation,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        let maximum = source.rules.maximum_frozen_bytes;
        let mapping = ValidationCalibrationMap::new(
            source,
            calibration,
            budget(maximum, &[extra_reserved, SCRATCH, SCRATCH])?,
            check,
        )?;
        let state = ComponentState::new(
            source.content_hash(),
            calibration.fit().original_policy().clone(),
            calibration.track(),
            calibration.component(),
            source.view().original.counts.registered,
            &source.rules,
            check,
        )?;
        let result = Self {
            source,
            mapping,
            state,
        };
        budget(
            maximum,
            &[
                source.reserved,
                source.retained,
                extra_reserved,
                result.retained_bytes()?,
            ],
        )?;
        check()?;
        Ok(result)
    }
    /// Includes the borrowed Calibration and owned mapping/counters, excluding source and current page.
    pub fn retained_bytes(&self) -> Result<usize> {
        budget(
            self.source.rules.maximum_frozen_bytes,
            &[
                self.mapping.calibration().retained_bytes(),
                self.mapping.retained_bytes(),
                self.state.retained_bytes()?,
                4096,
            ],
        )
    }
    pub fn accepted_pages(&self) -> usize {
        self.state.pages
    }
    pub fn accept<'p>(
        &mut self,
        page: &'p ValidationEvaluationPage,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationComponentProbabilityPage<'p>> {
        check()?;
        if page.source_hash() != self.source.content_hash() || page.ordinal() != self.state.pages {
            return Err(conflict("validation_component_probability_source_page").into());
        }
        let maximum = self.source.rules.maximum_frozen_bytes;
        let mapped = self.mapping.map_page(
            page,
            budget(
                maximum,
                &[extra_reserved, self.state.retained_bytes()?, 4096],
            )?,
            check,
        )?;
        let page_envelope = size(page, maximum)?
            .checked_sub(size(&page.rows(), maximum)?)
            .ok_or_else(|| conflict("validation_component_probability_page_encoding"))?;
        let map_envelope = mapped
            .retained_bytes()
            .checked_sub(size(&mapped.rows(), maximum)?)
            .ok_or_else(|| conflict("validation_component_probability_mapping_encoding"))?;
        let held = budget(
            maximum,
            &[
                self.source.reserved,
                self.source.retained,
                extra_reserved,
                self.mapping.calibration().retained_bytes(),
                self.mapping.retained_bytes(),
                page_envelope,
                map_envelope,
                4096,
            ],
        )?;
        let (staged, rows) =
            self.state
                .prepare(page.rows(), mapped.rows(), page.content_hash(), held, check)?;
        let output_bytes = budget(
            maximum,
            &[
                size(&rows, maximum)?,
                rows.capacity() * std::mem::size_of::<ValidationComponentProbabilityRow>(),
                4096,
            ],
        )?;
        budget(
            maximum,
            &[
                self.source.reserved,
                self.source.retained,
                extra_reserved,
                self.retained_bytes()?,
                self.state.retained_bytes()?,
                size(page, maximum)?,
                mapped.retained_bytes(),
                output_bytes,
                output_bytes,
                SCRATCH,
            ],
        )?;
        let hash = content_hash(&(
            VERSION,
            self.source.content_hash(),
            page.content_hash(),
            page.ordinal(),
            mapped.content_hash(),
            &rows,
        ))?;
        let result = ValidationComponentProbabilityPage {
            version: VERSION,
            source_hash: self.source.content_hash().into(),
            original_page_hash: page.content_hash(),
            original_page_ordinal: page.ordinal(),
            mapped,
            rows,
            content_hash: hash,
            output_bytes,
        };
        check()?;
        self.state = staged;
        Ok(result)
    }
    pub fn finish(
        &self,
        scan: &ValidationEvaluationScan,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationComponentProbabilityPopulation> {
        check()?;
        let view = self.source.view();
        let total = view.original.counts.registered;
        if scan.source_hash() != self.source.content_hash()
            || scan.original_counts() != &view.original.counts
            || scan.pages() != view.plan.input_pages().len()
            || scan.pages() != self.state.pages
            || self.state.accepted != total
            || scan.model_rows() != total * 7
            || scan.components() != total * 8
            || scan.page_chain_hash() != self.state.chain
        {
            return Err(conflict("validation_component_probability_complete_scan").into());
        }
        let reserved = budget(
            self.source.rules.maximum_frozen_bytes,
            &[
                self.source.reserved,
                self.source.retained,
                extra_reserved,
                self.retained_bytes()?
                    .checked_sub(self.state.retained_bytes()?)
                    .ok_or_else(|| conflict("validation_component_probability_state_budget"))?,
            ],
        )?;
        let (purposes, test_reliability) = self.state.finish(reserved, check)?;
        let mut result = ValidationComponentProbabilityPopulation {
            version: VERSION,
            scan: scan.clone(),
            track: view.original.configuration.track,
            component: self.mapping.calibration().component(),
            calibration_hash: self.mapping.calibration().content_hash().into(),
            mapping_hash: self.mapping.content_hash().into(),
            purposes,
            test_reliability,
            content_hash: String::new(),
        };
        let bytes = size(&result, self.source.rules.maximum_frozen_bytes)?;
        budget(
            self.source.rules.maximum_frozen_bytes,
            &[
                reserved,
                self.state.retained_bytes()?,
                bytes,
                bytes,
                SCRATCH,
            ],
        )?;
        result.content_hash = content_hash(&(VERSION, &result))?;
        check()?;
        Ok(result)
    }
}

/// Complete single-component metrics, not physical publication or independent Test qualification.
/// ```compile_fail
/// let _: dx::application::validation_component_probability::ValidationComponentProbabilityPopulation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationComponentProbabilityPopulation {
    version: &'static str,
    scan: ValidationEvaluationScan,
    track: ResearchTrack,
    component: ValidationComponent,
    calibration_hash: String,
    mapping_hash: String,
    purposes: BTreeMap<ValidationEvaluationPurpose, ValidationComponentPurposeProbability>,
    test_reliability: ValidationComponentTestReliability,
    content_hash: String,
}
impl ValidationComponentProbabilityPopulation {
    pub fn component(&self) -> ValidationComponent {
        self.component
    }
    pub fn track(&self) -> ResearchTrack {
        self.track
    }
    pub fn scan(&self) -> &ValidationEvaluationScan {
        &self.scan
    }
    pub fn calibration_hash(&self) -> &str {
        &self.calibration_hash
    }
    pub fn mapping_hash(&self) -> &str {
        &self.mapping_hash
    }
    pub fn purposes(
        &self,
    ) -> &BTreeMap<ValidationEvaluationPurpose, ValidationComponentPurposeProbability> {
        &self.purposes
    }
    pub fn test_reliability(&self) -> &ValidationComponentTestReliability {
        &self.test_reliability
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

/// Bounded original-page mapping and scalar contributions for downstream complete statistics.
/// ```compile_fail
/// let _: dx::application::validation_component_probability::ValidationComponentProbabilityPage<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationComponentProbabilityPage<'a> {
    version: &'static str,
    source_hash: String,
    original_page_hash: &'a str,
    original_page_ordinal: usize,
    mapped: ValidationCalibratedPage<'a>,
    rows: Vec<ValidationComponentProbabilityRow>,
    content_hash: String,
    #[serde(skip)]
    output_bytes: usize,
}
impl<'a> ValidationComponentProbabilityPage<'a> {
    pub fn rows(&self) -> &[ValidationComponentProbabilityRow] {
        &self.rows
    }
    pub fn mapped(&self) -> &ValidationCalibratedPage<'a> {
        &self.mapped
    }
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn original_page_hash(&self) -> &str {
        self.original_page_hash
    }
    pub fn original_page_ordinal(&self) -> usize {
        self.original_page_ordinal
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.mapped.retained_bytes() + self.output_bytes
    }
}
