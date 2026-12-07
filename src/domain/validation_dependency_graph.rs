//! Mathematical connectivity of complete compact originals; source authority is external.
use super::{
    episode_contract::digest,
    error::DomainError,
    policy::content_hash,
    research_lineage::{Components, capacity, conflict},
    state_inputs::encoded_size,
    validation_dependency_projection::ValidationDependencyFacts,
    validation_rules::ValidationRules,
};
use chrono::NaiveDate;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const VERSION: &str = "m4-validation-cross-source-dependencies-v1";
const SCRATCH: usize = 64 * 1024;

#[derive(Serialize)]
pub(crate) struct DependencyGraphSource<'a> {
    pub source_hash: &'a str,
    pub facts: &'a ValidationDependencyFacts,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ValidationDependencyNodeReference {
    pub source_hash: String,
    pub original_group_id: String,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationCrossSourceGroup {
    pub group_id: String,
    pub nodes: Vec<ValidationDependencyNodeReference>,
    pub registered_samples: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationDependencyGraph {
    pub groups: Vec<ValidationCrossSourceGroup>,
    /// Each source's complete original group position maps to one global group position.
    pub source_groups: BTreeMap<String, Vec<usize>>,
    pub registered_samples: usize,
    pub reference_visits: usize,
}

struct Visits<'a, E> {
    used: usize,
    maximum: usize,
    check: &'a (dyn Fn() -> std::result::Result<(), E> + Sync),
}
impl<E: From<DomainError>> Visits<'_, E> {
    fn tick(&mut self) -> std::result::Result<(), E> {
        (self.check)()?;
        self.used = self
            .used
            .checked_add(1)
            .filter(|n| *n <= self.maximum)
            .ok_or_else(|| capacity("validation_dependency_graph_visits"))?;
        Ok(())
    }
}

fn sum(parts: &[usize], maximum: usize, field: &str) -> Result<usize, DomainError> {
    parts.iter().try_fold(0usize, |n, part| {
        n.checked_add(*part)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity(field))
    })
}

fn preflight<E: From<DomainError>>(
    sources: &[DependencyGraphSource<'_>],
    reserved: usize,
    visits: &mut Visits<'_, E>,
) -> std::result::Result<(usize, usize), E> {
    let rules = ValidationRules::baseline();
    if sources.is_empty() || sources.len() > rules.maximum_scenarios {
        return Err(conflict("validation_dependency_graph_sources").into());
    }
    let encoded = encoded_size(&sources, rules.maximum_frozen_bytes)?;
    let mut rows = 0;
    let mut nodes = 0;
    let mut references = 0;
    let mut ids = BTreeSet::new();
    for source in sources {
        visits.tick()?;
        let f = source.facts;
        if !digest(source.source_hash)
            || !ids.insert(source.source_hash)
            || f.rows.len() > rules.maximum_samples
            || f.original_counts.registered_samples != f.rows.len()
            || f.original_counts.combined_groups != f.groups.len()
        {
            return Err(conflict("validation_dependency_graph_source").into());
        }
        rows = sum(
            &[rows, f.rows.len()],
            rules.maximum_total_samples,
            "validation_dependency_graph_samples",
        )?;
        nodes = sum(
            &[nodes, f.groups.len()],
            rules.maximum_total_samples,
            "validation_dependency_graph_nodes",
        )?;
        references = sum(
            &[references, f.aliases.len(), f.calendar.days.len()],
            rules.maximum_visits,
            "validation_dependency_graph_references",
        )?;
        for group in &f.groups {
            visits.tick()?;
            references = sum(
                &[
                    references,
                    group.sample_indices.len(),
                    group.ancestor_snapshot_ids.len(),
                    group.securities.len(),
                    group.sessions.len(),
                ],
                rules.maximum_visits,
                "validation_dependency_graph_references",
            )?;
        }
    }
    // Borrowed-key indexes, union-find, complete output and hash encoding coexist.
    let workspace = sum(
        &[
            encoded,
            nodes
                .checked_mul(512)
                .ok_or_else(|| capacity("validation_dependency_graph_bytes"))?,
            rows.checked_mul(128)
                .ok_or_else(|| capacity("validation_dependency_graph_bytes"))?,
            references
                .checked_mul(128)
                .ok_or_else(|| capacity("validation_dependency_graph_bytes"))?,
            SCRATCH,
        ],
        rules.maximum_frozen_bytes,
        "validation_dependency_graph_bytes",
    )?;
    sum(
        &[reserved, workspace, workspace, workspace],
        rules.maximum_frozen_bytes,
        "validation_dependency_graph_bytes",
    )?;
    Ok((nodes, rows))
}

fn join_key<K: Ord>(
    index: &mut BTreeMap<K, usize>,
    key: K,
    node: usize,
    components: &mut Components,
) {
    if let Some(previous) = index.insert(key, node) {
        components.join(previous, node);
    }
}

/// `reserved` includes the complete owned compact inventory and all other live material.
pub(crate) fn connect_dependency_graph<E: From<DomainError>>(
    sources: &[DependencyGraphSource<'_>],
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationDependencyGraph, E> {
    check()?;
    let mut visits = Visits {
        used: 0,
        maximum: ValidationRules::baseline().maximum_visits,
        check,
    };
    let (node_count, registered_samples) = preflight(sources, reserved, &mut visits)?;
    let mut components = Components::new(node_count);
    let mut node_locations = Vec::with_capacity(node_count);
    let mut offsets = Vec::with_capacity(sources.len());
    let mut calendar = BTreeMap::<NaiveDate, bool>::new();
    let mut ancestors = BTreeMap::new();
    let mut securities = BTreeMap::new();
    let mut sessions = BTreeMap::new();
    let mut observations = BTreeMap::<&str, (usize, NaiveDate)>::new();
    let mut run_hashes = BTreeMap::<Uuid, &str>::new();
    let mut snapshot_hashes = BTreeMap::<&str, &str>::new();
    for (source_index, source) in sources.iter().enumerate() {
        visits.tick()?;
        let f = source.facts;
        f.calendar.validate()?;
        for (&day, &open) in &f.calendar.days {
            visits.tick()?;
            if calendar.insert(day, open).is_some_and(|old| old != open) {
                return Err(conflict("validation_dependency_graph_calendar").into());
            }
        }
        let offset = node_locations.len();
        offsets.push(offset);
        let mut covered_rows = vec![false; f.rows.len()];
        let mut original_ids = BTreeSet::new();
        let mut local_ancestors = BTreeMap::new();
        for (group_index, group) in f.groups.iter().enumerate() {
            visits.tick()?;
            if group.sample_indices.is_empty()
                || !digest(&group.original_group_id)
                || !original_ids.insert(group.original_group_id.as_str())
            {
                return Err(conflict("validation_dependency_graph_original_group").into());
            }
            let node = node_locations.len();
            node_locations.push((source_index, group_index));
            for &ordinal in &group.sample_indices {
                visits.tick()?;
                let row = f
                    .rows
                    .get(ordinal)
                    .ok_or_else(|| conflict("validation_dependency_graph_members"))?;
                if row.ordinal != ordinal
                    || row.combined_group != group_index
                    || covered_rows[ordinal]
                {
                    return Err(conflict("validation_dependency_graph_members").into());
                }
                covered_rows[ordinal] = true;
            }
            for ancestor in &group.ancestor_snapshot_ids {
                visits.tick()?;
                if !digest(ancestor)
                    || local_ancestors
                        .insert(ancestor.as_str(), group_index)
                        .is_some()
                {
                    return Err(conflict("validation_dependency_graph_ancestor").into());
                }
                join_key(&mut ancestors, ancestor.as_str(), node, &mut components);
            }
            for security in &group.securities {
                visits.tick()?;
                join_key(&mut securities, security.as_str(), node, &mut components);
            }
            for &day in &group.sessions {
                visits.tick()?;
                if f.calendar.days.get(&day) != Some(&true) {
                    return Err(conflict("validation_dependency_graph_session").into());
                }
                join_key(&mut sessions, day, node, &mut components);
            }
        }
        if covered_rows.contains(&false) {
            return Err(conflict("validation_dependency_graph_members").into());
        }
        let mut physical = BTreeSet::new();
        let mut covered_ancestors = BTreeSet::new();
        for alias in &f.aliases {
            visits.tick()?;
            if alias.run_id.is_nil()
                || !digest(&alias.run_hash)
                || !digest(&alias.snapshot_hash)
                || local_ancestors.get(alias.snapshot_id.as_str()) != Some(&alias.combined_group)
                || !physical.insert((alias.run_id, alias.snapshot_id.as_str()))
                || run_hashes
                    .insert(alias.run_id, &alias.run_hash)
                    .is_some_and(|h| h != alias.run_hash)
                || snapshot_hashes
                    .insert(&alias.snapshot_id, &alias.snapshot_hash)
                    .is_some_and(|h| h != alias.snapshot_hash)
            {
                return Err(conflict("validation_dependency_graph_alias").into());
            }
            covered_ancestors.insert(alias.snapshot_id.as_str());
        }
        if covered_ancestors.len() != local_ancestors.len() {
            return Err(conflict("validation_dependency_graph_alias_coverage").into());
        }
        for row in &f.rows {
            visits.tick()?;
            if !digest(&row.observation_id)
                || f.calendar.days.get(&row.session_date) != Some(&true)
                || local_ancestors.get(row.snapshot_id.as_str()) != Some(&row.combined_group)
            {
                return Err(conflict("validation_dependency_graph_observation").into());
            }
            let node = offset + row.combined_group;
            if let Some((previous, date)) =
                observations.insert(&row.observation_id, (node, row.session_date))
            {
                if date != row.session_date {
                    return Err(conflict("validation_dependency_graph_observation_date").into());
                }
                components.join(previous, node);
            }
        }
    }
    let mut groups = Vec::new();
    for nodes in components.groups() {
        visits.tick()?;
        let mut members = Vec::with_capacity(nodes.len());
        let mut samples = 0;
        for &node in &nodes {
            visits.tick()?;
            let (source, group) = node_locations[node];
            let original = &sources[source].facts.groups[group];
            samples = sum(
                &[samples, original.sample_indices.len()],
                registered_samples,
                "validation_dependency_graph_samples",
            )?;
            members.push(ValidationDependencyNodeReference {
                source_hash: sources[source].source_hash.to_owned(),
                original_group_id: original.original_group_id.clone(),
            });
        }
        members.sort();
        let group = ValidationCrossSourceGroup {
            group_id: content_hash(&(VERSION, &members))?,
            nodes: members,
            registered_samples: samples,
        };
        groups.push((group, nodes));
    }
    groups.sort_by(|a, b| a.0.group_id.cmp(&b.0.group_id));
    let mut mapping = vec![usize::MAX; node_count];
    let mut complete_groups = Vec::with_capacity(groups.len());
    for (index, (group, nodes)) in groups.into_iter().enumerate() {
        visits.tick()?;
        for node in nodes {
            visits.tick()?;
            mapping[node] = index;
        }
        complete_groups.push(group);
    }
    let mut source_groups = BTreeMap::new();
    for (source_index, source) in sources.iter().enumerate() {
        visits.tick()?;
        let offset = offsets[source_index];
        source_groups.insert(
            source.source_hash.to_owned(),
            mapping[offset..offset + source.facts.groups.len()].to_vec(),
        );
    }
    check()?;
    Ok(ValidationDependencyGraph {
        groups: complete_groups,
        source_groups,
        registered_samples,
        reference_visits: visits.used,
    })
}

#[cfg(test)]
#[path = "validation_dependency_graph_tests.rs"]
pub(crate) mod tests;
