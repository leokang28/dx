//! Full original-source probability evaluation; publication and qualification are separate gates.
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
        Check, ProbabilityState, SCRATCH, VERSION, ValidationProbabilityEvaluationRow,
        ValidationPurposeProbability,
    },
    validation_reliability::ValidationTestReliability,
};
use crate::domain::{
    policy::content_hash, research_request::ResearchTrack, state_inputs::conflict,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;

const POPULATION_VERSION: &str = "m4-validation-probability-population-v2";

/// No scalar-probability input. Both components come from the original complete Calibration scans.
/// ```compile_fail
/// use dx::application::{validation_evaluation_source::ValidationEvaluationSource,
/// validation_probability_source::ValidationProbabilityCollector};
/// fn bypass(source: &ValidationEvaluationSource<'_>) {
///     let _ = ValidationProbabilityCollector::new(source, "0.5", "0.5", 0, &|| Ok(()));
/// }
/// ```
pub struct ValidationProbabilityCollector<'s, 'o> {
    source: &'s ValidationEvaluationSource<'o>,
    candidate: ValidationCalibrationMap<'s, 'o>,
    baseline: ValidationCalibrationMap<'s, 'o>,
    state: ProbabilityState,
}
impl<'s, 'o> ValidationProbabilityCollector<'s, 'o> {
    pub fn new(
        source: &'s ValidationEvaluationSource<'o>,
        candidate: &'s ValidationCalibrationPopulation,
        baseline: &'s ValidationCalibrationPopulation,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        if candidate.component() == baseline.component() {
            return Err(conflict("validation_probability_same_component").into());
        }
        let maximum = source.rules.maximum_frozen_bytes;
        let candidate_map = ValidationCalibrationMap::new(
            source,
            candidate,
            budget(
                maximum,
                &[extra_reserved, baseline.retained_bytes(), SCRATCH, SCRATCH],
            )?,
            check,
        )?;
        let baseline_map = ValidationCalibrationMap::new(
            source,
            baseline,
            budget(
                maximum,
                &[
                    extra_reserved,
                    candidate.retained_bytes(),
                    candidate_map.retained_bytes(),
                    SCRATCH,
                    SCRATCH,
                ],
            )?,
            check,
        )?;
        let state = ProbabilityState::new(
            source.content_hash(),
            candidate.fit().original_policy().clone(),
            candidate.track(),
            (candidate.component(), baseline.component()),
            source.view().original.counts.registered,
            &source.rules,
            check,
        )?;
        let result = Self {
            source,
            candidate: candidate_map,
            baseline: baseline_map,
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
    /// Includes both borrowed Calibration results and owned maps/counters; excludes source and page.
    pub fn retained_bytes(&self) -> Result<usize> {
        budget(
            self.source.rules.maximum_frozen_bytes,
            &[
                self.candidate.calibration().retained_bytes(),
                self.baseline.calibration().retained_bytes(),
                self.candidate.retained_bytes(),
                self.baseline.retained_bytes(),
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
    ) -> Result<ValidationProbabilityEvaluationPage<'p>> {
        check()?;
        if page.source_hash() != self.source.content_hash() || page.ordinal() != self.state.pages {
            return Err(conflict("validation_probability_source_page").into());
        }
        let maximum = self.source.rules.maximum_frozen_bytes;
        let other = budget(
            maximum,
            &[extra_reserved, self.state.retained_bytes()?, 4096],
        )?;
        let candidate = self.candidate.map_page(
            page,
            budget(
                maximum,
                &[
                    other,
                    self.baseline.calibration().retained_bytes(),
                    self.baseline.retained_bytes(),
                ],
            )?,
            check,
        )?;
        let baseline = self.baseline.map_page(
            page,
            budget(
                maximum,
                &[
                    other,
                    self.candidate.calibration().retained_bytes(),
                    self.candidate.retained_bytes(),
                    candidate.retained_bytes(),
                ],
            )?,
            check,
        )?;
        // The state preparation charges raw rows, mapped rows and both current/staged state itself.
        let page_envelope = size(page, maximum)?
            .checked_sub(size(&page.rows(), maximum)?)
            .ok_or_else(|| conflict("validation_probability_page_encoding"))?;
        let map_envelope = candidate
            .retained_bytes()
            .checked_sub(size(&candidate.rows(), maximum)?)
            .ok_or_else(|| conflict("validation_probability_mapping_encoding"))?
            + baseline
                .retained_bytes()
                .checked_sub(size(&baseline.rows(), maximum)?)
                .ok_or_else(|| conflict("validation_probability_mapping_encoding"))?;
        let held = budget(
            maximum,
            &[
                self.source.reserved,
                self.source.retained,
                extra_reserved,
                self.candidate.calibration().retained_bytes(),
                self.baseline.calibration().retained_bytes(),
                self.candidate.retained_bytes(),
                self.baseline.retained_bytes(),
                page_envelope,
                map_envelope,
                4096,
            ],
        )?;
        let (staged, rows) = self.state.prepare(
            page.rows(),
            [candidate.rows(), baseline.rows()],
            page.content_hash(),
            held,
            check,
        )?;
        let output_bytes = budget(
            maximum,
            &[
                size(&rows, maximum)?,
                rows.capacity() * std::mem::size_of::<ValidationProbabilityEvaluationRow>(),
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
                candidate.retained_bytes(),
                baseline.retained_bytes(),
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
            candidate.content_hash(),
            baseline.content_hash(),
            &rows,
        ))?;
        let result = ValidationProbabilityEvaluationPage {
            version: VERSION,
            source_hash: self.source.content_hash().into(),
            original_page_hash: page.content_hash(),
            original_page_ordinal: page.ordinal(),
            candidate,
            baseline,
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
    ) -> Result<ValidationProbabilityPopulation> {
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
            return Err(conflict("validation_probability_complete_scan").into());
        }
        let reserved = budget(
            self.source.rules.maximum_frozen_bytes,
            &[
                self.source.reserved,
                self.source.retained,
                extra_reserved,
                self.retained_bytes()?
                    .checked_sub(self.state.retained_bytes()?)
                    .ok_or_else(|| conflict("validation_probability_state_budget"))?,
            ],
        )?;
        let purposes = self.state.finish(reserved, check)?;
        let test_reliability = self.state.test_reliability(&purposes)?;
        let mut result = ValidationProbabilityPopulation {
            version: POPULATION_VERSION,
            scan: scan.clone(),
            track: view.original.configuration.track,
            candidate: self.candidate.calibration().component(),
            baseline: self.baseline.calibration().component(),
            candidate_calibration_hash: self.candidate.calibration().content_hash().into(),
            baseline_calibration_hash: self.baseline.calibration().content_hash().into(),
            candidate_mapping_hash: self.candidate.content_hash().into(),
            baseline_mapping_hash: self.baseline.content_hash().into(),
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
        result.content_hash = content_hash(&(POPULATION_VERSION, &result))?;
        check()?;
        Ok(result)
    }
}

/// Only a fully accepted actual scan constructs a population; this is not release qualification.
/// ```compile_fail
/// let _: dx::application::validation_probability_source::ValidationProbabilityPopulation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationProbabilityPopulation {
    version: &'static str,
    scan: ValidationEvaluationScan,
    track: ResearchTrack,
    candidate: ValidationComponent,
    baseline: ValidationComponent,
    candidate_calibration_hash: String,
    baseline_calibration_hash: String,
    candidate_mapping_hash: String,
    baseline_mapping_hash: String,
    purposes: BTreeMap<ValidationEvaluationPurpose, ValidationPurposeProbability>,
    test_reliability: ValidationTestReliability,
    content_hash: String,
}
impl ValidationProbabilityPopulation {
    pub fn pair(&self) -> (ValidationComponent, ValidationComponent) {
        (self.candidate, self.baseline)
    }
    pub fn track(&self) -> ResearchTrack {
        self.track
    }
    pub fn mapping_hashes(&self) -> [&str; 2] {
        [&self.candidate_mapping_hash, &self.baseline_mapping_hash]
    }
    pub fn test_reliability(&self) -> &ValidationTestReliability {
        &self.test_reliability
    }
    pub fn scan(&self) -> &ValidationEvaluationScan {
        &self.scan
    }
    pub fn purposes(&self) -> &BTreeMap<ValidationEvaluationPurpose, ValidationPurposeProbability> {
        &self.purposes
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

/// Per-page actual mapped inputs and all original eligibility facts; not a complete-source metric.
/// ```compile_fail
/// let _: dx::application::validation_probability_source::ValidationProbabilityEvaluationPage<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationProbabilityEvaluationPage<'a> {
    version: &'static str,
    source_hash: String,
    original_page_hash: &'a str,
    original_page_ordinal: usize,
    candidate: ValidationCalibratedPage<'a>,
    baseline: ValidationCalibratedPage<'a>,
    rows: Vec<ValidationProbabilityEvaluationRow>,
    content_hash: String,
    #[serde(skip)]
    output_bytes: usize,
}
impl<'a> ValidationProbabilityEvaluationPage<'a> {
    pub fn rows(&self) -> &[ValidationProbabilityEvaluationRow] {
        &self.rows
    }
    pub fn candidate(&self) -> &ValidationCalibratedPage<'a> {
        &self.candidate
    }
    pub fn baseline(&self) -> &ValidationCalibratedPage<'a> {
        &self.baseline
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
        self.candidate.retained_bytes() + self.baseline.retained_bytes() + self.output_bytes
    }
}
