//! Actual complete metric groups projected into a deterministic bootstrap frame.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_dependency_cohorts::{
        ValidationDependencyCohort, ValidationDependencyCohortCounts,
        ValidationDependencyCohortPopulation,
    },
    validation_dependency_graph::ValidationCompleteDependencyGraph,
    validation_dependency_inventory::{
        ValidationDependencyScenario, ValidationDependencyScenarioBinding,
    },
};
use crate::domain::{
    error::DomainError,
    policy::content_hash,
    research_request::ResearchTrack,
    state_inputs::conflict,
    validation_bootstrap::{
        ValidationBootstrapGroup, ValidationBootstrapGroups, prepare_bootstrap_groups,
    },
    validation_dependency_graph::ValidationDependencyGraph,
    validation_dependency_scopes::ValidationDependencyScopeCounts,
    validation_hypotheses::ValidationHypothesisScope,
    validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-bootstrap-frame-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationBootstrapFrameAvailability {
    Complete,
    NotApplicable,
    NoAlternativeSelected,
}

/// Only complete actual parents produce this frame; a digest or hand-selected coordinates do not.
/// ```compile_fail
/// let _: dx::application::validation_bootstrap::ValidationBootstrapFrame = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationBootstrapFrame {
    version: &'static str,
    graph_hash: String,
    cohorts_hash: String,
    scope: ValidationHypothesisScope,
    cohort: ValidationDependencyCohort,
    availability: ValidationBootstrapFrameAvailability,
    groups: Option<ValidationBootstrapGroups>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationBootstrapFrame {
    pub fn availability(&self) -> ValidationBootstrapFrameAvailability {
        self.availability
    }
    pub fn groups(&self) -> Option<&ValidationBootstrapGroups> {
        self.groups.as_ref()
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Only owned frame/group data; original actual parents remain separately reserved.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
}

enum Selection<'a> {
    Complete(&'a ValidationDependencyScopeCounts),
    NotApplicable,
    NoAlternativeSelected,
}
fn select<'a>(
    scenarios: &[ValidationDependencyScenario],
    main: &'a ValidationDependencyCohortCounts,
    sources: &'a [ValidationDependencyCohortCounts],
    track: ResearchTrack,
    scope: &ValidationHypothesisScope,
    cohort: ValidationDependencyCohort,
) -> Result<Selection<'a>> {
    let counts = match scope {
        ValidationHypothesisScope::MainTests {} => main,
        ValidationHypothesisScope::ScenarioTest { scenario_id } => {
            let scenario = scenarios
                .iter()
                .find(|s| s.scenario_id == *scenario_id)
                .ok_or_else(|| conflict("validation_bootstrap_scenario"))?;
            let index = match scenario.binding {
                ValidationDependencyScenarioBinding::Actual { source_index }
                | ValidationDependencyScenarioBinding::ReusedMain { source_index } => source_index,
                ValidationDependencyScenarioBinding::NoAlternativeSelected => {
                    return Ok(Selection::NoAlternativeSelected);
                }
            };
            sources
                .get(index)
                .ok_or_else(|| conflict("validation_bootstrap_source_counts"))?
        }
    };
    if cohort.common() && track == ResearchTrack::Detector {
        return Ok(Selection::NotApplicable);
    }
    Ok(Selection::Complete(
        counts
            .get(&cohort)
            .ok_or_else(|| conflict("validation_bootstrap_cohort"))?,
    ))
}
fn entries(
    graph: &ValidationDependencyGraph,
    counts: &ValidationDependencyScopeCounts,
    tick: &mut impl FnMut() -> Result<()>,
) -> Result<Vec<ValidationBootstrapGroup>> {
    let mut result = Vec::with_capacity(counts.groups.len());
    let mut total = 0usize;
    let mut previous = None;
    for selected in &counts.groups {
        tick()?;
        if selected.rows == 0 || previous.is_some_and(|p| p >= selected.group_index) {
            return Err(conflict("validation_bootstrap_selected_groups").into());
        }
        let group = graph
            .groups
            .get(selected.group_index)
            .ok_or_else(|| conflict("validation_bootstrap_group_index"))?;
        if selected.rows > group.registered_samples {
            return Err(conflict("validation_bootstrap_group_rows").into());
        }
        total = total
            .checked_add(selected.rows)
            .ok_or_else(|| conflict("validation_bootstrap_selected_rows"))?;
        result.push(ValidationBootstrapGroup {
            group_id: group.group_id.clone(),
            selected_rows: selected.rows,
        });
        previous = Some(selected.group_index);
    }
    if total != counts.representative_rows
        || total > counts.physical_rows
        || counts.physical_rows.checked_sub(total) != Some(counts.duplicate_rows)
    {
        return Err(conflict("validation_bootstrap_selected_rows").into());
    }
    Ok(result)
}

pub fn prepare_validation_bootstrap_frame(
    graph: &ValidationCompleteDependencyGraph<'_, '_>,
    cohorts: &ValidationDependencyCohortPopulation,
    scope: &ValidationHypothesisScope,
    cohort: ValidationDependencyCohort,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationBootstrapFrame> {
    check()?;
    if cohorts.graph_hash() != graph.content_hash() {
        return Err(conflict("validation_bootstrap_actual_graph").into());
    }
    let rules = ValidationRules::baseline();
    let held = budget(
        rules.maximum_frozen_bytes,
        &[
            reserved,
            graph.retained_bytes(),
            cohorts.retained_bytes(),
            SCRATCH,
        ],
    )?;
    let selection = select(
        graph.inventory().scenarios(),
        cohorts.main_test(),
        cohorts.source_test(),
        graph.inventory().manifest().track,
        scope,
        cohort,
    )?;
    let scope_hash = content_hash(&(
        VERSION,
        graph.content_hash(),
        cohorts.content_hash(),
        scope,
        cohort,
    ))?;
    let mut visits = cohorts.reference_visits();
    let mut tick = || -> Result<()> {
        check()?;
        visits = visits
            .checked_add(1)
            .filter(|n| *n <= rules.maximum_visits)
            .ok_or_else(|| {
                DomainError::new(
                    "capacity_exceeded",
                    "validation_bootstrap_visits",
                    "complete group work exceeds registered visits",
                )
            })?;
        Ok(())
    };
    tick()?;
    let (availability, groups) = match selection {
        Selection::NoAlternativeSelected => (
            ValidationBootstrapFrameAvailability::NoAlternativeSelected,
            None,
        ),
        Selection::NotApplicable => (ValidationBootstrapFrameAvailability::NotApplicable, None),
        Selection::Complete(counts) => {
            let workspace = counts.groups.len().checked_mul(256).ok_or_else(|| {
                DomainError::new(
                    "capacity_exceeded",
                    "validation_bootstrap_bytes",
                    "complete selected groups exceed byte budget",
                )
            })?;
            budget(
                rules.maximum_frozen_bytes,
                &[held, workspace, workspace, workspace],
            )?;
            let items = entries(graph.graph(), counts, &mut tick)?;
            let groups = prepare_bootstrap_groups(&scope_hash, &items, visits, held, check)?;
            visits = groups.reference_visits();
            (ValidationBootstrapFrameAvailability::Complete, Some(groups))
        }
    };
    let mut result = ValidationBootstrapFrame {
        version: VERSION,
        graph_hash: graph.content_hash().into(),
        cohorts_hash: cohorts.content_hash().into(),
        scope: scope.clone(),
        cohort,
        availability,
        groups,
        content_hash: String::new(),
        retained: 0,
        reference_visits: visits,
    };
    let bytes = size(&result, rules.maximum_frozen_bytes)?;
    budget(
        rules.maximum_frozen_bytes,
        &[
            held,
            bytes,
            bytes,
            bytes,
            result.groups.as_ref().map_or(0, |g| g.retained_bytes()),
            SCRATCH,
        ],
    )?;
    check()?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = budget(
        rules.maximum_frozen_bytes,
        &[
            size(&result, rules.maximum_frozen_bytes)?,
            result.groups.as_ref().map_or(0, |g| g.retained_bytes()),
            SCRATCH,
        ],
    )?;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_bootstrap_tests.rs"]
mod tests;
