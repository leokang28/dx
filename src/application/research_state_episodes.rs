//! Original episode inputs for state discovery; membership and state capability are separate.
use super::{
    research_lineage::ResearchSnapshotReference,
    research_states::{ResearchStateInventory, ResearchStateRun},
};
use crate::domain::{
    episode_contract::{EpisodeContext, EpisodeSnapshot},
    episode_inputs::{EpisodeCoverage, EpisodeCoverageStatus},
    error::Result,
    policy::content_hash,
    record::Provenance,
    research_rules::ResearchRules,
    state_inputs::{bounded_encoding, conflict},
    theme_evidence::ThemeOrigin,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Full input and step roots are verified before retaining these original fields.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateEpisodeSource {
    pub id: Uuid,
    pub previous_run_id: Option<Uuid>,
    pub context: EpisodeContext,
    pub episode_hash: String,
    pub input_hash: String,
    pub rule_hash: String,
    pub report_id: Uuid,
    pub report_hash: String,
    pub provenance: Provenance,
    pub coverage: EpisodeCoverage,
    /// All actual snapshots of this run, including discoveries outside the frozen price pool.
    pub snapshots: Vec<EpisodeSnapshot>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateEpisodeInputs {
    pub inventory: ResearchStateInventory,
    /// Window sources and only the actual predecessor path needed for initial anchors.
    pub episodes: Vec<ResearchStateEpisodeSource>,
    pub content_hash: String,
}
impl ResearchStateEpisodeInputs {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        content_hash(&(
            "research-state-episode-inputs-v1",
            &self.inventory,
            &self.episodes,
        ))
    }
}

#[derive(Debug)]
pub struct StateEpisodeOrigins {
    pub anchor: ResearchSnapshotReference,
    pub days: Vec<ThemeOrigin>,
}

pub(crate) fn verify_episode_predecessor(
    current: &ResearchStateEpisodeSource,
    previous: &ResearchStateEpisodeSource,
) -> Result<()> {
    let (c, p) = (&current.context, &previous.context);
    if current.previous_run_id != Some(previous.id)
        || c.previous_run_hash.as_ref() != Some(&previous.episode_hash)
        || c.sequence.checked_sub(1) != Some(p.sequence)
        || c.chain_id != p.chain_id
        || c.policy_hash != p.policy_hash
        || c.build_fingerprint != p.build_fingerprint
        || c.mode != p.mode
        || c.as_of <= p.as_of
        || c.session_date <= p.session_date
        || current.provenance != previous.provenance
    {
        return Err(conflict("research_state_episode_branch"));
    }
    Ok(())
}

/// Requires physically verified episode roots. It does not prove source existence on its own.
pub fn verify_episode_projection(
    run: &ResearchStateRun,
    sources: &BTreeMap<Uuid, ResearchStateEpisodeSource>,
) -> Result<StateEpisodeOrigins> {
    let input = &run.input.input;
    let first = input
        .days
        .first()
        .ok_or_else(|| conflict("research_state_episode_window"))?;
    let mut source = sources
        .get(&first.episode_run_id)
        .ok_or_else(|| conflict("research_state_episode_source"))?;
    let mut seen = BTreeSet::new();
    let (anchor_source, anchor) = loop {
        if !seen.insert(source.id) {
            return Err(conflict("research_state_episode_branch"));
        }
        if let Some(snapshot) = source
            .snapshots
            .iter()
            .find(|s| s.episode_id == input.episode_id)
        {
            break (source, snapshot);
        }
        let prior = source
            .previous_run_id
            .and_then(|id| sources.get(&id))
            .ok_or_else(|| conflict("research_state_episode_anchor"))?;
        verify_episode_predecessor(source, prior)?;
        source = prior;
    };
    let mut origin = anchor.observation.origin.clone();
    let mut previous = None;
    let mut origins = Vec::with_capacity(input.days.len());
    for day in &input.days {
        let source = sources
            .get(&day.episode_run_id)
            .ok_or_else(|| conflict("research_state_episode_source"))?;
        if source.id != day.episode_run_id
            || source.episode_hash != day.episode_run_hash
            || source.report_id != day.report_id
            || source.report_hash != day.report_hash
            || source.context.as_of != day.as_of
            || source.context.session_date != day.session_date
            || source.context.mode != input.mode
            || source.context.policy_hash != input.policy_hash
            || source.context.build_fingerprint != run.input.build_fingerprint
            || source.provenance != input.provenance
        {
            return Err(conflict("research_state_episode_context"));
        }
        if let Some(previous) = previous {
            verify_episode_predecessor(source, previous)?;
        }
        previous = Some(source);
        let observation = source
            .snapshots
            .iter()
            .find(|s| s.episode_id == input.episode_id)
            .map(|s| &s.observation);
        if let Some(observation) = observation {
            origin = observation.origin.clone();
        }
        let complete = source.coverage.for_origin(&origin) == EpisodeCoverageStatus::Complete;
        let candidate = if observation.is_some() {
            Some(true)
        } else if complete {
            Some(false)
        } else {
            None
        };
        if day.candidate != candidate
            || day.discovery_complete != complete
            || day.discovery.as_slice()
                != observation
                    .map(|o| o.members.as_slice())
                    .unwrap_or_default()
        {
            return Err(conflict("research_state_episode_projection"));
        }
        origins.push(origin.clone());
    }
    Ok(StateEpisodeOrigins {
        anchor: ResearchSnapshotReference {
            run_id: anchor_source.id,
            snapshot_id: anchor.snapshot_id.clone(),
        },
        days: origins,
    })
}
