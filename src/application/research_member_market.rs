//! Actual market inputs of explicitly selected member runs and their predecessor closure.
//! This proof supplies sources; independent references and member capability remain separate.
use super::research_members::ResearchMemberInventory;
use crate::domain::{
    error::Result, policy::content_hash, research_rules::ResearchRules,
    state_inputs::bounded_encoding,
};
use serde::{Deserialize, Serialize};

pub use super::research_market_report::ResearchMarketReport as ResearchMemberMarketReport;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMemberMarketInputs {
    pub inventory: ResearchMemberInventory,
    /// Deduplicated by original report UUID, in UUID order.
    pub reports: Vec<ResearchMemberMarketReport>,
    pub content_hash: String,
}
impl ResearchMemberMarketInputs {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        let mut value = self.clone();
        value.content_hash.clear();
        content_hash(&("research-member-market-inputs-v1", value))
    }
}
