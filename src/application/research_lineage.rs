//! Canonical dependency snapshots and the exact physical rows that supplied them.
use super::error::Result;
use crate::domain::{
    episode_contract::{EpisodeSnapshot, digest},
    error::DomainError,
    policy::content_hash,
    research_candidates::ResearchCandidateDay,
    research_dependencies::{ResearchDependencyInput, validate_dependency_lineage},
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSnapshotReference {
    pub run_id: Uuid,
    pub snapshot_id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchLineageSource {
    pub reference: ResearchSnapshotReference,
    pub run_hash: String,
    pub snapshot_hash: String,
    /// Physical parent locations, not a search for the latest matching snapshot.
    pub parents: Vec<ResearchSnapshotReference>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchLineageInventory {
    /// Each canonical snapshot appears exactly once, even if multiple runs supply it.
    pub snapshots: Vec<EpisodeSnapshot>,
    /// All physical aliases and edges remain independently auditable.
    pub sources: Vec<ResearchLineageSource>,
    pub content_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchDaySources {
    pub candidates: ResearchCandidateDay,
    pub lineage: ResearchLineageInventory,
}
/// Verified physical roots for one or several selected days.
pub struct ResearchLineageRoot {
    pub reference: ResearchSnapshotReference,
    pub run_hash: String,
    pub snapshot_hash: String,
}
fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "research ancestor closure differs from frozen roots",
    )
}

impl ResearchLineageInventory {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        Ok(content_hash(&(
            "research-lineage-sources-v1",
            rules.content_hash()?,
            &self.snapshots,
            &self.sources,
        ))?)
    }

    pub fn validate(&self, candidates: &ResearchCandidateDay, rules: &ResearchRules) -> Result<()> {
        let samples: Vec<_> = candidates
            .samples
            .iter()
            .map(ResearchDependencyInput::from_candidate)
            .collect();
        let roots = candidates
            .samples
            .iter()
            .map(|sample| {
                Ok(ResearchLineageRoot {
                    reference: ResearchSnapshotReference {
                        run_id: candidates.source.episode_run_id,
                        snapshot_id: sample.snapshot.snapshot_id.clone(),
                    },
                    run_hash: candidates.source.episode_hash.clone(),
                    snapshot_hash: content_hash(&sample.snapshot)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        self.validate_roots(&samples, &roots, rules)
    }

    pub fn validate_roots(
        &self,
        samples: &[ResearchDependencyInput],
        roots: &[ResearchLineageRoot],
        rules: &ResearchRules,
    ) -> Result<()> {
        if self.sources.len() > rules.maximum_lineage_snapshots {
            return Err(DomainError::new(
                "capacity_exceeded",
                "research_lineage_sources",
                "physical source inventory exceeds registered snapshot capacity",
            )
            .into());
        }
        if roots.len() != samples.len()
            || roots
                .iter()
                .zip(samples)
                .any(|(r, s)| r.reference.snapshot_id != s.snapshot_id)
        {
            return Err(conflict("research_lineage_root").into());
        }
        validate_dependency_lineage(samples, &self.snapshots, rules)?;
        if self.content_hash != self.fingerprint(rules)?
            || self
                .snapshots
                .windows(2)
                .any(|p| p[0].snapshot_id >= p[1].snapshot_id)
            || self
                .sources
                .windows(2)
                .any(|p| p[0].reference >= p[1].reference)
        {
            return Err(conflict("research_lineage_inventory").into());
        }
        let snapshots: BTreeMap<_, _> = self
            .snapshots
            .iter()
            .map(|s| (s.snapshot_id.as_str(), s))
            .collect();
        let sources: BTreeMap<_, _> = self.sources.iter().map(|s| (&s.reference, s)).collect();
        let mut represented = BTreeSet::new();
        let mut references = 0usize;
        for source in &self.sources {
            let snapshot = snapshots
                .get(source.reference.snapshot_id.as_str())
                .ok_or_else(|| conflict("research_lineage_source_snapshot"))?;
            references = references
                .checked_add(source.parents.len())
                .ok_or_else(|| conflict("research_lineage_references"))?;
            if source.reference.run_id.is_nil()
                || !digest(&source.run_hash)
                || source.snapshot_hash != content_hash(snapshot)?
                || source.parents.windows(2).any(|p| p[0] >= p[1])
                || source.parents.len() != snapshot.parents.len()
                || references > rules.maximum_lineage_parent_references
            {
                return Err(conflict("research_lineage_source").into());
            }
            represented.insert(source.reference.snapshot_id.as_str());
            let mut parent_ids = BTreeSet::new();
            for parent in &source.parents {
                if !sources.contains_key(parent) || !parent_ids.insert(parent.snapshot_id.as_str())
                {
                    return Err(conflict("research_lineage_physical_parent").into());
                }
            }
            if parent_ids
                != snapshot
                    .parents
                    .iter()
                    .map(|p| p.snapshot_id.as_str())
                    .collect()
            {
                return Err(conflict("research_lineage_physical_parent").into());
            }
        }
        if represented.len() != snapshots.len() {
            return Err(conflict("research_lineage_unlocated_snapshot").into());
        }
        let mut pending = Vec::new();
        for root in roots {
            let reference = &root.reference;
            let source = sources
                .get(reference)
                .ok_or_else(|| conflict("research_lineage_root"))?;
            if source.run_hash != root.run_hash || source.snapshot_hash != root.snapshot_hash {
                return Err(conflict("research_lineage_root").into());
            }
            pending.push(reference.clone());
        }
        let mut visited = BTreeSet::new();
        while let Some(reference) = pending.pop() {
            if visited.insert(reference.clone()) {
                pending.extend(sources[&reference].parents.iter().cloned());
            }
        }
        if visited.len() != sources.len() {
            return Err(conflict("research_lineage_extra_source").into());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "research_lineage_tests.rs"]
mod tests;
