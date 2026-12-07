//! Registered comparison budgets and learner policy; no data-driven defaults.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    research_request::{ResearchComparison, ResearchResponse, ResearchTarget},
    state_numeric::number,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

pub const COMPARISON_VERSION: &str = "m4-baseline-comparison-v2";

pub(super) fn normalized_target(target: &ResearchTarget) -> Result<ResearchTarget> {
    target.validate()?;
    let mut result = target.clone();
    if let ResearchResponse::Binary { threshold, .. } = &mut result.response {
        *threshold = number(threshold)?.normalize().to_string();
    }
    Ok(result)
}

fn legacy_feature_columns() -> usize {
    // Decode an explicit v1 payload with its original bound; never grant the v2 bound.
    // A v2 payload missing this policy also fails exact baseline validation below.
    48
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonRules {
    pub version: String,
    pub maximum_samples: usize,
    pub batch_size: usize,
    pub maximum_batches: usize,
    pub statistics_batch_size: usize,
    pub maximum_statistics_batches: usize,
    pub maximum_work_units: usize,
    /// Columns in a single learner. Disjoint baselines need a larger shared inventory.
    pub maximum_features: usize,
    #[serde(default = "legacy_feature_columns")]
    pub maximum_feature_columns: usize,
    pub maximum_request_bytes: usize,
    pub maximum_frozen_bytes: usize,
    pub maximum_source_bytes: usize,
    pub maximum_batch_bytes: usize,
    pub maximum_sample_bytes: usize,
    pub momentum_sessions: [usize; 2],
    pub variance_sessions: usize,
    pub amount_baseline_sessions: usize,
    /// Mean-square loss plus lambda * sum(beta squared); intercept unpenalized.
    pub penalties: [String; 3],
    pub learner: String,
    pub numeric_policy: String,
    pub decimal_places: u32,
    pub residual_absolute_tolerance: String,
    pub residual_relative_tolerance: String,
    /// Engineering gates, never proof of statistical sufficiency.
    pub minimum_training_samples: usize,
    pub minimum_tuning_samples: usize,
    pub minimum_training_groups: usize,
    pub minimum_tuning_groups: usize,
}

impl ComparisonRules {
    pub fn baseline() -> Self {
        Self {
            version: COMPARISON_VERSION.into(),
            maximum_samples: 65536,
            batch_size: 128,
            maximum_batches: 512,
            statistics_batch_size: 256,
            maximum_statistics_batches: 256,
            maximum_work_units: 776,
            maximum_features: 48,
            maximum_feature_columns: 64,
            maximum_request_bytes: 8 * 1024 * 1024,
            maximum_frozen_bytes: 128 * 1024 * 1024,
            maximum_source_bytes: 2 * 1024 * 1024 * 1024,
            maximum_batch_bytes: 128 * 1024 * 1024,
            maximum_sample_bytes: 1024 * 1024,
            momentum_sessions: [5, 20],
            variance_sessions: 20,
            amount_baseline_sessions: 20,
            penalties: ["0.001".into(), "0.01".into(), "0.1".into()],
            learner: "mean_square_l2_unpenalized_intercept_v1".into(),
            numeric_policy: "checked_decimal_product_division_ties_even_v1".into(),
            decimal_places: 12,
            residual_absolute_tolerance: "0.00000001".into(),
            residual_relative_tolerance: "0.00000001".into(),
            minimum_training_samples: 32,
            minimum_tuning_samples: 8,
            minimum_training_groups: 3,
            minimum_tuning_groups: 2,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != COMPARISON_VERSION {
            return Err(DomainError::new(
                "version_mismatch",
                "comparison_rules.version",
                "registered comparison version required",
            ));
        }
        if self != &Self::baseline() {
            return Err(DomainError::invalid(
                "comparison_rules",
                "budget, feature window or learner changes require a new registered version",
            ));
        }
        Ok(())
    }

    pub fn content_hash(&self) -> Result<String> {
        self.validate()?;
        content_hash(self)
    }
}

/// Exact score or outcome-event threshold. Neither is a calibrated probability.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonThreshold {
    pub comparison: ResearchComparison,
    pub threshold: String,
}
impl ComparisonThreshold {
    pub fn matches(&self, value: &str) -> Result<bool> {
        let value = number(value)?;
        let threshold = self.value()?;
        Ok(match self.comparison {
            ResearchComparison::Gt => value > threshold,
            ResearchComparison::Ge => value >= threshold,
            ResearchComparison::Lt => value < threshold,
            ResearchComparison::Le => value <= threshold,
        })
    }

    pub fn value(&self) -> Result<Decimal> {
        number(&self.threshold)
            .map_err(|e| DomainError::new(&e.code, "comparison_threshold", &e.reason))
    }

    pub fn normalized(&self) -> Result<Self> {
        Ok(Self {
            comparison: self.comparison,
            threshold: self.value()?.normalize().to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{research_capabilities::ResearchBaseline, research_rules::ResearchRules};

    #[test]
    fn comparison_registered_budgets_preserve_full_research_population_and_m1_capacity() {
        let rules = ComparisonRules::baseline();
        rules.validate().unwrap();
        let original = ResearchRules::baseline();
        assert_eq!(rules.maximum_samples, original.maximum_samples);
        assert_eq!(rules.batch_size, original.batch_size);
        assert_eq!(
            rules.maximum_batches,
            rules.maximum_samples.div_ceil(rules.batch_size)
        );
        assert_eq!(
            rules.maximum_statistics_batches,
            rules.maximum_samples.div_ceil(rules.statistics_batch_size)
        );
        assert_eq!(rules.statistics_batch_size, 2 * rules.batch_size);
        assert_eq!(
            rules.maximum_work_units,
            rules.maximum_statistics_batches
                + ResearchBaseline::ALL.len()
                + rules.maximum_batches
                + 1
        );
        assert!(rules.maximum_work_units <= 1024);
        assert_eq!(rules.maximum_frozen_bytes, original.maximum_frozen_bytes);
        assert_eq!(rules.maximum_source_bytes, original.maximum_source_bytes);
    }

    #[test]
    fn comparison_rules_cannot_change_omit_or_inject_any_registered_policy() {
        let original = serde_json::to_value(ComparisonRules::baseline()).unwrap();
        for (field, value) in original.as_object().unwrap() {
            let mut changed = original.clone();
            changed[field] = match value {
                serde_json::Value::String(s) => serde_json::json!(format!("{s}-changed")),
                serde_json::Value::Number(n) => serde_json::json!(n.as_u64().unwrap() + 1),
                serde_json::Value::Array(a) => {
                    let mut a = a.clone();
                    a.swap(0, 1);
                    serde_json::json!(a)
                }
                _ => panic!("unexpected registered policy type"),
            };
            assert!(
                serde_json::from_value::<ComparisonRules>(changed)
                    .unwrap()
                    .validate()
                    .is_err(),
                "{field}"
            );
            let mut missing = original.clone();
            missing.as_object_mut().unwrap().remove(field);
            if field == "maximum_feature_columns" {
                // The v1 decoding default must not make an incomplete v2 policy executable.
                let restored: ComparisonRules = serde_json::from_value(missing).unwrap();
                assert!(restored.validate().is_err());
                continue;
            }
            assert!(
                serde_json::from_value::<ComparisonRules>(missing).is_err(),
                "{field}"
            );
        }
        let mut unknown = original;
        unknown["drop_difficult_models"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ComparisonRules>(unknown).is_err());
    }

    #[test]
    fn comparison_threshold_keeps_all_exact_digits_and_rejects_float_notation() {
        let threshold = |s: &str| ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: s.into(),
        };
        for s in [
            "0.0000000000000000000000000001",
            "79228162514264337593543950335",
            "-0.5000",
            "2",
        ] {
            let t = threshold(s);
            assert_eq!(t.value().unwrap(), t.normalized().unwrap().value().unwrap());
            assert_eq!(t.threshold, s);
        }
        for s in [
            "NaN",
            "1e-3",
            "+1",
            "01",
            "1.",
            " 1",
            "0.00000000000000000000000000001",
            "79228162514264337593543950336",
        ] {
            assert!(threshold(s).value().is_err(), "{s}");
        }
        assert!(
            serde_json::from_value::<ComparisonThreshold>(
                serde_json::json!({"comparison":"ge","threshold":0.5})
            )
            .is_err()
        );
    }
}
