//! Complete actual metric cohorts on the preserved cross-source graph and fixed representatives.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_dependency_graph::ValidationCompleteDependencyGraph,
    validation_dependency_inventory::ValidationDependencyScenarioBinding,
    validation_evaluation_pages::ValidationEvaluationPage,
    validation_probability::ValidationPairedProbabilityMetrics,
    validation_probability_source::{
        ValidationProbabilityEvaluationPage, ValidationProbabilityPopulation,
    },
};
use crate::domain::{
    policy::content_hash,
    research_request::{ResearchResponse, ResearchTrack},
    state_inputs::conflict,
    validation_dependency_scopes::ValidationDependencyScopeCounts,
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-dependency-cohorts-v1";
const SCRATCH: usize = 128 * 1024;
type Pair = (ValidationComponent, ValidationComponent);
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
fn capacity(field: &str) -> crate::domain::error::DomainError {
    crate::domain::error::DomainError::new(
        "capacity_exceeded",
        field,
        "complete metric dependency work exceeds the registered budget",
    )
}
#[path = "validation_dependency_cohorts_state.rs"]
mod state;
pub use state::ValidationDependencyCohort;
use state::{Page, SourceState};

pub type ValidationDependencyCohortCounts =
    BTreeMap<ValidationDependencyCohort, ValidationDependencyScopeCounts>;

/// Raw coordinates cannot grant an actual metric cohort.
/// ```compile_fail
/// let _: dx::application::validation_dependency_cohorts::ValidationDependencyCohortCollector<'_, '_, '_> = serde_json::from_str("{}").unwrap();
/// ```
pub struct ValidationDependencyCohortCollector<'g, 'i, 'p> {
    graph: &'g ValidationCompleteDependencyGraph<'i, 'p>,
    pair: Pair,
    sources: Vec<SourceState>,
    visits: usize,
}

/// Complete source and frozen calibration roots accompany the exact selected representatives.
/// ```compile_fail
/// let _: dx::application::validation_dependency_cohorts::ValidationDependencyCohortPopulation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationDependencyCohortPopulation {
    version: &'static str,
    graph_hash: String,
    pair: Pair,
    track: ResearchTrack,
    continuous_response_applicable: bool,
    sources: Vec<SourceState>,
    main_test: ValidationDependencyCohortCounts,
    source_test: Vec<ValidationDependencyCohortCounts>,
    reference_visits: usize,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
}
impl ValidationDependencyCohortPopulation {
    pub fn graph_hash(&self) -> &str {
        &self.graph_hash
    }
    pub fn pair(&self) -> Pair {
        self.pair
    }
    pub fn main_test(&self) -> &ValidationDependencyCohortCounts {
        &self.main_test
    }
    pub fn source_test(&self) -> &[ValidationDependencyCohortCounts] {
        &self.source_test
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
    /// Original physical-row eligibility only; fixed Test representative mappings stay on the graph.
    pub fn selected(
        &self,
        source_index: usize,
        ordinal: usize,
        cohort: ValidationDependencyCohort,
    ) -> Result<bool> {
        let mask = self
            .sources
            .get(source_index)
            .and_then(|s| s.masks.get(ordinal))
            .ok_or_else(|| conflict("validation_dependency_metric_coordinate"))?;
        Ok(cohort.selected(*mask))
    }
}

fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_dependency_metric_visits"))?;
    Ok(())
}
impl<'g, 'i, 'p> ValidationDependencyCohortCollector<'g, 'i, 'p> {
    pub fn new(
        graph: &'g ValidationCompleteDependencyGraph<'i, 'p>,
        pair: Pair,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        if pair.0 == pair.1 {
            return Err(conflict("validation_dependency_metric_pair").into());
        }
        let inventory = graph.inventory();
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let capacity = inventory
            .registered_samples()
            .checked_mul(8)
            .ok_or_else(|| capacity("validation_dependency_metric_bytes"))?;
        budget(
            maximum,
            &[reserved, graph.retained_bytes(), capacity, SCRATCH, SCRATCH],
        )?;
        let mut visits = graph.scopes().reference_visits;
        let sources = inventory
            .sources()
            .iter()
            .map(|s| {
                tick(&mut visits, check)?;
                SourceState::new(s.source_hash, s.registered_samples, pair)
            })
            .collect::<Result<_>>()?;
        let result = Self {
            graph,
            pair,
            sources,
            visits,
        };
        budget(maximum, &[reserved, result.retained_bytes()?, SCRATCH])?;
        check()?;
        Ok(result)
    }
    /// Includes the borrowed complete graph/compact inventory; original readers and pages are extra.
    pub fn retained_bytes(&self) -> Result<usize> {
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        budget(
            maximum,
            &[
                self.graph.retained_bytes(),
                size(&self.sources, maximum)?,
                self.graph.inventory().registered_samples() * 2,
                SCRATCH,
            ],
        )
    }
    fn index(&self, source: &str) -> Result<usize> {
        self.sources
            .iter()
            .position(|s| s.source_hash == source)
            .ok_or_else(|| conflict("validation_dependency_metric_source").into())
    }
    pub fn accepted_pages(&self, source: &str) -> Result<usize> {
        Ok(self.sources[self.index(source)?].pages)
    }
    pub fn fingerprint(&self) -> Result<String> {
        Ok(content_hash(&(
            VERSION,
            self.graph.content_hash(),
            self.pair,
            &self.sources,
            self.visits,
        ))?)
    }
    pub fn accept(
        &mut self,
        page: &ValidationEvaluationPage,
        scored: &ValidationProbabilityEvaluationPage<'_>,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        budget(
            maximum,
            &[
                reserved,
                self.retained_bytes()?,
                size(page, maximum)?,
                scored.retained_bytes(),
                SCRATCH,
            ],
        )?;
        if scored.source_hash() != page.source_hash()
            || scored.original_page_hash() != page.content_hash()
            || scored.original_page_ordinal() != page.ordinal()
            || (
                scored.candidate().component(),
                scored.baseline().component(),
            ) != self.pair
        {
            return Err(conflict("validation_dependency_metric_probability_page").into());
        }
        let index = self.index(page.source_hash())?;
        let publication = &self.graph.inventory().sources()[index];
        let projection = self
            .graph
            .inventory()
            .projection(publication.scenario_id)?
            .ok_or_else(|| conflict("validation_dependency_metric_projection"))?;
        let mut visits = self.visits;
        let pending = self.sources[index].prepare(
            projection.facts(),
            Page {
                source_hash: page.source_hash(),
                ordinal: page.ordinal(),
                original_hash: page.content_hash(),
                probability_hash: scored.content_hash(),
                mapping_hashes: [
                    scored.candidate().mapping_hash().into(),
                    scored.baseline().mapping_hash().into(),
                ],
                rows: page.rows(),
                scored: scored.rows(),
            },
            self.pair,
            &mut || tick(&mut visits, check),
        )?;
        check()?;
        self.sources[index].commit(pending);
        self.visits = visits;
        Ok(())
    }
    /// Empty sources also require an actual complete probability population and original scan.
    pub fn finish_source(
        &mut self,
        population: &ValidationProbabilityPopulation,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        budget(
            maximum,
            &[
                reserved,
                self.retained_bytes()?,
                size(population, maximum)?,
                SCRATCH,
            ],
        )?;
        let scan = population.scan();
        let index = self.index(scan.source_hash())?;
        let source = &self.sources[index];
        if source.population_hash.is_some()
            || population.pair() != self.pair
            || population.track() != self.graph.inventory().manifest().track
            || source.masks.len() != source.expected_rows
            || scan.original_counts().registered != source.expected_rows
            || scan.pages() != source.pages
            || scan.model_rows() != source.expected_rows * 7
            || scan.components() != source.expected_rows * 8
            || scan.page_chain_hash() != source.original_chain
            || source
                .mapping_hashes
                .as_ref()
                .is_some_and(|m| [m[0].as_str(), m[1].as_str()] != population.mapping_hashes())
        {
            return Err(conflict("validation_dependency_metric_complete_source").into());
        }
        let mut visits = self.visits;
        let event_defined =
            source.validate_counts(population.purposes(), &mut || tick(&mut visits, check))?;
        let root = population.content_hash().to_owned();
        let mappings = population.mapping_hashes().map(str::to_owned);
        check()?;
        self.sources[index].population_hash = Some(root);
        self.sources[index].event_defined = Some(event_defined);
        self.sources[index].mapping_hashes = Some(mappings);
        self.visits = visits;
        Ok(())
    }
    pub fn finish(
        &self,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationDependencyCohortPopulation> {
        check()?;
        if self.sources.iter().any(|s| s.population_hash.is_none()) {
            return Err(conflict("validation_dependency_metric_missing_source").into());
        }
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let inventory = self.graph.inventory();
        let mut facts = Vec::with_capacity(self.sources.len());
        for publication in inventory.sources() {
            check()?;
            facts.push(
                inventory
                    .projection(publication.scenario_id)?
                    .ok_or_else(|| conflict("validation_dependency_metric_projection"))?
                    .facts(),
            );
        }
        let entries =
            facts.iter().map(|f| f.groups.len()).sum::<usize>() + self.graph.graph().groups.len();
        let workspace = entries
            .checked_mul(9 * 128)
            .ok_or_else(|| capacity("validation_dependency_metric_bytes"))?;
        let held = budget(
            maximum,
            &[
                reserved,
                self.retained_bytes()?,
                workspace,
                workspace,
                workspace,
                SCRATCH,
            ],
        )?;
        let mut visits = self.visits;
        let track = inventory.manifest().track;
        let (main_test, source_test) = state::summarize(
            &facts,
            self.graph.graph(),
            self.graph.scopes(),
            &self.sources,
            track == ResearchTrack::Common,
            &mut || tick(&mut visits, check),
        )?;
        let mut result = ValidationDependencyCohortPopulation {
            version: VERSION,
            graph_hash: self.graph.content_hash().into(),
            pair: self.pair,
            track,
            continuous_response_applicable: matches!(
                inventory.manifest().target.response,
                ResearchResponse::Continuous {}
            ),
            sources: self.sources.clone(),
            main_test,
            source_test,
            reference_visits: visits,
            content_hash: String::new(),
            retained: 0,
        };
        let bytes = size(&result, maximum)?;
        budget(maximum, &[held, bytes, bytes, bytes, SCRATCH])?;
        check()?;
        result.content_hash = content_hash(&(VERSION, &result))?;
        result.retained = budget(
            maximum,
            &[
                size(&result, maximum)?,
                inventory.registered_samples() * 2,
                SCRATCH,
            ],
        )?;
        check()?;
        Ok(result)
    }
    pub fn scenario_source_index(&self, scenario: &str) -> Result<Option<usize>> {
        let scenario = self
            .graph
            .inventory()
            .scenarios()
            .iter()
            .find(|s| s.scenario_id == scenario)
            .ok_or_else(|| conflict("validation_dependency_metric_scenario"))?;
        Ok(match scenario.binding {
            ValidationDependencyScenarioBinding::Actual { source_index }
            | ValidationDependencyScenarioBinding::ReusedMain { source_index } => {
                Some(source_index)
            }
            ValidationDependencyScenarioBinding::NoAlternativeSelected => None,
        })
    }
}

#[cfg(test)]
#[path = "validation_dependency_cohorts_tests.rs"]
mod tests;
