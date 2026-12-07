//! Actual Test observations for exposure lookup, not evidence that any holdout was unused.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_dependency_graph::ValidationCompleteDependencyGraph,
    validation_dependency_inventory::{
        ValidationDependencyScenario, ValidationDependencyScenarioBinding,
    },
    validation_manifest::ValidationScenarioKind,
};
use crate::domain::{
    episode_contract::digest,
    policy::content_hash,
    research_partitions::ResearchStage,
    research_request::{ResearchMetric, ResearchPartition, ResearchTarget, ResearchTrack},
    state_inputs::conflict,
    validation_dependency_projection::ValidationDependencyObservation,
    validation_rules::ValidationRules,
};
use chrono::NaiveDate;
use serde::Serialize;
use std::collections::BTreeSet;

const VERSION: &str = "m4-validation-observation-inventory-v1";
const SCOPE_VERSION: &str = "m4-validation-test-observations-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationObservationTarget {
    pub horizon: usize,
    pub metric: ResearchMetric,
}
impl From<&ResearchTarget> for ValidationObservationTarget {
    fn from(target: &ResearchTarget) -> Self {
        Self {
            horizon: target.horizon,
            metric: target.metric,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ValidationObservationKey {
    pub session_date: NaiveDate,
    pub observation_id: String,
}

/// Only an actual complete source inventory grants this immutable scope.
/// ```compile_fail
/// let _: dx::application::validation_observation_scope::ValidationTestObservationScope = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationTestObservationScope {
    target: ValidationObservationTarget,
    physical_rows: usize,
    observations: Vec<ValidationObservationKey>,
    /// Canonical target and unique observations only; physical duplicates stay in the audit.
    observation_scope_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationTestObservationScope {
    pub fn target(&self) -> ValidationObservationTarget {
        self.target
    }
    pub fn physical_rows(&self) -> usize {
        self.physical_rows
    }
    pub fn observations(&self) -> &[ValidationObservationKey] {
        &self.observations
    }
    pub fn observation_scope_hash(&self) -> &str {
        &self.observation_scope_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

#[derive(Debug, Serialize)]
pub struct ValidationObservationSource {
    pub scenario_id: String,
    pub source_hash: String,
    pub projection_hash: String,
    pub test_window: ResearchPartition,
    pub scope: ValidationTestObservationScope,
}

/// Complete actual sources, preserving all scenario bindings and distinct audit/observation roots.
/// ```compile_fail
/// fn omit(p: &mut dx::application::validation_observation_scope::ValidationTestObservationInventory) {
///     p.sources().clear();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationTestObservationInventory {
    version: &'static str,
    dependency_graph_hash: String,
    original_inventory_hash: String,
    original_target: ResearchTarget,
    original_track: ResearchTrack,
    scenarios: Vec<ValidationDependencyScenario>,
    sources: Vec<ValidationObservationSource>,
    main_sources: Vec<usize>,
    final_source: usize,
    all_test: ValidationTestObservationScope,
    main_test: ValidationTestObservationScope,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationTestObservationInventory {
    pub fn sources(&self) -> &[ValidationObservationSource] {
        &self.sources
    }
    pub fn scenarios(&self) -> &[ValidationDependencyScenario] {
        &self.scenarios
    }
    pub fn all_test(&self) -> &ValidationTestObservationScope {
        &self.all_test
    }
    pub fn main_test(&self) -> &ValidationTestObservationScope {
        &self.main_test
    }
    pub fn final_test(&self) -> &ValidationTestObservationScope {
        &self.sources[self.final_source].scope
    }
    pub fn scenario_test(
        &self,
        scenario_id: &str,
    ) -> Result<Option<&ValidationTestObservationScope>> {
        let scenario = self
            .scenarios
            .iter()
            .find(|s| s.scenario_id == scenario_id)
            .ok_or_else(|| conflict("validation_observation_scenario"))?;
        Ok(match scenario.binding {
            ValidationDependencyScenarioBinding::Actual { source_index }
            | ValidationDependencyScenarioBinding::ReusedMain { source_index } => {
                Some(&self.sources[source_index].scope)
            }
            ValidationDependencyScenarioBinding::NoAlternativeSelected => None,
        })
    }
    pub fn dependency_graph_hash(&self) -> &str {
        &self.dependency_graph_hash
    }
    pub fn original_inventory_hash(&self) -> &str {
        &self.original_inventory_hash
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

fn bytes(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_observation_visits"))?;
    Ok(())
}

// Private arithmetic accepts synthetic rows for focused tests; the public adapter takes only
// complete original authority. Counting never filters label/prediction/isolation eligibility.
pub(crate) fn canonical_scope<'a>(
    target: ValidationObservationTarget,
    keys: impl IntoIterator<Item = (NaiveDate, &'a str)>,
    physical_rows: usize,
    held: usize,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<ValidationTestObservationScope> {
    if physical_rows > ValidationRules::baseline().maximum_total_samples {
        return Err(capacity("validation_observation_rows").into());
    }
    bytes(&[held, SCRATCH])?;
    let mut seen = BTreeSet::new();
    let mut count = 0usize;
    for (date, id) in keys {
        tick(visits, check)?;
        if !digest(id) || count == physical_rows {
            return Err(conflict("validation_observation_keys").into());
        }
        // Node/key, final vector and canonical JSON tree/encoding remain jointly bounded.
        bytes(&[held, (seen.len() + 1) * 1024, SCRATCH])?;
        seen.insert((date, id));
        count += 1;
    }
    if count != physical_rows {
        return Err(conflict("validation_observation_count").into());
    }
    let observations: Vec<_> = seen
        .into_iter()
        .map(|(session_date, observation_id)| ValidationObservationKey {
            session_date,
            observation_id: observation_id.into(),
        })
        .collect();
    let mut result = ValidationTestObservationScope {
        target,
        physical_rows,
        observations,
        observation_scope_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let n = size(&result, ValidationRules::baseline().maximum_frozen_bytes)?;
    bytes(&[held, n, n, n, n, n, SCRATCH])?;
    tick(visits, check)?;
    result.observation_scope_hash = content_hash(&(SCOPE_VERSION, target, &result.observations))?;
    result.retained = bytes(&[n, n, SCRATCH])?;
    result.visits = *visits;
    check()?;
    Ok(result)
}

fn test_keys(rows: &[ValidationDependencyObservation]) -> impl Iterator<Item = (NaiveDate, &str)> {
    rows.iter()
        .filter(|r| r.isolation.stage == Some(ResearchStage::Test))
        .map(|r| (r.session_date, r.observation_id.as_str()))
}

pub(crate) fn union_scope(
    target: ValidationObservationTarget,
    scopes: &[&ValidationTestObservationScope],
    held: usize,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<ValidationTestObservationScope> {
    if scopes.iter().any(|s| s.target != target) {
        return Err(conflict("validation_observation_union_target").into());
    }
    let physical_rows: usize = scopes.iter().map(|s| s.physical_rows).sum();
    if physical_rows > ValidationRules::baseline().maximum_total_samples {
        return Err(capacity("validation_observation_union_rows").into());
    }
    // Merge unique keys, preserving the original physical denominator independently.
    let mut out = canonical_scope(
        target,
        scopes.iter().flat_map(|s| {
            s.observations
                .iter()
                .map(|r| (r.session_date, r.observation_id.as_str()))
        }),
        scopes.iter().map(|s| s.observations.len()).sum(),
        held,
        visits,
        check,
    )?;
    out.physical_rows = physical_rows;
    Ok(out)
}

/// `reserved` covers live objects other than the graph (which includes its complete inventory).
pub fn prepare_validation_test_observations(
    graph: &ValidationCompleteDependencyGraph<'_, '_>,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationTestObservationInventory> {
    check()?;
    if previous_visits < graph.scopes().reference_visits {
        return Err(conflict("validation_observation_visit_prefix").into());
    }
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    let inventory = graph.inventory();
    let manifest = inventory.manifest();
    let target = ValidationObservationTarget::from(&manifest.target);
    let base = bytes(&[reserved, graph.retained_bytes(), SCRATCH])?;
    let mut held = bytes(&[
        base,
        size(manifest, ValidationRules::baseline().maximum_request_bytes)?,
        SCRATCH,
    ])?;
    let mut sources = Vec::with_capacity(inventory.sources().len());
    let mut main_sources = Vec::with_capacity(manifest.folds.len());
    let mut final_source = None;
    for (index, publication) in inventory.sources().iter().enumerate() {
        tick(&mut visits, check)?;
        let scenario = manifest
            .scenarios
            .iter()
            .find(|s| s.scenario_id == publication.scenario_id)
            .ok_or_else(|| conflict("validation_observation_source"))?;
        let fold = manifest
            .folds
            .iter()
            .find(|f| f.fold_id == scenario.fold_id)
            .ok_or_else(|| conflict("validation_observation_fold"))?;
        let partitions = match &scenario.evaluation {
            ValidationScenarioKind::TrainingWindow { partitions, .. } => partitions,
            ValidationScenarioKind::Main { .. } => {
                main_sources.push(index);
                if scenario.fold_id == manifest.final_holdout_fold_id {
                    final_source = Some(index);
                }
                &fold.partitions
            }
            _ => &fold.partitions,
        };
        let projection = inventory
            .projection(publication.scenario_id)?
            .ok_or_else(|| conflict("validation_observation_projection"))?;
        let mut test_rows = 0;
        for row in &projection.facts().rows {
            tick(&mut visits, check)?;
            test_rows += usize::from(row.isolation.stage == Some(ResearchStage::Test));
        }
        if test_rows != graph.scopes().source_test[index].physical_rows {
            return Err(conflict("validation_observation_source_count").into());
        }
        let scope = canonical_scope(
            target,
            test_keys(&projection.facts().rows),
            test_rows,
            held,
            &mut visits,
            check,
        )?;
        held = bytes(&[held, scope.retained, 1024])?;
        sources.push(ValidationObservationSource {
            scenario_id: publication.scenario_id.into(),
            source_hash: publication.source_hash.into(),
            projection_hash: publication.projection_hash.into(),
            test_window: partitions.test.clone(),
            scope,
        });
    }
    let all_test = union_scope(
        target,
        &sources.iter().map(|s| &s.scope).collect::<Vec<_>>(),
        held,
        &mut visits,
        check,
    )?;
    held = bytes(&[held, all_test.retained])?;
    let main_test = union_scope(
        target,
        &main_sources
            .iter()
            .map(|i| &sources[*i].scope)
            .collect::<Vec<_>>(),
        held,
        &mut visits,
        check,
    )?;
    if main_test.physical_rows != graph.scopes().main_test.physical_rows
        || main_test.observations.len() != graph.scopes().main_test.representative_rows
    {
        return Err(conflict("validation_observation_main_scope").into());
    }
    let mut out = ValidationTestObservationInventory {
        version: VERSION,
        dependency_graph_hash: graph.content_hash().into(),
        original_inventory_hash: inventory.content_hash().into(),
        original_target: manifest.target.clone(),
        original_track: manifest.track,
        scenarios: inventory.scenarios().to_vec(),
        sources,
        main_sources,
        final_source: final_source.ok_or_else(|| conflict("validation_observation_final"))?,
        all_test,
        main_test,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let n = size(&out, ValidationRules::baseline().maximum_frozen_bytes)?;
    bytes(&[base, n, n, n, n, n, SCRATCH])?;
    tick(&mut visits, check)?;
    out.content_hash = content_hash(&(VERSION, &out))?;
    out.retained = bytes(&[n, n, SCRATCH])?;
    out.visits = visits;
    check()?;
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationObservationOverlapKind {
    DifferentTarget,
    EmptyScope,
    Disjoint,
    Overlap,
}
#[derive(Debug, Serialize)]
pub struct ValidationObservationOverlap {
    pub kind: ValidationObservationOverlapKind,
    pub left_scope_hash: String,
    pub right_scope_hash: String,
    pub left_observations: usize,
    pub right_observations: usize,
    pub shared: Vec<ValidationObservationKey>,
    pub reference_visits: usize,
}

/// Complete canonical intersection. Disjoint/empty/different-target never proves unexposed.
pub fn compare_validation_test_observations(
    left: &ValidationTestObservationScope,
    right: &ValidationTestObservationScope,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationObservationOverlap> {
    if previous_visits < left.visits.max(right.visits) {
        return Err(conflict("validation_observation_overlap_prefix").into());
    }
    let held = bytes(&[reserved, left.retained, right.retained, SCRATCH])?;
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    let mut shared = Vec::new();
    let kind = if left.target != right.target {
        ValidationObservationOverlapKind::DifferentTarget
    } else if left.observations.is_empty() || right.observations.is_empty() {
        ValidationObservationOverlapKind::EmptyScope
    } else {
        let (mut l, mut r) = (0, 0);
        while l < left.observations.len() && r < right.observations.len() {
            tick(&mut visits, check)?;
            match left.observations[l].cmp(&right.observations[r]) {
                std::cmp::Ordering::Less => l += 1,
                std::cmp::Ordering::Greater => r += 1,
                std::cmp::Ordering::Equal => {
                    bytes(&[held, (shared.len() + 1) * 1024])?;
                    shared.push(left.observations[l].clone());
                    l += 1;
                    r += 1;
                }
            }
        }
        if shared.is_empty() {
            ValidationObservationOverlapKind::Disjoint
        } else {
            ValidationObservationOverlapKind::Overlap
        }
    };
    let out = ValidationObservationOverlap {
        kind,
        left_scope_hash: left.observation_scope_hash.clone(),
        right_scope_hash: right.observation_scope_hash.clone(),
        left_observations: left.observations.len(),
        right_observations: right.observations.len(),
        shared,
        reference_visits: visits,
    };
    let n = size(&out, ValidationRules::baseline().maximum_frozen_bytes)?;
    bytes(&[held, n, n, n, SCRATCH])?;
    check()?;
    Ok(out)
}

#[cfg(test)]
#[path = "validation_observation_scope_tests.rs"]
mod tests;
