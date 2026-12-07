//! Validates the exact ancestor closure before constructing dependency components.
use super::{
    episode_contract::{EpisodeRules, EpisodeSnapshot, digest},
    error::{DomainError, Result},
    research_dependencies::ResearchDependencyInput,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "frozen dependency inventory differs",
    )
}
pub(super) fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete dependency inventory exceeds registered capacity",
    )
}

/// Union by size and path compression; component identity is computed separately.
pub(super) struct Components {
    parents: Vec<usize>,
    sizes: Vec<usize>,
}
impl Components {
    pub fn new(len: usize) -> Self {
        Self {
            parents: (0..len).collect(),
            sizes: vec![1; len],
        }
    }
    pub fn root(&mut self, mut at: usize) -> usize {
        while self.parents[at] != at {
            self.parents[at] = self.parents[self.parents[at]];
            at = self.parents[at];
        }
        at
    }
    pub fn join(&mut self, a: usize, b: usize) {
        let (mut a, mut b) = (self.root(a), self.root(b));
        if a == b {
            return;
        }
        if self.sizes[a] < self.sizes[b] {
            std::mem::swap(&mut a, &mut b);
        }
        self.parents[b] = a;
        self.sizes[a] += self.sizes[b];
    }
    pub fn groups(&mut self) -> Vec<Vec<usize>> {
        let mut groups = BTreeMap::<usize, Vec<usize>>::new();
        for i in 0..self.parents.len() {
            groups.entry(self.root(i)).or_default().push(i);
        }
        groups.into_values().collect()
    }
}

pub(super) fn validate_lineage<'a>(
    samples: &[ResearchDependencyInput],
    snapshots: &'a [EpisodeSnapshot],
    rules: &ResearchRules,
) -> Result<(Vec<&'a EpisodeSnapshot>, Components)> {
    rules.validate()?;
    if samples.len() > rules.maximum_samples || snapshots.len() > rules.maximum_lineage_snapshots {
        return Err(capacity("research_lineage_count"));
    }
    bounded_encoding(&(samples, snapshots), rules.maximum_frozen_bytes)
        .map_err(|_| capacity("research_lineage_bytes"))?;
    let mut members = 0;
    let mut parents = 0;
    let mut nodes: Vec<_> = snapshots.iter().collect();
    nodes.sort_by_key(|s| &s.snapshot_id);
    let mut index = BTreeMap::new();
    let episode_rules = EpisodeRules::baseline();
    for (i, node) in nodes.iter().enumerate() {
        members += node.observation.members.len();
        parents += node.parents.len();
        if members > rules.maximum_member_references
            || parents > rules.maximum_lineage_parent_references
        {
            return Err(capacity("research_lineage_references"));
        }
        bounded_encoding(node, rules.maximum_sample_bytes)
            .map_err(|_| capacity("research_lineage_snapshot_bytes"))?;
        node.validate(&episode_rules)?;
        if index.insert(node.snapshot_id.as_str(), i).is_some() {
            return Err(conflict("research_lineage_duplicate"));
        }
    }
    let mut components = Components::new(nodes.len());
    let mut episodes = BTreeMap::new();
    for (i, node) in nodes.iter().enumerate() {
        if let Some(previous) = episodes.insert(&node.episode_id, i) {
            components.join(previous, i);
        }
        for parent in &node.parents {
            let p = *index
                .get(parent.snapshot_id.as_str())
                .ok_or_else(|| conflict("research_lineage_missing_parent"))?;
            let previous = nodes[p];
            let (a, b) = (&previous.context, &node.context);
            if previous.episode_id != parent.episode_id
                || a.chain_id != b.chain_id
                || a.policy_hash != b.policy_hash
                || a.build_fingerprint != b.build_fingerprint
                || a.mode != b.mode
                || a.sequence >= b.sequence
                || a.as_of >= b.as_of
                || a.session_date >= b.session_date
            {
                return Err(conflict("research_lineage_parent_context"));
            }
            components.join(p, i);
        }
    }
    let mut ids = BTreeSet::new();
    let mut roots = BTreeSet::new();
    let mut stack = Vec::new();
    for sample in samples {
        if !digest(&sample.sample_id)
            || !ids.insert(&sample.sample_id)
            || !roots.insert(&sample.snapshot_id)
        {
            return Err(conflict("research_dependency_sample_identity"));
        }
        stack.push(
            *index
                .get(sample.snapshot_id.as_str())
                .ok_or_else(|| conflict("research_dependency_missing_snapshot"))?,
        );
    }
    let mut visited = BTreeSet::new();
    while let Some(i) = stack.pop() {
        if !visited.insert(i) {
            continue;
        }
        stack.extend(
            nodes[i]
                .parents
                .iter()
                .map(|p| index[p.snapshot_id.as_str()]),
        );
    }
    if visited.len() != nodes.len() {
        return Err(conflict("research_lineage_extra_snapshot"));
    }
    Ok((nodes, components))
}
