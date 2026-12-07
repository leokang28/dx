//! Complete protocol strata. Descriptive denominators do not grant metric or release eligibility.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_cohorts::ValidationEvaluationPurpose as Purpose,
    validation_dependency_graph::ValidationCompleteDependencyGraph,
    validation_planning_inventory::ValidationPlanningOutcome as Outcome,
    validation_product_catalog::{ValidationCatalogStratum as Dimension, ValidationProductCatalog},
    validation_strata_population::{
        ValidationStrataCandidate, ValidationStrataDayReference, ValidationStrataPopulation,
        ValidationStrataPurposeCounts, ValidationStrataRow,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict,
    validation_dependency_scopes::ValidationDependencyScopeCounts,
    validation_hypotheses::ValidationHypothesisScope, validation_rules::ValidationRules,
    validation_stratification::ValidationStratumBand as Band,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-strata-inventory-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationStrataDenominators {
    pub rows: ValidationStrataPurposeCounts,
    pub members: usize,
    pub observed_amounts: usize,
    pub numerical_failures: usize,
    pub missing_member_reasons: BTreeMap<String, usize>,
    pub market_unavailable_reasons: BTreeMap<String, usize>,
    pub liquidity_unavailable_reasons: BTreeMap<String, usize>,
    pub historical_unavailable_reasons: [BTreeMap<String, usize>; 2],
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationStrataCounts {
    /// Published original rows only; enclosing scope explicitly distinguishes an incomplete subtotal.
    pub physical: ValidationStrataDenominators,
    /// None when any selected dependency source failed, including a failed sensitivity source.
    pub represented: Option<ValidationStrataDenominators>,
    /// Original complete graph indices. Never regroup a stratum or a successful source subset.
    pub dependencies: Option<ValidationDependencyScopeCounts>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationStrataAvailability {
    ClassifiedOriginalRows,
    UnsupportedOriginalHistory,
    IncompleteOriginalSources,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationStrataBucket {
    pub dimension: Dimension,
    pub band: Band,
    /// A failed source does not prove an empty or unsupported historical category inventory.
    pub availability: ValidationStrataAvailability,
    pub counts: ValidationStrataCounts,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationStrataSummary {
    pub total: ValidationStrataCounts,
    /// Every market/liquidity band, including empty bands, and both historical unknown buckets.
    pub buckets: Vec<ValidationStrataBucket>,
}
#[derive(Debug, Serialize)]
pub struct ValidationStrataSource<'a> {
    pub source_index: usize,
    /// Preserves the complete original failure/progress or actual published planning facts.
    pub outcome: Outcome<'a>,
    pub population_hash: Option<&'a str>,
    /// All five purposes. These use all original rows, without Test representative deduplication.
    pub diagnostics: Option<BTreeMap<Purpose, ValidationStrataSummary>>,
    #[serde(skip)]
    population: Option<&'a ValidationStrataPopulation>,
}
impl<'a> ValidationStrataSource<'a> {
    pub fn population(&self) -> Option<&'a ValidationStrataPopulation> {
        self.population
    }
}
#[derive(Debug, Serialize)]
pub struct ValidationStrataScope {
    pub scope: ValidationHypothesisScope,
    pub input_sources: Vec<usize>,
    pub failed_input_sources: Vec<usize>,
    pub no_alternative_selected: bool,
    /// Actual Test rows, not independent or eligible samples. None for a failed/unselected scope.
    pub complete_physical_rows: Option<usize>,
    /// None only for an unselected alternative; failed scopes retain explicit published subtotals.
    pub test: Option<ValidationStrataSummary>,
}

/// Only verified complete source ledgers and original outcomes can construct this result.
/// ```compile_fail
/// let _: dx::application::validation_strata_inventory::ValidationStrataInventory<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn erase(p: &mut dx::application::validation_strata_inventory::ValidationStrataInventory<'_>) {
///     p.scopes().clear();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationStrataInventory<'a> {
    version: &'static str,
    catalog_hash: String,
    dependency_graph_hash: Option<String>,
    failed_dependency_sources: Vec<usize>,
    sources: Vec<ValidationStrataSource<'a>>,
    scopes: Vec<ValidationStrataScope>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationStrataInventory<'a> {
    pub fn sources(&self) -> &[ValidationStrataSource<'a>] {
        &self.sources
    }
    pub fn scopes(&self) -> &[ValidationStrataScope] {
        &self.scopes
    }
    pub fn catalog_hash(&self) -> &str {
        &self.catalog_hash
    }
    pub fn dependency_graph_hash(&self) -> Option<&str> {
        self.dependency_graph_hash.as_deref()
    }
    pub fn failed_dependency_sources(&self) -> &[usize] {
        &self.failed_dependency_sources
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

#[path = "validation_strata_inventory_state.rs"]
mod state;
use state::{Input, OriginalGraph};

fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_strata_inventory_visits"))?;
    Ok(())
}

pub fn prepare_validation_strata_inventory<'a>(
    catalog: &ValidationProductCatalog<'_, 'a>,
    populations: &[&'a ValidationStrataPopulation],
    graph: Option<&ValidationCompleteDependencyGraph<'_, '_>>,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationStrataInventory<'a>> {
    let max = ValidationRules::baseline().maximum_frozen_bytes;
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    if previous_visits < catalog.reference_visits()
        || populations
            .iter()
            .any(|p| previous_visits < p.reference_visits())
        || graph.is_some_and(|g| previous_visits < g.scopes().reference_visits)
    {
        return Err(conflict("validation_strata_inventory_reset_visits").into());
    }
    let mut held = budget(
        max,
        &[
            reserved,
            catalog.retained_bytes(),
            SCRATCH,
            graph.map_or(0, |g| g.retained_bytes()),
        ],
    )?;
    for population in populations {
        tick(&mut visits, check)?;
        held = budget(max, &[held, population.retained_bytes()])?;
    }
    let request_bytes = size(
        catalog.request(),
        ValidationRules::baseline().maximum_request_bytes,
    )?;
    budget(
        max,
        &[held, request_bytes, request_bytes, request_bytes, SCRATCH],
    )?;
    let ordered = bind_populations(catalog, populations, &mut visits, check)?;
    if catalog.failed_dependency_sources().is_empty() != graph.is_some() {
        return Err(conflict("validation_strata_inventory_complete_graph").into());
    }
    if let Some(g) = graph {
        if g.inventory().manifest() != &catalog.request().manifest
            || g.inventory().sources().len() != ordered.len()
        {
            return Err(conflict("validation_strata_inventory_graph_manifest").into());
        }
        for (i, source) in g.inventory().sources().iter().enumerate() {
            tick(&mut visits, check)?;
            let p =
                ordered[i].ok_or_else(|| conflict("validation_strata_inventory_graph_failure"))?;
            let Outcome::Published(original) = catalog.inventory().sources()[i] else {
                return Err(conflict("validation_strata_inventory_graph_failure").into());
            };
            if source.scenario_id != original.scenario_id()
                || source.source_hash != p.scan().source_hash()
                || source.dependency_source_hash != p.dependency_source_hash()
                || source.registered_samples != p.rows().len()
            {
                return Err(conflict("validation_strata_inventory_graph_source").into());
            }
        }
    }
    let inputs: Vec<_> = ordered
        .iter()
        .map(|p| {
            p.map(|p| Input {
                source_hash: p.scan().source_hash(),
                days: p.days(),
                rows: p.rows(),
            })
        })
        .collect();
    let facts = graph
        .map(|g| {
            g.inventory()
                .sources()
                .iter()
                .map(|s| {
                    g.inventory().projection(s.scenario_id).and_then(|p| {
                        p.map(|p| p.facts()).ok_or_else(|| {
                            conflict("validation_strata_inventory_projection").into()
                        })
                    })
                })
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    let original = graph.zip(facts.as_ref()).map(|(g, facts)| OriginalGraph {
        facts,
        graph: g.graph(),
        scopes: g.scopes(),
    });
    let (diagnostics, scopes) = state::summarize(
        catalog.scopes(),
        &inputs,
        original.as_ref(),
        held,
        &mut visits,
        check,
    )?;
    let sources = catalog
        .inventory()
        .sources()
        .iter()
        .copied()
        .zip(ordered)
        .zip(diagnostics)
        .enumerate()
        .map(
            |(source_index, ((outcome, population), diagnostics))| ValidationStrataSource {
                source_index,
                outcome,
                population_hash: population.map(|p| p.content_hash()),
                population,
                diagnostics,
            },
        )
        .collect();
    let mut out = ValidationStrataInventory {
        version: VERSION,
        catalog_hash: catalog.content_hash().to_owned(),
        dependency_graph_hash: graph.map(|g| g.content_hash().to_owned()),
        failed_dependency_sources: catalog.failed_dependency_sources().to_vec(),
        sources,
        scopes,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let bytes = size(&out, max)?;
    budget(max, &[held, bytes, bytes, bytes, SCRATCH])?;
    tick(&mut visits, check)?;
    out.content_hash = content_hash(&(VERSION, &out))?;
    // Includes borrowed original outcomes/ledgers; conservative catalog/graph charge is retained.
    out.retained = budget(max, &[held - reserved, size(&out, max)?, SCRATCH])?;
    budget(max, &[reserved, out.retained])?;
    out.visits = visits;
    check()?;
    Ok(out)
}

fn bind_populations<'a>(
    catalog: &ValidationProductCatalog<'_, '_>,
    populations: &[&'a ValidationStrataPopulation],
    visits: &mut usize,
    check: Check<'_>,
) -> Result<Vec<Option<&'a ValidationStrataPopulation>>> {
    let request_hash = content_hash(catalog.request())?;
    let mut by_source = BTreeMap::new();
    for p in populations {
        tick(visits, check)?;
        if p.request_hash() != request_hash
            || by_source.insert(p.scan().source_hash(), *p).is_some()
        {
            return Err(conflict("validation_strata_inventory_population").into());
        }
    }
    let mut ordered = Vec::with_capacity(catalog.inventory().sources().len());
    for outcome in catalog.inventory().sources() {
        tick(visits, check)?;
        ordered.push(match outcome {
            Outcome::Failed(_) => None,
            Outcome::Published(source) => {
                let p = by_source
                    .remove(source.source_hash())
                    .ok_or_else(|| conflict("validation_strata_inventory_missing_population"))?;
                if p.scan().original_counts() != source.original_counts()
                    || p.scan().pages() != source.pages().len()
                    || p.days().len() != source.days().len()
                {
                    return Err(conflict("validation_strata_inventory_original_counts").into());
                }
                for (day, original) in p.days().iter().zip(source.days()) {
                    tick(visits, check)?;
                    if &day.original != original {
                        return Err(conflict("validation_strata_inventory_original_days").into());
                    }
                }
                Some(p)
            }
        });
    }
    if !by_source.is_empty() {
        return Err(conflict("validation_strata_inventory_extra_population").into());
    }
    Ok(ordered)
}

#[cfg(test)]
#[path = "validation_strata_inventory_tests.rs"]
mod tests;
