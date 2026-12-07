//! Actual complete protocol dependency graph. Independent samples and release gates are separate.
use super::{
    comparison_samples::size, comparison_summary_preparation::budget, error::Result,
    validation_dependency_inventory::ValidationDependencyInventory,
    validation_dependency_inventory::ValidationDependencyScenarioBinding,
    validation_manifest::ValidationScenarioKind,
};
use crate::domain::{
    policy::content_hash,
    state_inputs::conflict,
    validation_dependency_graph::{
        DependencyGraphSource, ValidationDependencyGraph, connect_dependency_graph,
    },
    validation_dependency_scopes::{
        ValidationDependencyScopeCounts, ValidationDependencyScopes, prepare_dependency_scopes,
    },
    validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-complete-dependency-graph-v1";
const SCRATCH: usize = 64 * 1024;

/// Only a complete actual inventory can construct this graph; raw facts do not grant authority.
/// ```compile_fail
/// let _: dx::application::validation_dependency_graph::ValidationCompleteDependencyGraph<'_, '_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationCompleteDependencyGraph<'i, 'p> {
    version: &'static str,
    inventory_hash: &'i str,
    graph: ValidationDependencyGraph,
    scopes: ValidationDependencyScopes,
    content_hash: String,
    #[serde(skip)]
    inventory: &'i ValidationDependencyInventory<'p>,
    #[serde(skip)]
    retained: usize,
}
impl<'i, 'p> ValidationCompleteDependencyGraph<'i, 'p> {
    pub fn graph(&self) -> &ValidationDependencyGraph {
        &self.graph
    }
    pub fn inventory(&self) -> &'i ValidationDependencyInventory<'p> {
        self.inventory
    }
    pub fn scopes(&self) -> &ValidationDependencyScopes {
        &self.scopes
    }
    /// Per-scenario Test diagnostics, separate from the deduplicated main aggregate.
    pub fn scenario_test(
        &self,
        scenario_id: &str,
    ) -> Result<Option<&ValidationDependencyScopeCounts>> {
        let scenario = self
            .inventory
            .scenarios()
            .iter()
            .find(|s| s.scenario_id == scenario_id)
            .ok_or_else(|| conflict("validation_dependency_scope_scenario"))?;
        let index = match scenario.binding {
            ValidationDependencyScenarioBinding::Actual { source_index }
            | ValidationDependencyScenarioBinding::ReusedMain { source_index } => source_index,
            ValidationDependencyScenarioBinding::NoAlternativeSelected => return Ok(None),
        };
        Ok(Some(&self.scopes.source_test[index]))
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Includes the borrowed complete compact inventory; all other live values are separate.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

pub fn prepare_validation_dependency_graph<'i, 'p>(
    inventory: &'i ValidationDependencyInventory<'p>,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ValidationCompleteDependencyGraph<'i, 'p>> {
    check()?;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let held = budget(maximum, &[reserved, inventory.retained_bytes(), SCRATCH])?;
    let mut inputs = Vec::with_capacity(inventory.sources().len());
    for source in inventory.sources() {
        check()?;
        let projection = inventory
            .projection(source.scenario_id)?
            .ok_or_else(|| conflict("validation_dependency_graph_actual_source"))?;
        inputs.push(DependencyGraphSource {
            source_hash: source.source_hash,
            facts: projection.facts(),
        });
    }
    let graph = connect_dependency_graph(&inputs, held, check)?;
    if graph.registered_samples != inventory.registered_samples() {
        return Err(conflict("validation_dependency_graph_population").into());
    }
    let mut main_sources = Vec::with_capacity(inventory.manifest().folds.len());
    for (index, source) in inventory.sources().iter().enumerate() {
        check()?;
        let scenario = inventory
            .manifest()
            .scenarios
            .iter()
            .find(|s| s.scenario_id == source.scenario_id)
            .ok_or_else(|| conflict("validation_dependency_scope_main"))?;
        if matches!(scenario.evaluation, ValidationScenarioKind::Main { .. }) {
            main_sources.push(index);
        }
    }
    let scopes = prepare_dependency_scopes(
        &inputs,
        &main_sources,
        &graph,
        budget(maximum, &[held, size(&graph, maximum)?, SCRATCH])?,
        check,
    )?;
    let mut result = ValidationCompleteDependencyGraph {
        version: VERSION,
        inventory_hash: inventory.content_hash(),
        graph,
        scopes,
        content_hash: String::new(),
        inventory,
        retained: 0,
    };
    let bytes = size(&result, maximum)?;
    budget(maximum, &[held, bytes, bytes, bytes, SCRATCH])?;
    check()?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = budget(
        maximum,
        &[inventory.retained_bytes(), size(&result, maximum)?, SCRATCH],
    )?;
    check()?;
    Ok(result)
}

#[path = "validation_dependency_graph_state.rs"]
mod state;
pub use state::ValidationDependencyGraphState;
