//! Registered preparation budgets; changing any bound requires a new rule version.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
};
use serde::{Deserialize, Serialize};

pub const RESEARCH_VERSION: &str = "m4-experiment-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchRules {
    pub version: String,
    pub maximum_histories: usize,
    pub maximum_sessions: usize,
    pub maximum_samples: usize,
    pub batch_size: usize,
    pub maximum_batches: usize,
    pub maximum_member_references: usize,
    pub maximum_lineage_snapshots: usize,
    pub maximum_lineage_parent_references: usize,
    pub maximum_time_block_references: usize,
    pub maximum_request_bytes: usize,
    pub maximum_frozen_bytes: usize,
    /// Cumulative source transfer, separate from the retained frozen index.
    pub maximum_source_bytes: usize,
    pub maximum_batch_bytes: usize,
    pub maximum_sample_bytes: usize,
    pub maximum_outcome_versions: usize,
    pub maximum_embargo_sessions: usize,
    pub minimum_time_block_sessions: usize,
    pub maximum_time_block_sessions: usize,
}

impl ResearchRules {
    pub fn baseline() -> Self {
        Self {
            version: RESEARCH_VERSION.into(),
            maximum_histories: 16,
            maximum_sessions: 252,
            maximum_samples: 65536,
            batch_size: 128,
            maximum_batches: 512,
            maximum_member_references: 2000000,
            maximum_lineage_snapshots: 65536,
            maximum_lineage_parent_references: 2000000,
            maximum_time_block_references: 2000000,
            maximum_request_bytes: 8 * 1024 * 1024,
            maximum_frozen_bytes: 128 * 1024 * 1024,
            maximum_source_bytes: 2 * 1024 * 1024 * 1024,
            maximum_batch_bytes: 128 * 1024 * 1024,
            maximum_sample_bytes: 1024 * 1024,
            maximum_outcome_versions: 65536,
            maximum_embargo_sessions: 20,
            minimum_time_block_sessions: 1,
            maximum_time_block_sessions: 63,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.version != RESEARCH_VERSION {
            return Err(DomainError::new(
                "version_mismatch",
                "research_rules.version",
                "registered research rule version required",
            ));
        }
        if self != &Self::baseline() {
            return Err(DomainError::invalid(
                "research_rules",
                "budget changes require a newly registered research version",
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
    fn registered_budget_fits_existing_m1_unit_capacity() {
        let rules = ResearchRules::baseline();
        rules.validate().unwrap();
        assert_eq!(rules.maximum_samples.div_ceil(rules.batch_size), 512);
        assert_eq!(rules.maximum_batches + 1, 513);
        assert!(rules.maximum_batches + 1 < 1024);
        let json = serde_json::to_value(&rules).unwrap();
        let restored: ResearchRules = serde_json::from_value(json).unwrap();
        assert_eq!(restored, rules);
        assert_eq!(
            restored.content_hash().unwrap(),
            rules.content_hash().unwrap()
        );
    }

    #[test]
    fn same_version_cannot_change_or_omit_any_budget() {
        let original = serde_json::to_value(ResearchRules::baseline()).unwrap();
        for (field, value) in original.as_object().unwrap() {
            if let Some(value) = value.as_u64() {
                let mut changed = original.clone();
                changed[field] = serde_json::json!(value + 1);
                let changed: ResearchRules = serde_json::from_value(changed).unwrap();
                assert_eq!(changed.validate().unwrap_err().field, "research_rules");
                let mut missing = original.clone();
                missing.as_object_mut().unwrap().remove(field);
                assert!(serde_json::from_value::<ResearchRules>(missing).is_err());
            }
        }
        let mut unknown = ResearchRules::baseline();
        unknown.version = "m4-experiment-v2".into();
        assert_eq!(unknown.content_hash().unwrap_err().code, "version_mismatch");
        let mut injected = original;
        injected["sample_successes_only"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ResearchRules>(injected).is_err());
    }
}
