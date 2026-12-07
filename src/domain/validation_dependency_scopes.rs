//! Fixed representatives and exact complete-scope denominators, before metric eligibility.
use super::{
    error::DomainError,
    research_lineage::{capacity, conflict},
    research_partitions::ResearchStage,
    validation_dependency_graph::{DependencyGraphSource, ValidationDependencyGraph},
    validation_rules::ValidationRules,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ValidationDependencyRowReference {
    pub source_index: usize,
    pub ordinal: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationDependencyGroupCount {
    pub group_index: usize,
    pub rows: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationDependencyShare {
    pub numerator: usize,
    pub denominator: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationDependencyScopeCounts {
    pub physical_rows: usize,
    pub representative_rows: usize,
    pub duplicate_rows: usize,
    pub groups: Vec<ValidationDependencyGroupCount>,
    pub largest_group_share: Option<ValidationDependencyShare>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationDependencyScopes {
    pub all_registered: ValidationDependencyScopeCounts,
    pub main_test: ValidationDependencyScopeCounts,
    /// Actual source order. Threshold scenarios reuse this source's diagnostics.
    pub source_test: Vec<ValidationDependencyScopeCounts>,
    /// None for non-main or non-Test. Every physical main Test variant keeps its fixed first row.
    pub main_representatives: Vec<Vec<Option<ValidationDependencyRowReference>>>,
    /// None for non-Test. Single-source diagnostics never add independent main observations.
    pub source_test_representatives: Vec<Vec<Option<usize>>>,
    /// Cumulative with the original graph; this operation does not reset its work budget.
    pub reference_visits: usize,
}

fn total(parts: &[usize], maximum: usize, field: &str) -> Result<usize, DomainError> {
    parts.iter().try_fold(0usize, |sum, n| {
        sum.checked_add(*n)
            .filter(|s| *s <= maximum)
            .ok_or_else(|| capacity(field))
    })
}

pub(crate) fn counts<E: From<DomainError>>(
    physical_rows: usize,
    groups: BTreeMap<usize, usize>,
    tick: &mut impl FnMut() -> std::result::Result<(), E>,
) -> std::result::Result<ValidationDependencyScopeCounts, E> {
    let mut representatives = 0;
    let mut largest = 0;
    let mut result = Vec::with_capacity(groups.len());
    for (group_index, rows) in groups {
        tick()?;
        if rows == 0 {
            return Err(conflict("validation_dependency_scope_empty_group").into());
        }
        representatives = total(
            &[representatives, rows],
            physical_rows,
            "validation_dependency_scope_count",
        )?;
        largest = largest.max(rows);
        result.push(ValidationDependencyGroupCount { group_index, rows });
    }
    Ok(ValidationDependencyScopeCounts {
        physical_rows,
        representative_rows: representatives,
        duplicate_rows: physical_rows - representatives,
        groups: result,
        largest_group_share: (representatives > 0).then_some(ValidationDependencyShare {
            numerator: largest,
            denominator: representatives,
        }),
    })
}

/// Inputs are in actual protocol order; main indices must preserve that order.
pub(crate) fn prepare_dependency_scopes<E: From<DomainError>>(
    sources: &[DependencyGraphSource<'_>],
    main_sources: &[usize],
    graph: &ValidationDependencyGraph,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationDependencyScopes, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if sources.is_empty()
        || sources.len() > rules.maximum_scenarios
        || main_sources.is_empty()
        || main_sources.len() > rules.maximum_main_folds
        || main_sources.windows(2).any(|w| w[0] >= w[1])
        || main_sources.last().is_some_and(|i| *i >= sources.len())
        || graph.source_groups.len() != sources.len()
    {
        return Err(conflict("validation_dependency_scope_sources").into());
    }
    let rows = sources.iter().try_fold(0, |n, s| {
        total(
            &[n, s.facts.rows.len()],
            rules.maximum_total_samples,
            "validation_dependency_scope_rows",
        )
    })?;
    if rows != graph.registered_samples {
        return Err(conflict("validation_dependency_scope_rows").into());
    }
    let row_bytes = rows
        .checked_mul(256)
        .ok_or_else(|| capacity("validation_dependency_scope_bytes"))?;
    let group_bytes = graph
        .groups
        .len()
        .checked_mul(256)
        .ok_or_else(|| capacity("validation_dependency_scope_bytes"))?;
    let workspace = total(
        &[row_bytes, group_bytes, 128 * 1024],
        rules.maximum_frozen_bytes,
        "validation_dependency_scope_bytes",
    )?;
    total(
        &[reserved, workspace, workspace, workspace],
        rules.maximum_frozen_bytes,
        "validation_dependency_scope_bytes",
    )?;
    let mut visits = graph.reference_visits;
    let mut tick = || -> std::result::Result<(), E> {
        check()?;
        visits = total(
            &[visits, 1],
            rules.maximum_visits,
            "validation_dependency_scope_visits",
        )?;
        Ok(())
    };
    let mut seen_sources = BTreeSet::new();
    let mut all_groups = BTreeMap::new();
    let mut main_groups = BTreeMap::new();
    let mut main_rows = 0usize;
    let mut main_first = BTreeMap::<&str, (ValidationDependencyRowReference, usize)>::new();
    let mut main_representatives = Vec::with_capacity(sources.len());
    let mut source_test_representatives = Vec::with_capacity(sources.len());
    let mut source_test = Vec::with_capacity(sources.len());
    for (source_index, source) in sources.iter().enumerate() {
        tick()?;
        if !seen_sources.insert(source.source_hash) {
            return Err(conflict("validation_dependency_scope_source").into());
        }
        let f = source.facts;
        let mapping = graph
            .source_groups
            .get(source.source_hash)
            .filter(|m| m.len() == f.groups.len())
            .ok_or_else(|| conflict("validation_dependency_scope_mapping"))?;
        let is_main = main_sources.binary_search(&source_index).is_ok();
        let mut main_reps = vec![None; f.rows.len()];
        let mut local_reps = vec![None; f.rows.len()];
        let mut local_first = BTreeMap::<&str, (usize, usize)>::new();
        let mut local_rows = 0usize;
        let mut local_groups = BTreeMap::new();
        for (ordinal, row) in f.rows.iter().enumerate() {
            tick()?;
            let group = *mapping
                .get(row.combined_group)
                .filter(|i| **i < graph.groups.len())
                .ok_or_else(|| conflict("validation_dependency_scope_mapping"))?;
            if row.ordinal != ordinal {
                return Err(conflict("validation_dependency_scope_ordinal").into());
            }
            *all_groups.entry(group).or_insert(0) += 1;
            if row.isolation.stage != Some(ResearchStage::Test) {
                continue;
            }
            local_rows += 1;
            let (first, first_group) = *local_first
                .entry(&row.observation_id)
                .or_insert((ordinal, group));
            if group != first_group {
                return Err(conflict("validation_dependency_scope_duplicate_group").into());
            }
            local_reps[ordinal] = Some(first);
            if first == ordinal {
                *local_groups.entry(group).or_insert(0) += 1;
            }
            if is_main {
                main_rows += 1;
                let current = ValidationDependencyRowReference {
                    source_index,
                    ordinal,
                };
                let (first, first_group) = *main_first
                    .entry(&row.observation_id)
                    .or_insert((current, group));
                if group != first_group {
                    return Err(conflict("validation_dependency_scope_duplicate_group").into());
                }
                main_reps[ordinal] = Some(first);
                if first == current {
                    *main_groups.entry(group).or_insert(0) += 1;
                }
            }
        }
        tick()?;
        source_test.push(counts(local_rows, local_groups, &mut tick)?);
        main_representatives.push(main_reps);
        source_test_representatives.push(local_reps);
    }
    for (index, group) in graph.groups.iter().enumerate() {
        tick()?;
        if all_groups.get(&index) != Some(&group.registered_samples) {
            return Err(conflict("validation_dependency_scope_graph_counts").into());
        }
    }
    let all_registered = counts(rows, all_groups, &mut tick)?;
    let main_test = counts(main_rows, main_groups, &mut tick)?;
    tick()?;
    Ok(ValidationDependencyScopes {
        all_registered,
        main_test,
        source_test,
        main_representatives,
        source_test_representatives,
        reference_visits: visits,
    })
}

#[cfg(test)]
#[path = "validation_dependency_scopes_tests.rs"]
mod tests;
