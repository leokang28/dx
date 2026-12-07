//! Complete frozen Calibration content. Consistency is not physical publication authority.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_preparation_document::{
        array, decode::decode_single_tree, hash, keys, number, root, string, tree_space,
    },
    validation_registered_sources::RegistrationSourceCheck,
};
use crate::domain::{
    comparison_rules::ComparisonRules,
    comparison_trigger::ComparisonTriggerPolicy,
    episode_contract::digest,
    state_inputs::conflict,
    validation_calibration_rule::ValidationCalibrationRule,
    validation_calibration_support::assess_calibration_support,
    validation_mapping::ValidationPavMap,
    validation_pav::{ValidationPavFit, restoration::restore_validation_pav},
    validation_release::ValidationSupportThresholds,
    validation_rules::ValidationRules,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const VERSION: &str = "m4-validation-calibration-preparation-v1";
const POPULATION: &str = "m4-validation-calibration-population-v1";
const CAPTURE: &str = "m4-validation-captured-calibration-v2";
const MAPPING: &str = "m4-validation-calibrated-page-v1";
const SCRATCH: usize = 65536;
#[path = "validation_calibration_document_counts.rs"]
mod counts;
#[path = "validation_calibration_document_references.rs"]
mod references;

/// Holds every original field and a checked numeric fit. It cannot provide an actual
/// Calibration population, source proof, receipt, writing lease or release qualification.
/// ```compile_fail
/// let _: dx::application::validation_calibration_document::ValidationCalibrationDocument = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// use dx::application::{validation_calibration_document::ValidationCalibrationDocument,
/// validation_evaluation_source::ValidationEvaluationSource, validation_mapping::ValidationCalibrationMap};
/// fn bypass(source: &ValidationEvaluationSource<'_>, document: &ValidationCalibrationDocument) {
///     let _ = ValidationCalibrationMap::new(source, document, 0, &|| Ok(()));
/// }
/// ```
#[derive(Debug)]
pub struct ValidationCalibrationDocument {
    content: Value,
    numeric: ValidationPavFit,
    retained: usize,
}
impl ValidationCalibrationDocument {
    pub fn decode(
        content: String,
        expected_hash: &str,
        canonical_bytes: usize,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        if !digest(expected_hash) || canonical_bytes == 0 {
            return Err(conflict("validation_calibration_document_identity").into());
        }
        let value = decode_single_tree(&content, reserved, check)?;
        let tree = tree_space(&value, check)?;
        let held = space(&[reserved, content.capacity(), tree, SCRATCH])?;
        if size(&value, ValidationRules::baseline().maximum_frozen_bytes)? != canonical_bytes {
            return Err(conflict("validation_calibration_document_size").into());
        }
        let numeric = verify(&value, expected_hash, held, check)?;
        let retained = space(&[tree, numeric.retained_bytes(), SCRATCH])?;
        space(&[reserved, content.capacity(), retained])?;
        check()?;
        Ok(Self {
            content: value,
            numeric,
            retained,
        })
    }
    /// Validate all actual selected observations and groups before returning their original
    /// population. The caller supplies a complete collector/scan from actual original inputs;
    /// neither this operation nor its return value attests the Calibration's own publication.
    /// `reserved` counts other objects, excluding this document and the collector/source.
    pub fn restore_population(
        self,
        collector: &super::validation_calibration::ValidationCalibrationCollector<'_, '_>,
        scan: &super::validation_evaluation_pages::ValidationEvaluationScan,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<(
        Value,
        super::validation_calibration::ValidationCalibrationPopulation,
        usize,
    )> {
        let tree = self.retained - self.numeric.retained_bytes();
        let calibration = collector.restore_frozen(
            scan,
            self.numeric,
            &self.content["calibration"],
            space(&[reserved, tree])?,
            check,
        )?;
        let retained = space(&[tree, calibration.retained_bytes()])?;
        space(&[reserved, collector.retained_bytes(), retained])?;
        check()?;
        Ok((self.content, calibration, retained))
    }
    pub fn content(&self) -> &Value {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        self.content["content_hash"]
            .as_str()
            .expect("verified root")
    }
    /// Numeric consistency alone never establishes where these observations came from.
    pub fn numeric(&self) -> &ValidationPavFit {
        &self.numeric
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn complete<T: for<'a> Deserialize<'a> + Serialize>(v: &Value) -> Result<T> {
    let result =
        T::deserialize(v).map_err(|_| conflict("validation_calibration_document_shape"))?;
    if serde_json::to_value(&result)
        .map_err(|_| conflict("validation_calibration_document_shape"))?
        != *v
    {
        return Err(conflict("validation_calibration_document_shape").into());
    }
    Ok(result)
}
fn require_hash(v: &Value) -> Result<&str> {
    let s = string(v)?;
    if !digest(s) {
        return Err(conflict("validation_calibration_document_root").into());
    }
    Ok(s)
}
fn policy(v: &Value) -> Result<ComparisonTriggerPolicy> {
    let result = ComparisonTriggerPolicy::new(
        &complete(&v["target"])?,
        &complete(&v["score_threshold"])?,
        complete::<Option<_>>(&v["outcome_event"])?.as_ref(),
        &ComparisonRules::baseline(),
    )?;
    if serde_json::to_value(&result)
        .map_err(|_| conflict("validation_calibration_document_policy"))?
        != *v
    {
        return Err(conflict("validation_calibration_document_policy").into());
    }
    Ok(result)
}
fn verify(
    v: &Value,
    expected: &str,
    held: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationPavFit> {
    keys(
        v,
        &[
            "version",
            "protocol_id",
            "source_index",
            "statistics_hash",
            "plan_hash",
            "unit_ordinal",
            "unit_hash",
            "input",
            "calibration",
            "captured",
            "content_hash",
        ],
    )?;
    if v["version"] != VERSION || string(&v["content_hash"])? != expected {
        return Err(conflict("validation_calibration_document_version").into());
    }
    let cal = &v["calibration"];
    keys(
        cal,
        &[
            "version",
            "scan",
            "original_models_hash",
            "track",
            "component",
            "purposes",
            "fitting",
            "content_hash",
        ],
    )?;
    keys(
        &cal["fitting"],
        &["input_hash", "combined_groups", "numeric"],
    )?;
    if cal["version"] != POPULATION {
        return Err(conflict("validation_calibration_document_population").into());
    }
    let _: crate::domain::research_request::ResearchTrack = complete(&cal["track"])?;
    let _: crate::domain::validation_scope::ValidationComponent = complete(&cal["component"])?;
    require_hash(&cal["original_models_hash"])?;
    require_hash(&cal["fitting"]["input_hash"])?;
    references::verify(v, check)?;
    let p = policy(&cal["fitting"]["numeric"]["original_policy"])?;
    if v["input"]["comparison"]["rule_hash"]
        != cal["fitting"]["numeric"]["original_policy"]["rules_hash"]
    {
        return Err(conflict("validation_calibration_document_original_rules").into());
    }
    let numeric = restore_validation_pav(
        &cal["fitting"]["numeric"],
        &p,
        &ValidationRules::baseline(),
        held,
        check,
    )?;
    let held = space(&[held, numeric.retained_bytes(), SCRATCH])?;
    let groups = counts::verify(cal, &numeric, check)?;
    let population_root = hash(
        &(
            POPULATION,
            &cal["scan"],
            &cal["original_models_hash"],
            &cal["track"],
            &cal["component"],
            &cal["purposes"],
            &cal["fitting"]["input_hash"],
            numeric.content_hash(),
        ),
        check,
    )?;
    if cal["content_hash"] != population_root {
        return Err(conflict("validation_calibration_document_population_root").into());
    }
    let captured = &v["captured"];
    keys(
        captured,
        &[
            "version",
            "scan",
            "original_models_hash",
            "track",
            "component",
            "rule",
            "calibration_hash",
            "calibration_input_hash",
            "mapping_hash",
            "purposes",
            "score_groups",
            "pav_blocks",
            "content_hash",
        ],
    )?;
    for field in [
        "scan",
        "original_models_hash",
        "track",
        "component",
        "purposes",
    ] {
        check()?;
        if captured[field] != cal[field] {
            return Err(conflict("validation_calibration_document_capture_identity").into());
        }
    }
    if captured["calibration_hash"] != cal["content_hash"]
        || captured["calibration_input_hash"] != cal["fitting"]["input_hash"]
        || number(&captured["score_groups"])? != numeric.groups().len()
        || number(&captured["pav_blocks"])? != numeric.blocks().len()
    {
        return Err(conflict("validation_calibration_document_capture_counts").into());
    }
    let thresholds: ValidationSupportThresholds =
        complete(&captured["rule"]["assessment"]["thresholds"])?;
    let assessment =
        assess_calibration_support(&numeric, groups, &thresholds, &ValidationRules::baseline())?;
    let rule = ValidationCalibrationRule::capture(
        &numeric,
        &assessment,
        0,
        held - numeric.retained_bytes(),
        check,
    )?;
    if serde_json::to_value(&rule)
        .map_err(|_| conflict("validation_calibration_document_complete_support"))?
        != captured["rule"]
    {
        return Err(conflict("validation_calibration_document_complete_support").into());
    }
    let map = ValidationPavMap::new(
        &numeric,
        &ValidationRules::baseline(),
        held - numeric.retained_bytes() + rule.retained_bytes(),
        check,
    )?;
    let mapped_root = hash(
        &(
            MAPPING,
            &cal["scan"]["source_hash"],
            &cal["content_hash"],
            &cal["component"],
            map.content_hash(),
        ),
        check,
    )?;
    if captured["mapping_hash"] != mapped_root {
        return Err(conflict("validation_calibration_document_mapping").into());
    }
    root(captured, CAPTURE, check)?;
    let actual_root = hash(
        &(
            VERSION,
            &v["protocol_id"],
            number(&v["source_index"])?,
            &v["statistics_hash"],
            &v["plan_hash"],
            number(&v["unit_ordinal"])?,
            &v["unit_hash"],
            &v["input"],
            &cal["content_hash"],
            &captured["content_hash"],
        ),
        check,
    )?;
    if actual_root != expected {
        return Err(conflict("validation_calibration_document_preparation_root").into());
    }
    check()?;
    Ok(numeric)
}

#[cfg(test)]
#[path = "validation_calibration_document_tests.rs"]
mod tests;
