//! Actual sealed state windows; source inventory alone grants no research capability.
use super::{history_runs::HistoryChildReference, state_inputs::PreparedStateInput};
use crate::domain::{
    error::Result, policy::content_hash, research_rules::ResearchRules,
    state_inputs::bounded_encoding, state_request::StateRunRequest, state_tracking::StateResult,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateRun {
    pub id: Uuid,
    pub request: StateRunRequest,
    pub input: PreparedStateInput,
    pub frozen_input_hash: String,
    pub result: StateResult,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateInventory {
    pub source_day_hash: String,
    pub history_day_hash: String,
    /// All original targets, including absence/unknown states, in original episode order.
    pub selected: Vec<HistoryChildReference>,
    /// Exact cross-window predecessor closure, ordered by UUID. No latest lookup.
    pub runs: Vec<ResearchStateRun>,
    pub selected_snapshots: usize,
    pub closure_snapshots: usize,
    /// Member records across selected windows, not distinct securities or independent samples.
    pub selected_pool_rows: usize,
    pub limitations: Vec<String>,
    pub content_hash: String,
}
impl ResearchStateInventory {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        content_hash(&(
            "research-state-inventory-v1",
            &self.source_day_hash,
            &self.history_day_hash,
            &self.selected,
            &self.runs,
            self.selected_snapshots,
            self.closure_snapshots,
            self.selected_pool_rows,
            &self.limitations,
        ))
    }
}
