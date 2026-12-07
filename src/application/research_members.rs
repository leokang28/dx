//! Complete selected member outputs. Capability and independent-source proof are separate.
use crate::domain::{
    error::Result,
    member_request::MemberRunRequest,
    member_result::{MemberRows, MemberRun},
    policy::content_hash,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMemberRun {
    pub run: MemberRun,
    pub request: MemberRunRequest,
    pub business_hash: String,
    pub build_fingerprint: String,
    pub rows: MemberRows,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMemberInventory {
    pub source_day_hash: String,
    /// Explicit M3 selection, including an empty selection. Not a count of qualified members.
    pub selected_runs: Vec<Uuid>,
    /// Complete physical predecessor closure, ordered by UUID, including selected runs.
    pub runs: Vec<ResearchMemberRun>,
    pub selected_pool_rows: usize,
    pub closure_pool_rows: usize,
    /// Inventory alone does not prove independent validation or reconstruct original statistics.
    pub limitations: Vec<String>,
    pub content_hash: String,
}
impl ResearchMemberInventory {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        let mut value = self.clone();
        value.content_hash.clear();
        content_hash(&("research-member-inventory-v1", value))
    }
}
