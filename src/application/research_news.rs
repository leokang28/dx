//! Verified source inventory, not a reconstructed archive of original articles.
use crate::domain::{
    error::Result, policy::content_hash, research_capabilities::ResearchCapabilityEvidence,
    research_rules::ResearchRules, state_inputs::bounded_encoding,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchNewsCandidate {
    pub ordinal: usize,
    pub event_id: String,
    pub content_hash: String,
    pub members_hash: String,
    pub member_count: usize,
    pub anchor_id: Uuid,
    pub observation_id: String,
    pub observation_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchNewsEvidence {
    pub source_day_hash: String,
    pub report_id: Uuid,
    pub report_hash: String,
    pub news_run_id: Uuid,
    pub news_hash: String,
    pub input_manifest_hash: String,
    pub article_inventory_hash: String,
    pub latest_received_at: DateTime<Utc>,
    pub latest_published_at: Option<DateTime<Utc>>,
    pub scanned_articles: usize,
    pub accepted_articles: usize,
    pub rejected_articles: usize,
    /// Complete ordinal order, including unclassified and unmapped candidates.
    pub candidates: Vec<ResearchNewsCandidate>,
    pub capability: ResearchCapabilityEvidence,
    pub content_hash: String,
}
impl ResearchNewsEvidence {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        let mut value = self.clone();
        value.content_hash.clear();
        content_hash(&("research-news-evidence-v1", value))
    }
}
