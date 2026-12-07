//! Verified market evidence; sample warm-up and baseline fitting remain separate.
use crate::domain::{
    error::Result,
    policy::content_hash,
    research_capabilities::{ResearchCapabilityEvidence, ResearchFeatureFamily},
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMarketEvidence {
    pub source_day_hash: String,
    pub report_id: Uuid,
    pub report_hash: String,
    pub market_run_id: Uuid,
    pub market_hash: String,
    pub input_manifest_hash: String,
    pub latest_received_at: DateTime<Utc>,
    pub complete_market_scope: bool,
    /// Complete sorted security/hash inventory; not just qualifying securities.
    pub feature_hashes: Vec<(String, String)>,
    pub current_prices: usize,
    pub previous_prices: usize,
    pub current_amounts: usize,
    pub adjusted_returns: usize,
    /// Only six market-related families. News/link/member/state readers extend the final matrix.
    pub families: BTreeMap<ResearchFeatureFamily, ResearchCapabilityEvidence>,
    pub content_hash: String,
}
impl ResearchMarketEvidence {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        let mut value = self.clone();
        value.content_hash.clear();
        content_hash(&("research-market-evidence-v1", value))
    }
}
