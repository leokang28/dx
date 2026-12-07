//! Compact original facts for cross-source grouping, without an independence claim.
use super::{
    episode_contract::{EpisodeRules, EpisodeSnapshot},
    error::Result,
    market_rules::CalendarSnapshot,
    policy::content_hash,
    research_dependencies::{ResearchDependencyCounts, ResearchDependencyOverlap},
    research_isolation::ResearchIsolatedSample,
};
use chrono::NaiveDate;
use serde::Serialize;
use uuid::Uuid;

/// The frozen caller proves the snapshot. Outcomes and processing identities are not this key.
pub(crate) fn daily_observation_identity(snapshot: &EpisodeSnapshot) -> Result<String> {
    snapshot.context.validate()?;
    snapshot.observation.validate(&EpisodeRules::baseline())?;
    content_hash(&(
        "validation-daily-observation-v1",
        snapshot.context.session_date,
        &snapshot.observation.origin,
        &snapshot.observation.members,
    ))
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationDependencyObservation {
    pub ordinal: usize,
    pub sample_id: String,
    pub sample_hash: String,
    pub snapshot_id: String,
    pub observation_id: String,
    pub session_date: NaiveDate,
    pub combined_group: usize,
    pub isolation: ResearchIsolatedSample,
    pub dependency_eligible: bool,
    pub cross_partition_overlaps: Vec<ResearchDependencyOverlap>,
}

/// An original combined group is indivisible, including excluded connector rows.
#[derive(Clone, Debug, Serialize)]
pub struct ValidationOriginalDependencyGroup {
    pub original_group_id: String,
    pub sample_indices: Vec<usize>,
    pub ancestor_snapshot_ids: Vec<String>,
    pub securities: Vec<String>,
    pub sessions: Vec<NaiveDate>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationDependencyAlias {
    pub run_id: Uuid,
    pub snapshot_id: String,
    pub run_hash: String,
    pub snapshot_hash: String,
    pub combined_group: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationDependencyFacts {
    pub original_dependency_hash: String,
    pub original_counts: ResearchDependencyCounts,
    pub calendar: CalendarSnapshot,
    pub rows: Vec<ValidationDependencyObservation>,
    pub groups: Vec<ValidationOriginalDependencyGroup>,
    pub aliases: Vec<ValidationDependencyAlias>,
}
