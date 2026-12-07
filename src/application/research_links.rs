//! Original typed associations and their separately verified source projections.
use crate::domain::{
    error::Result,
    policy::content_hash,
    research_capabilities::ResearchCapabilityEvidence,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    theme_result::{ThemeBusinessSummary, ThemeCounts, ThemeLinkRow},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchLinkEvidence {
    pub source_day_hash: String,
    pub report_id: Uuid,
    pub report_hash: String,
    pub evidence_run_id: Uuid,
    pub evidence_hash: String,
    pub news_evidence_hash: String,
    pub group_evidence_hash: String,
    pub business_dataset_id: Option<Uuid>,
    pub business: ThemeBusinessSummary,
    pub counts: ThemeCounts,
    /// None means that the source could not supply this type, not known absence.
    pub observed_news_links: Option<usize>,
    pub observed_trading_links: Option<usize>,
    pub observed_business_links: Option<usize>,
    pub latest_received_at: DateTime<Utc>,
    /// Complete link-id order; preserves support, quality, validity and actual receipt.
    pub links: Vec<ThemeLinkRow>,
    pub capability: ResearchCapabilityEvidence,
    pub content_hash: String,
}
impl ResearchLinkEvidence {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        let mut value = self.clone();
        value.content_hash.clear();
        content_hash(&("research-link-evidence-v1", value))
    }
}
