//! Registered research baseline, not a calibrated probability or causal model.
use super::{
    error::{DomainError, Result},
    news_rules::EventKind,
    policy::content_hash,
};
use serde::{Deserialize, Serialize};

pub const MEMBER_RULE_VERSION: &str = "m2-member-v1";
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberRules {
    pub version: String,
    pub validation_sessions: u16,
    pub minimum_observations: u16,
    pub minimum_peers: u16,
    pub reference_cap: u16,
    pub reference_order: String,
    pub member_max_age_sessions: u16,
    pub core_news_kinds: Vec<EventKind>,
    pub correlation_cutoff: String,
    pub null_tail_cutoff: String,
    pub null_replicates: u16,
    pub null_block_sessions: u16,
    pub null_seed: u64,
    pub null_method: String,
    pub max_candidates: usize,
    pub pair_products_budget: u64,
    pub compute_seconds_budget: u16,
    pub numeric_contract: String,
}
impl MemberRules {
    pub fn baseline() -> Self {
        Self {
            version: MEMBER_RULE_VERSION.into(),
            validation_sessions: 20,
            minimum_observations: 20,
            minimum_peers: 3,
            reference_cap: 8,
            reference_order: "freeze_amount_desc_security_asc".into(),
            member_max_age_sessions: 20,
            core_news_kinds: vec![
                EventKind::Order,
                EventKind::Earnings,
                EventKind::CapacityProduct,
            ],
            correlation_cutoff: "0.6".into(),
            null_tail_cutoff: "0.05".into(),
            null_replicates: 999,
            null_block_sessions: 5,
            null_seed: 20261119,
            null_method: "independent_security_block_permutation_max_positive_correlation".into(),
            max_candidates: 10000,
            pair_products_budget: 250_000_000,
            compute_seconds_budget: 30,
            numeric_contract: "half_even_12dp".into(),
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.version != MEMBER_RULE_VERSION {
            return Err(DomainError::invalid(
                "rule_version",
                "unsupported member rule version",
            ));
        }
        if self != &Self::baseline() {
            return Err(DomainError::new(
                "context_conflict",
                "rules",
                "registered rule version content differs",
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
    fn registered_member_rules_reject_silent_research_changes() {
        let baseline = MemberRules::baseline();
        baseline.validate().unwrap();
        assert_eq!(
            baseline.content_hash().unwrap(),
            "c0ea0986c3618a6ae09a285689c36112a1348d64aff051eae9504f50e5b96924"
        );
        let value = serde_json::to_value(&baseline).unwrap();
        assert_eq!(
            serde_json::from_value::<MemberRules>(value.clone())
                .unwrap()
                .content_hash()
                .unwrap(),
            baseline.content_hash().unwrap()
        );
        for (key, bad) in [
            ("version", serde_json::json!("unknown")),
            ("validation_sessions", serde_json::json!(0)),
            ("minimum_observations", serde_json::json!(10)),
            ("minimum_peers", serde_json::json!(1)),
            ("reference_cap", serde_json::json!(2)),
            ("reference_order", serde_json::json!("future_return")),
            ("member_max_age_sessions", serde_json::json!(1000)),
            ("core_news_kinds", serde_json::json!(["clarification_risk"])),
            ("correlation_cutoff", serde_json::json!("NaN")),
            ("null_tail_cutoff", serde_json::json!("1")),
            ("null_replicates", serde_json::json!(19)),
            ("null_block_sessions", serde_json::json!(0)),
            ("null_seed", serde_json::json!(0)),
            ("null_method", serde_json::json!("none")),
            ("max_candidates", serde_json::json!(10001)),
            ("pair_products_budget", serde_json::json!(0)),
            ("compute_seconds_budget", serde_json::json!(0)),
            ("numeric_contract", serde_json::json!("float_display")),
        ] {
            let mut changed = value.clone();
            changed[key] = bad;
            assert!(
                serde_json::from_value::<MemberRules>(changed)
                    .unwrap()
                    .validate()
                    .is_err(),
                "{key}"
            );
        }
        let mut unknown = value;
        unknown["probability_cutoff"] = serde_json::json!(0.7);
        assert!(serde_json::from_value::<MemberRules>(unknown).is_err());
    }
}
