//! Registered future-outcome policies; operational labels are unvalidated analysis coordinates.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
};
use serde::{Deserialize, Serialize};

pub const OUTCOME_VERSION: &str = "m3-outcome-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeRules {
    pub version: String,
    pub validation_status: String,
    pub horizons: Vec<usize>,
    pub weight_policy: String,
    pub anchor_policy: String,
    pub calendar_clock: String,
    pub availability_policy: String,
    pub cash_policy: String,
    pub suspension_policy: String,
    pub delisting_policy: String,
    pub label_basis: String,
    /// One-day wonder requires H1 >= this gain and H3 <= one_day_reversal.
    pub one_day_gain: String,
    pub one_day_reversal: String,
    /// Startup failure requires the H3 analysis-coordinate return <= this value.
    pub startup_failed_return: String,
    pub label_horizon: usize,
    pub anomaly_z: String,
    pub decimal_places: u32,
    pub maximum_members: usize,
    /// Trigger day, a possible later anchor, and ten subsequent sessions.
    pub maximum_source_days: usize,
    pub maximum_path_days: usize,
    pub maximum_observations: usize,
    pub maximum_actions_per_session: usize,
    pub maximum_input_bytes: usize,
    pub maximum_output_bytes: usize,
    pub maximum_source_bytes: usize,
}

impl OutcomeRules {
    pub fn baseline() -> Self {
        Self {
            version: OUTCOME_VERSION.into(),
            validation_status: "unvalidated_research_parameters".into(),
            horizons: vec![1, 3, 5, 10],
            weight_policy: "equal_initial_units".into(),
            anchor_policy: "last_available_close_without_intervening_trade_or_next_close".into(),
            calendar_clock: "exchange_session".into(),
            availability_policy: "mode_availability_preserves_actual_reception".into(),
            cash_policy: "unreinvested_cash_per_pre_action_share".into(),
            suspension_policy: "carry_only_verified".into(),
            delisting_policy: "explicit_settlement_only".into(),
            label_basis: "analysis_price_not_total_return".into(),
            one_day_gain: "0.02".into(),
            one_day_reversal: "0".into(),
            startup_failed_return: "-0.02".into(),
            label_horizon: 3,
            anomaly_z: "3".into(),
            decimal_places: 12,
            maximum_members: 10000,
            maximum_source_days: 12,
            maximum_path_days: 11,
            maximum_observations: 120000,
            maximum_actions_per_session: 64,
            maximum_input_bytes: 128 * 1024 * 1024,
            maximum_output_bytes: 64 * 1024 * 1024,
            maximum_source_bytes: 2 * 1024 * 1024 * 1024,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != OUTCOME_VERSION {
            return Err(DomainError::new(
                "version_mismatch",
                "outcome_rules.version",
                "registered outcome rule version required",
            ));
        }
        if self != &Self::baseline() {
            return Err(DomainError::invalid(
                "outcome_rules",
                "parameter changes require a newly registered outcome version",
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

    #[test]
    fn registered_rules_require_complete_known_fields_and_keep_a_stable_hash() {
        let rules = OutcomeRules::baseline();
        rules.validate().unwrap();
        let json = serde_json::to_value(&rules).unwrap();
        let restored: OutcomeRules = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored, rules);
        assert_eq!(
            restored.content_hash().unwrap(),
            rules.content_hash().unwrap()
        );
        assert_eq!(
            rules.content_hash().unwrap(),
            OutcomeRules::baseline().content_hash().unwrap()
        );

        let mut missing = json.clone();
        missing.as_object_mut().unwrap().remove("anchor_policy");
        assert!(serde_json::from_value::<OutcomeRules>(missing).is_err());
        let mut unknown = json;
        unknown["custom_threshold"] = serde_json::json!("0.1");
        assert!(serde_json::from_value::<OutcomeRules>(unknown).is_err());
    }

    #[test]
    fn unknown_version_is_distinct_from_unregistered_parameters() {
        let mut rules = OutcomeRules::baseline();
        rules.version = "m3-outcome-v2".into();
        rules.one_day_gain = "0.03".into();
        assert_eq!(rules.validate().unwrap_err().code, "version_mismatch");
        assert_eq!(rules.content_hash().unwrap_err().code, "version_mismatch");

        let original = serde_json::to_value(OutcomeRules::baseline()).unwrap();
        for (field, value) in [
            ("one_day_gain", serde_json::json!("0.020")),
            ("startup_failed_return", serde_json::json!("-0.03")),
            ("horizons", serde_json::json!([1, 5, 3, 10])),
            ("maximum_source_days", serde_json::json!(11)),
            (
                "maximum_output_bytes",
                serde_json::json!(64 * 1024 * 1024 + 1),
            ),
        ] {
            let mut changed = original.clone();
            changed[field] = value;
            let rules: OutcomeRules = serde_json::from_value(changed).unwrap();
            assert_eq!(
                rules.validate().unwrap_err().code,
                "invalid_schema",
                "{field}"
            );
            assert_eq!(
                rules.content_hash().unwrap_err().code,
                "invalid_schema",
                "{field}"
            );
        }
    }
}
