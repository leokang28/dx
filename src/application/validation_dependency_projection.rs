//! Project complete verified originals once; keep no large source body for cross-fold assembly.
use super::{
    comparison_samples::size, comparison_summary_preparation::budget, error::Result,
    history_inputs::capacity, research_lineage::ResearchLineageInventory,
    research_samples::ResearchSamplePosition, validation_dependencies::ValidationDependencySource,
};
use crate::domain::{
    market_rules::CalendarSnapshot,
    policy::content_hash,
    research_dependencies::{
        ResearchDependencyEvidence, ResearchDependencyKind, ResearchDependencyLedger,
    },
    research_isolation::ResearchIsolatedSample,
    state_inputs::conflict,
    validation_dependency_projection::{
        ValidationDependencyAlias, ValidationDependencyFacts, ValidationDependencyObservation,
        ValidationOriginalDependencyGroup, daily_observation_identity,
    },
    validation_rules::ValidationRules,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

const VERSION: &str = "m4-validation-dependency-projection-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

/// Constructible only from the actual complete dependency source; not a caller's JSON claim.
/// ```compile_fail
/// let _: dx::application::validation_dependency_projection::ValidationDependencyProjection = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationDependencyProjection {
    version: &'static str,
    source_hash: String,
    dependency_source_hash: String,
    facts: ValidationDependencyFacts,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
}
impl ValidationDependencyProjection {
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn dependency_source_hash(&self) -> &str {
        &self.dependency_source_hash
    }
    pub fn facts(&self) -> &ValidationDependencyFacts {
        &self.facts
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

struct Input<'a> {
    positions: &'a [ResearchSamplePosition],
    isolated: &'a [ResearchIsolatedSample],
    dependencies: &'a ResearchDependencyLedger,
    lineage: &'a ResearchLineageInventory,
    calendar: &'a CalendarSnapshot,
}

/// `reserved` excludes the dependency source; it includes all other still-live projections.
pub fn project_validation_dependencies(
    source: &ValidationDependencySource<'_>,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationDependencyProjection> {
    check()?;
    let original = source.original_source();
    let prepared = source.preparation();
    let input = Input {
        positions: &prepared.samples,
        isolated: &prepared.isolation.samples,
        dependencies: &prepared.dependencies,
        lineage: &original.lineage,
        calendar: &original.calendar,
    };
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let held = source.working_bytes()?;
    let upper = admission(&input, held, reserved, check)?;
    let facts = project(&input, check)?;
    if size(&facts, maximum)? > upper {
        return Err(capacity("validation_dependency_projection_size").into());
    }
    let mut result = ValidationDependencyProjection {
        version: VERSION,
        source_hash: source.source_hash().to_owned(),
        dependency_source_hash: source.content_hash().to_owned(),
        facts,
        content_hash: String::new(),
        retained: 0,
    };
    let bytes = size(&result, maximum)?;
    budget(maximum, &[held, reserved, bytes, bytes, bytes, SCRATCH])?;
    check()?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = budget(maximum, &[size(&result, maximum)?, SCRATCH])?;
    check()?;
    Ok(result)
}

// Original strings/rows bound copied data. Padding covers new identities, indexes and field names;
// expanded block dates have their own allowance. Three copies cover construction and hash work.
fn admission(input: &Input<'_>, held: usize, reserved: usize, check: Check<'_>) -> Result<usize> {
    check()?;
    let rules = ValidationRules::baseline();
    let maximum = rules.maximum_frozen_bytes;
    if input.positions.len() > rules.maximum_samples {
        return Err(capacity("validation_dependency_projection_samples").into());
    }
    let original = size(
        &(
            input.positions,
            input.isolated,
            input.dependencies,
            &input.lineage.sources,
            input.calendar,
        ),
        maximum,
    )?;
    let count = budget(
        usize::MAX,
        &[
            input.positions.len(),
            input.dependencies.combined_groups.len(),
            input.lineage.sources.len(),
            input.lineage.snapshots.len(),
            1,
        ],
    )?;
    let padding = count
        .checked_mul(1024)
        .ok_or_else(|| capacity("validation_dependency_projection_size"))?;
    let mut dates = 0usize;
    for group in &input.dependencies.groups {
        check()?;
        if let ResearchDependencyEvidence::TimeBlock { blocks } = &group.evidence {
            for block in blocks {
                check()?;
                dates = dates
                    .checked_add(block.session_count)
                    .ok_or_else(|| capacity("validation_dependency_projection_dates"))?;
            }
        }
    }
    let date_bytes = dates
        .checked_mul(32)
        .ok_or_else(|| capacity("validation_dependency_projection_dates"))?;
    let upper = budget(maximum, &[original, padding, date_bytes, SCRATCH])?;
    budget(maximum, &[held, reserved, upper, upper, upper, SCRATCH])?;
    Ok(upper)
}

fn project(input: &Input<'_>, check: Check<'_>) -> Result<ValidationDependencyFacts> {
    check()?;
    let dependencies = input.dependencies;
    let n = input.positions.len();
    if dependencies.samples.len() != n
        || dependencies.counts.registered_samples != n
        || dependencies.counts.combined_groups != dependencies.combined_groups.len()
        || dependencies.calendar_hash != content_hash(input.calendar)?
    {
        return Err(conflict("validation_dependency_projection_inventory").into());
    }
    let days = input.calendar.trading_days()?;
    let mut owners = vec![usize::MAX; n];
    let mut ids = BTreeSet::new();
    let mut groups = Vec::with_capacity(dependencies.combined_groups.len());
    for (index, group) in dependencies.combined_groups.iter().enumerate() {
        check()?;
        if group.sample_indices.is_empty() || !ids.insert(&group.group_id) {
            return Err(conflict("validation_dependency_projection_group").into());
        }
        for &sample in &group.sample_indices {
            check()?;
            let owner = owners
                .get_mut(sample)
                .ok_or_else(|| conflict("validation_dependency_projection_group"))?;
            if *owner != usize::MAX
                || dependencies.samples[sample].combined_group_id != group.group_id
            {
                return Err(conflict("validation_dependency_projection_group").into());
            }
            *owner = index;
        }
        groups.push(ValidationOriginalDependencyGroup {
            original_group_id: group.group_id.clone(),
            sample_indices: group.sample_indices.clone(),
            ancestor_snapshot_ids: vec![],
            securities: vec![],
            sessions: vec![],
        });
    }
    if owners.contains(&usize::MAX) {
        return Err(conflict("validation_dependency_projection_group").into());
    }
    let mut axes = vec![0u8; n];
    for axis in &dependencies.groups {
        check()?;
        let first = *axis
            .sample_indices
            .first()
            .ok_or_else(|| conflict("validation_dependency_projection_axis"))?;
        let owner = *owners
            .get(first)
            .ok_or_else(|| conflict("validation_dependency_projection_axis"))?;
        let kind = axis.evidence.kind();
        let bit = match kind {
            ResearchDependencyKind::Lineage => 1,
            ResearchDependencyKind::Security => 2,
            ResearchDependencyKind::TimeBlock => 4,
        };
        for &index in &axis.sample_indices {
            check()?;
            verify_incidence(dependencies, &owners, index, owner, kind, &axis.group_id)?;
            if axes[index] & bit != 0 {
                return Err(conflict("validation_dependency_projection_axis").into());
            }
            axes[index] |= bit;
        }
        let group = &mut groups[owner];
        match &axis.evidence {
            ResearchDependencyEvidence::Lineage { snapshot_ids } => {
                group
                    .ancestor_snapshot_ids
                    .extend(snapshot_ids.iter().cloned());
            }
            ResearchDependencyEvidence::Security { incidences } => {
                for incidence in incidences {
                    check()?;
                    for &index in &incidence.sample_indices {
                        check()?;
                        verify_incidence(
                            dependencies,
                            &owners,
                            index,
                            owner,
                            kind,
                            &axis.group_id,
                        )?;
                    }
                    group.securities.push(incidence.security.clone());
                }
            }
            ResearchDependencyEvidence::TimeBlock { blocks } => {
                for block in blocks {
                    check()?;
                    let start = days.partition_point(|d| *d < block.first_session);
                    let end = days.partition_point(|d| *d <= block.last_session);
                    if start >= end
                        || start != block.first_session_index
                        || days[start] != block.first_session
                        || days[end - 1] != block.last_session
                        || end - start != block.session_count
                    {
                        return Err(conflict("validation_dependency_projection_calendar").into());
                    }
                    for &index in &block.sample_indices {
                        check()?;
                        verify_incidence(
                            dependencies,
                            &owners,
                            index,
                            owner,
                            kind,
                            &axis.group_id,
                        )?;
                    }
                    group.sessions.extend_from_slice(&days[start..end]);
                }
            }
        }
    }
    if axes.iter().any(|bits| *bits != 7) {
        return Err(conflict("validation_dependency_projection_axis").into());
    }
    let mut ancestors = BTreeMap::new();
    for (index, group) in groups.iter_mut().enumerate() {
        check()?;
        group.ancestor_snapshot_ids.sort();
        group.ancestor_snapshot_ids.dedup();
        group.securities.sort();
        group.securities.dedup();
        group.sessions.sort();
        group.sessions.dedup();
        for id in &group.ancestor_snapshot_ids {
            check()?;
            if ancestors.insert(id.as_str(), index).is_some() {
                return Err(conflict("validation_dependency_projection_ancestor").into());
            }
        }
    }
    let snapshots: BTreeMap<_, _> = input
        .lineage
        .snapshots
        .iter()
        .map(|s| (s.snapshot_id.as_str(), s))
        .collect();
    if snapshots.len() != input.lineage.snapshots.len()
        || snapshots.len() != ancestors.len()
        || snapshots.keys().any(|id| !ancestors.contains_key(id))
    {
        return Err(conflict("validation_dependency_projection_ancestor").into());
    }
    let mut rows = Vec::with_capacity(n);
    for (ordinal, position) in input.positions.iter().enumerate() {
        check()?;
        let dependency = &dependencies.samples[ordinal];
        let snapshot = snapshots
            .get(dependency.input.snapshot_id.as_str())
            .ok_or_else(|| conflict("validation_dependency_projection_row"))?;
        let isolation = input
            .isolated
            .get(position.isolation)
            .ok_or_else(|| conflict("validation_dependency_projection_row"))?;
        if position.sample_id != dependency.input.sample_id
            || isolation.interval.sample_id != position.sample_id
            || isolation.interval.trigger_at != snapshot.context.as_of
            || ancestors.get(snapshot.snapshot_id.as_str()) != Some(&owners[ordinal])
        {
            return Err(conflict("validation_dependency_projection_row").into());
        }
        rows.push(ValidationDependencyObservation {
            ordinal,
            sample_id: position.sample_id.clone(),
            sample_hash: position.sample_hash.clone(),
            snapshot_id: snapshot.snapshot_id.clone(),
            observation_id: daily_observation_identity(snapshot)?,
            session_date: snapshot.context.session_date,
            combined_group: owners[ordinal],
            isolation: isolation.clone(),
            dependency_eligible: dependency.partition_eligible,
            cross_partition_overlaps: dependency.cross_partition_overlaps.clone(),
        });
    }
    let mut aliases = Vec::with_capacity(input.lineage.sources.len());
    let mut physical = BTreeSet::new();
    let mut covered = BTreeSet::new();
    for source in &input.lineage.sources {
        check()?;
        let id = source.reference.snapshot_id.as_str();
        let &combined_group = ancestors
            .get(id)
            .ok_or_else(|| conflict("validation_dependency_projection_alias"))?;
        if !physical.insert(&source.reference) {
            return Err(conflict("validation_dependency_projection_alias").into());
        }
        covered.insert(id);
        aliases.push(ValidationDependencyAlias {
            run_id: source.reference.run_id,
            snapshot_id: id.to_owned(),
            run_hash: source.run_hash.clone(),
            snapshot_hash: source.snapshot_hash.clone(),
            combined_group,
        });
    }
    if covered.len() != ancestors.len() {
        return Err(conflict("validation_dependency_projection_alias").into());
    }
    aliases.sort_by(|a, b| (&a.run_id, &a.snapshot_id).cmp(&(&b.run_id, &b.snapshot_id)));
    check()?;
    Ok(ValidationDependencyFacts {
        original_dependency_hash: dependencies.content_hash.clone(),
        original_counts: dependencies.counts.clone(),
        calendar: input.calendar.clone(),
        rows,
        groups,
        aliases,
    })
}

fn verify_incidence(
    dependencies: &ResearchDependencyLedger,
    owners: &[usize],
    index: usize,
    owner: usize,
    kind: ResearchDependencyKind,
    group_id: &str,
) -> Result<()> {
    if owners.get(index) != Some(&owner)
        || dependencies
            .samples
            .get(index)
            .and_then(|s| s.groups.get(&kind))
            .map(String::as_str)
            != Some(group_id)
    {
        return Err(conflict("validation_dependency_projection_incidence").into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "validation_dependency_projection_tests.rs"]
mod tests;
