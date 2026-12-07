//! Complete frozen discovery groups, separate from independent member validation.
use crate::domain::{
    error::Result, market_graph::CandidateGroup, market_result::GraphSummary, policy::content_hash,
    research_capabilities::ResearchCapabilityEvidence, research_rules::ResearchRules,
    state_inputs::bounded_encoding, theme_market::MarketProjectionStatus,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchGroupCandidate {
    /// Original members and decimal strings, with their original statistical status.
    pub group: CandidateGroup,
    pub content_hash: String,
    pub observation_id: String,
    pub observation_hash: String,
    /// Original M2 per-group restrictions, including unverified names and causality.
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchGroupEvidence {
    pub source_day_hash: String,
    pub report_id: Uuid,
    pub report_hash: String,
    pub market_run_id: Uuid,
    pub market_hash: String,
    pub market_evidence_hash: String,
    pub evidence_run_id: Uuid,
    pub evidence_hash: String,
    pub latest_received_at: DateTime<Utc>,
    pub projection_status: MarketProjectionStatus,
    pub graph: GraphSummary,
    /// Complete group-id order. Individual edge bodies are not part of this reader.
    pub groups: Vec<ResearchGroupCandidate>,
    /// None when graph discovery was unavailable, rather than a fabricated zero.
    pub observed_group_count: Option<usize>,
    /// None when statistical control was unavailable; not independent membership proof.
    pub passed_null_group_count: Option<usize>,
    pub capability: ResearchCapabilityEvidence,
    pub content_hash: String,
}

impl ResearchGroupEvidence {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        let mut value = self.clone();
        value.content_hash.clear();
        content_hash(&("research-group-evidence-v1", value))
    }
}
