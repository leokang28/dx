//! Actual original fact sources for the explicit member inventory; no independence claim.
use super::research_members::ResearchMemberInventory;
use crate::domain::{
    daily_report::CandidateReport,
    error::Result,
    news_result::StoredCandidate,
    policy::content_hash,
    research_rules::ResearchRules,
    selection::Revision,
    state_inputs::bounded_encoding,
    theme_result::{ThemeLinkRow, ThemeObservationRow, ThemeRun, ThemeRunRequest},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMemberFactSource {
    pub evidence: ThemeRun,
    pub request: ThemeRunRequest,
    pub build_fingerprint: String,
    pub business_hash: String,
    pub report: CandidateReport,
    /// Complete union of observations and links selected by the original member themes.
    pub observations: Vec<ThemeObservationRow>,
    pub links: Vec<ThemeLinkRow>,
    pub news: BTreeMap<usize, StoredCandidate>,
    pub business: BTreeMap<Uuid, Revision>,
    pub news_material_hash: String,
    pub latest_received_at: DateTime<Utc>,
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMemberFactInputs {
    pub inventory: ResearchMemberInventory,
    /// Original evidence UUID order, including actual predecessors' sources.
    pub sources: Vec<ResearchMemberFactSource>,
    pub content_hash: String,
}
impl ResearchMemberFactInputs {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        let mut value = self.clone();
        value.content_hash.clear();
        content_hash(&("research-member-fact-inputs-v1", value))
    }
}
