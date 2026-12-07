//! Registered validation policies; experiment-specific release thresholds are separate.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
};
use serde::{Deserialize, Serialize};

pub const VALIDATION_VERSION: &str = "m4-research-validation-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationRules {
    pub version: String,
    /// Per original experiment, with a separate cumulative protocol limit.
    pub maximum_samples: usize,
    pub maximum_total_samples: usize,
    pub maximum_scenarios: usize,
    pub maximum_main_folds: usize,
    pub maximum_hypotheses: usize,
    pub batch_size: usize,
    /// Joint admission limits, not a promise that every maximum fits one plan.
    pub maximum_work_units: usize,
    pub maximum_visits: usize,
    pub maximum_request_bytes: usize,
    pub maximum_frozen_bytes: usize,
    pub maximum_source_bytes: usize,
    pub numeric_policy: String,
    pub decimal_places: u32,
    pub probability_policy: String,
    pub probability_decimal_places: u32,
    pub calibration_policy: String,
    pub ranking_policy: String,
    pub reliability_bins: usize,
    pub logarithm_policy: String,
    pub logarithm_scale: u32,
    pub maximum_logarithm_reductions: u32,
    pub maximum_logarithm_terms: usize,
    pub maximum_logarithm_product_digits: usize,
    /// Absolute i128 endpoint coefficient is bounded by this times 10^scale.
    pub maximum_logarithm_endpoint_multiplier: u32,
    /// Internal wide-division denominator is bounded by this times 10^scale.
    pub maximum_logarithm_denominator_multiplier: u32,
    pub bootstrap_policy: String,
    pub bootstrap_replicates: usize,
    pub bootstrap_batch_size: usize,
    pub interval_policy: String,
    /// Integer Monte Carlo/Holm ratios; display precision cannot decide a test.
    pub p_value_policy: String,
    /// Engineering minima only. They do not establish independence or validity.
    pub minimum_samples: usize,
    pub minimum_groups: usize,
    pub minimum_positive_samples: usize,
    pub minimum_negative_samples: usize,
}

impl ValidationRules {
    pub fn baseline() -> Self {
        Self {
            version: VALIDATION_VERSION.into(),
            maximum_samples: 65_536,
            maximum_total_samples: 262_144,
            maximum_scenarios: 16,
            maximum_main_folds: 8,
            maximum_hypotheses: 64,
            batch_size: 128,
            maximum_work_units: 1024,
            maximum_visits: 1 << 28,
            maximum_request_bytes: 8 * 1024 * 1024,
            maximum_frozen_bytes: 128 * 1024 * 1024,
            maximum_source_bytes: 2 * 1024 * 1024 * 1024,
            numeric_policy: "checked_decimal_product_division_ties_even_v1".into(),
            decimal_places: 12,
            probability_policy: "pav_probability_q12_ties_even_v1".into(),
            probability_decimal_places: 12,
            calibration_policy: "equal_score_weighted_pav_left_step_v1".into(),
            ranking_policy: "tied_group_noninterpolated_ap_v1".into(),
            reliability_bins: 10,
            logarithm_policy: "bounded_scaled_integer_log_interval_v1".into(),
            logarithm_scale: 28,
            maximum_logarithm_reductions: 94,
            maximum_logarithm_terms: 256,
            maximum_logarithm_product_digits: 62,
            maximum_logarithm_endpoint_multiplier: 128,
            maximum_logarithm_denominator_multiplier: 513,
            bootstrap_policy: "combined_group_bootstrap_1024_v1".into(),
            bootstrap_replicates: 1024,
            bootstrap_batch_size: 32,
            interval_policy: "exact_tail_nearest_rank_v1".into(),
            p_value_policy: "integer_ratio_monte_carlo_holm_v1".into(),
            minimum_samples: 64,
            minimum_groups: 20,
            minimum_positive_samples: 16,
            minimum_negative_samples: 16,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != VALIDATION_VERSION {
            return Err(DomainError::new(
                "version_mismatch",
                "validation_rules.version",
                "registered validation rule version required",
            ));
        }
        if self != &Self::baseline() {
            return Err(DomainError::invalid(
                "validation_rules",
                "budget, numerical or statistical policy changes require a new registered version",
            ));
        }
        Ok(())
    }

    pub fn content_hash(&self) -> Result<String> {
        self.validate()?;
        content_hash(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{comparison_rules::ComparisonRules, research_rules::ResearchRules};
    use serde_json::{Value, json};

    #[test]
    fn validation_rules_preserve_registered_identity_and_required_fields() {
        let rules = ValidationRules::baseline();
        rules.validate().unwrap();
        let wire = serde_json::to_string(&rules).unwrap();
        let restored: ValidationRules = serde_json::from_str(&wire).unwrap();
        assert_eq!(restored, rules);
        assert_eq!(
            restored.content_hash().unwrap(),
            rules.content_hash().unwrap()
        );
        // Frozen public rule identity; changing baseline() under v1 must fail.
        assert_eq!(
            rules.content_hash().unwrap(),
            "06dd58754fedd7c0935f88d8fe5520203a377a9c386fbb40c6aa3be3b9879cfc"
        );
        let original = serde_json::to_value(rules).unwrap();
        for field in original.as_object().unwrap().keys() {
            let mut missing = original.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<ValidationRules>(missing).is_err(),
                "{field}"
            );
            let mut null = original.clone();
            null[field] = Value::Null;
            assert!(
                serde_json::from_value::<ValidationRules>(null).is_err(),
                "{field}"
            );
        }
        let mut injected = original;
        injected["family_alpha"] = json!("0.05");
        assert!(serde_json::from_value::<ValidationRules>(injected).is_err());
    }

    #[test]
    fn validation_rules_reject_changed_versions_algorithms_and_every_bound() {
        let original = serde_json::to_value(ValidationRules::baseline()).unwrap();
        for (field, value) in original.as_object().unwrap() {
            let alternatives = match value {
                Value::String(s) => vec![json!(format!("{s}-changed")), json!("")],
                Value::Number(n) => vec![
                    json!(n.as_u64().unwrap() + 1),
                    json!(n.as_u64().unwrap() - 1),
                    json!(0),
                    json!(-1),
                    json!(0.5),
                    json!(u64::MAX),
                ],
                _ => panic!("unexpected registered field type"),
            };
            for replacement in alternatives {
                let mut changed = original.clone();
                changed[field] = replacement;
                if let Ok(changed) = serde_json::from_value::<ValidationRules>(changed) {
                    let error = changed.validate().unwrap_err();
                    assert_eq!(
                        error.code,
                        if field == "version" {
                            "version_mismatch"
                        } else {
                            "invalid_schema"
                        },
                        "{field}"
                    );
                    assert!(changed.content_hash().is_err(), "{field}");
                }
            }
        }
    }

    #[test]
    fn validation_rules_keep_original_limits_and_bounded_integer_log_geometry() {
        let rules = ValidationRules::baseline();
        let research = ResearchRules::baseline();
        let comparison = ComparisonRules::baseline();
        assert_eq!(rules.maximum_samples, research.maximum_samples);
        assert_eq!(rules.maximum_samples, comparison.maximum_samples);
        assert_eq!(rules.batch_size, comparison.batch_size);
        assert_eq!(rules.maximum_request_bytes, research.maximum_request_bytes);
        assert_eq!(rules.maximum_frozen_bytes, comparison.maximum_frozen_bytes);
        assert_eq!(rules.maximum_source_bytes, comparison.maximum_source_bytes);
        assert_eq!(rules.numeric_policy, comparison.numeric_policy);
        assert_eq!(rules.decimal_places, comparison.decimal_places);
        assert_eq!(rules.maximum_work_units, 1024);
        assert!(comparison.maximum_work_units <= rules.maximum_work_units);
        assert_eq!(rules.bootstrap_replicates % rules.bootstrap_batch_size, 0);
        assert_eq!(rules.bootstrap_replicates / rules.bootstrap_batch_size, 32);
        // The later plan must enforce the joint limit, not add each maximum.
        assert!(rules.maximum_total_samples.div_ceil(rules.batch_size) > rules.maximum_work_units);

        let scale = 10_i128.checked_pow(rules.logarithm_scale).unwrap();
        let endpoint = i128::from(rules.maximum_logarithm_endpoint_multiplier)
            .checked_mul(scale)
            .unwrap();
        assert!(endpoint > (1_i128 << 96) - 1);
        assert!(endpoint.checked_mul(endpoint).is_none());
        assert!(2 * endpoint.to_string().len() <= rules.maximum_logarithm_product_digits);
        let denominator = u128::from(rules.maximum_logarithm_denominator_multiplier)
            .checked_mul(scale as u128)
            .unwrap();
        assert!(denominator.checked_mul(10).is_some());
        let reduction = 1_i128
            .checked_shl(rules.maximum_logarithm_reductions)
            .unwrap();
        assert!(reduction / 2 < scale && scale <= reduction);
        assert_eq!(rules.maximum_logarithm_terms, 256);
        assert!(rules.probability_decimal_places < rules.logarithm_scale);
    }
}
