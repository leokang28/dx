//! Registered orchestration budgets; child domain capacities retain their own rules.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
};
use serde::{Deserialize, Serialize};

pub const HISTORY_VERSION: &str = "m3-history-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryRules {
    pub version: String,
    pub maximum_sessions: usize,
    pub maximum_triggers: usize,
    pub maximum_micro_steps: usize,
    pub plan_page_size: usize,
    pub maximum_request_bytes: usize,
    pub maximum_metadata_bytes: usize,
    pub maximum_day_output_bytes: usize,
}

impl HistoryRules {
    pub fn baseline() -> Self {
        Self {
            version: HISTORY_VERSION.into(),
            maximum_sessions: 63,
            maximum_triggers: 200000,
            maximum_micro_steps: 2000000,
            plan_page_size: 128,
            maximum_request_bytes: 8 * 1024 * 1024,
            maximum_metadata_bytes: 128 * 1024 * 1024,
            maximum_day_output_bytes: 16 * 1024 * 1024,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != HISTORY_VERSION {
            return Err(DomainError::new(
                "version_mismatch",
                "history_rules.version",
                "registered history rule version required",
            ));
        }
        if self != &Self::baseline() {
            return Err(DomainError::invalid(
                "history_rules",
                "capacity changes require a newly registered history version",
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
    fn history_rules_are_complete_registered_and_hash_stable() {
        let rules = HistoryRules::baseline();
        let json = serde_json::to_value(&rules).unwrap();
        let restored: HistoryRules = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored, rules);
        assert_eq!(
            restored.content_hash().unwrap(),
            rules.content_hash().unwrap()
        );
        let mut missing = json.clone();
        missing
            .as_object_mut()
            .unwrap()
            .remove("maximum_micro_steps");
        assert!(serde_json::from_value::<HistoryRules>(missing).is_err());
        let mut unknown = json;
        unknown["sample_candidates"] = serde_json::json!(true);
        assert!(serde_json::from_value::<HistoryRules>(unknown).is_err());
    }

    #[test]
    fn unknown_versions_and_changed_budgets_are_rejected() {
        let mut rules = HistoryRules::baseline();
        rules.version = "m3-history-v2".into();
        assert_eq!(rules.content_hash().unwrap_err().code, "version_mismatch");
        let original = serde_json::to_value(HistoryRules::baseline()).unwrap();
        for field in [
            "maximum_sessions",
            "maximum_triggers",
            "maximum_micro_steps",
            "plan_page_size",
            "maximum_request_bytes",
            "maximum_metadata_bytes",
            "maximum_day_output_bytes",
        ] {
            let mut changed = original.clone();
            changed[field] = serde_json::json!(changed[field].as_u64().unwrap() + 1);
            let rules: HistoryRules = serde_json::from_value(changed).unwrap();
            assert_eq!(
                rules.content_hash().unwrap_err().code,
                "invalid_schema",
                "{field}"
            );
        }
    }
}
