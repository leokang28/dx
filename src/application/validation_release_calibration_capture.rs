//! Capture one actual frozen mapping, then release its large fit before complete inventory assembly.
use super::*;
use crate::application::{
    validation_calibration_support::qualify_validation_calibration,
    validation_cohorts::{ValidationEvaluationPurpose, ValidationSideCounts},
    validation_evaluation_pages::ValidationEvaluationScan,
    validation_mapping::ValidationCalibrationMap,
};
use crate::domain::{
    research_request::ResearchTrack, validation_calibration_rule::ValidationCalibrationRule,
    validation_calibration_support::ValidationCalibrationSupport,
    validation_release::ValidationSupportThresholds,
};

const CAPTURE_VERSION: &str = "m4-validation-captured-calibration-v2";

/// Actual source-bound mapping only. Raw fits, JSON and declared hashes cannot construct this proof.
/// ```compile_fail
/// let _: dx::application::validation_release_calibrations::CapturedValidationCalibration = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn alter(p: &mut dx::application::validation_release_calibrations::CapturedValidationCalibration) { p.assessment().eligible_samples = 0; }
/// ```
#[derive(Debug, Serialize)]
pub struct CapturedValidationCalibration {
    version: &'static str,
    scan: ValidationEvaluationScan,
    original_models_hash: String,
    track: ResearchTrack,
    component: ValidationComponent,
    rule: ValidationCalibrationRule,
    calibration_hash: String,
    calibration_input_hash: String,
    mapping_hash: String,
    /// Complete original stage denominators. These are never deduplicated main-Test support.
    purposes: BTreeMap<ValidationEvaluationPurpose, ValidationSideCounts>,
    score_groups: usize,
    pav_blocks: usize,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl CapturedValidationCalibration {
    pub fn capture(
        mapping: &ValidationCalibrationMap<'_, '_>,
        thresholds: &ValidationSupportThresholds,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        let rules = ValidationRules::baseline();
        let original = mapping.calibration();
        let held = space(&[reserved, mapping.retained_bytes(), SCRATCH])?;
        // Reserve the actual group traversal before qualification, without walking it a second time.
        visits = visits
            .checked_add(original.combined_groups().len())
            .filter(|n| *n <= rules.maximum_visits)
            .ok_or_else(|| capacity("validation_release_calibration_group_visits"))?;
        let qualified = qualify_validation_calibration(original, thresholds, &rules, held, check)?;
        // The fit is already included in the qualification's retained original body.
        let rule = ValidationCalibrationRule::capture(
            original.fit(),
            qualified.assessment(),
            visits,
            held + qualified.retained_bytes() - original.fit().retained_bytes(),
            check,
        )?;
        visits = rule.reference_visits();
        let held = space(&[held, rule.retained_bytes()])?;
        let metadata = size(
            &(
                original.scan(),
                original.original_models_hash(),
                original.fit().original_policy(),
                original.purposes(),
                qualified.assessment(),
                original.content_hash(),
                original.calibration_input_hash(),
                original.fit().content_hash(),
                mapping.content_hash(),
            ),
            rules.maximum_frozen_bytes,
        )?;
        space(&[
            held,
            qualified.retained_bytes(),
            metadata,
            metadata,
            metadata,
            metadata,
            SCRATCH,
        ])?;
        tick(&mut visits, check)?;
        let mut result = Self {
            version: CAPTURE_VERSION,
            scan: original.scan().clone(),
            original_models_hash: original.original_models_hash().into(),
            track: original.track(),
            component: original.component(),
            rule,
            calibration_hash: original.content_hash().into(),
            calibration_input_hash: original.calibration_input_hash().into(),
            mapping_hash: mapping.content_hash().into(),
            purposes: original.purposes().clone(),
            score_groups: original.fit().groups().len(),
            pav_blocks: original.fit().blocks().len(),
            content_hash: String::new(),
            retained: 0,
            visits: 0,
        };
        let output = size(&result, rules.maximum_frozen_bytes)?;
        space(&[
            held,
            qualified.retained_bytes(),
            output,
            output,
            output,
            SCRATCH,
        ])?;
        tick(&mut visits, check)?;
        result.content_hash = content_hash(&(CAPTURE_VERSION, &result))?;
        result.retained = space(&[output, SCRATCH])?;
        space(&[reserved, result.retained])?;
        result.visits = visits;
        check()?;
        Ok(result)
    }
    pub fn scan(&self) -> &ValidationEvaluationScan {
        &self.scan
    }
    pub fn original_models_hash(&self) -> &str {
        &self.original_models_hash
    }
    pub fn track(&self) -> ResearchTrack {
        self.track
    }
    pub fn component(&self) -> ValidationComponent {
        self.component
    }
    pub fn original_policy(&self) -> &ComparisonTriggerPolicy {
        self.rule.original_policy()
    }
    pub fn calibration_hash(&self) -> &str {
        &self.calibration_hash
    }
    pub fn calibration_input_hash(&self) -> &str {
        &self.calibration_input_hash
    }
    pub fn numeric_fit_hash(&self) -> &str {
        self.rule.numeric_fit_hash()
    }
    pub fn mapping_hash(&self) -> &str {
        &self.mapping_hash
    }
    pub fn purposes(&self) -> &BTreeMap<ValidationEvaluationPurpose, ValidationSideCounts> {
        &self.purposes
    }
    pub fn score_groups(&self) -> usize {
        self.score_groups
    }
    pub fn pav_blocks(&self) -> usize {
        self.pav_blocks
    }
    pub fn assessment(&self) -> &ValidationCalibrationSupport {
        self.rule.assessment()
    }
    pub fn rule(&self) -> &ValidationCalibrationRule {
        &self.rule
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}
