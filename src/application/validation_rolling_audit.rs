//! Complete actual rolling audit. Missing sources cannot turn into a successful subset.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_samples::ResearchSampleCounts,
    validation_dependency_graph::ValidationCompleteDependencyGraph,
    validation_dependency_inventory::{
        ValidationDependencyScenario, ValidationDependencyScenarioBinding as Binding,
    },
    validation_manifest::ValidationScenarioKind,
    validation_rolling_labels::ValidationRollingLabelSource,
};
use crate::domain::{
    outcome_measure::OutcomeStatus,
    policy::content_hash,
    state_inputs::conflict,
    validation_dependency_scopes::ValidationDependencyScopeCounts,
    validation_rolling::{
        RollingClock, RollingSource, ValidationRollingAuditFacts, audit_rolling_sources,
    },
    validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-rolling-audit-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

/// ```compile_fail
/// let _: dx::application::validation_rolling_audit::ValidationRollingCollector<'_, '_, '_> = serde_json::from_str("{}").unwrap();
/// ```
pub struct ValidationRollingCollector<'g, 'i, 'p> {
    graph: &'g ValidationCompleteDependencyGraph<'i, 'p>,
    labels: Vec<Option<ValidationRollingLabelSource>>,
    visits: usize,
}

#[derive(Debug, Serialize)]
pub struct ValidationRollingSourceAudit {
    pub scenario_id: String,
    pub fold_id: String,
    pub fold_index: usize,
    pub main: bool,
    pub final_holdout: bool,
    pub source_hash: String,
    pub projection_hash: String,
    pub labels_hash: String,
    pub original_counts: ResearchSampleCounts,
}

/// Only complete actual graph/label bindings construct this audit, never caller coordinates.
/// ```compile_fail
/// let _: dx::application::validation_rolling_audit::ValidationCompleteRollingAudit = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(a: &mut dx::application::validation_rolling_audit::ValidationCompleteRollingAudit) {
///     a.facts().observations.clear();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationCompleteRollingAudit {
    version: &'static str,
    graph_hash: String,
    inventory_hash: String,
    scenarios: Vec<ValidationDependencyScenario>,
    sources: Vec<ValidationRollingSourceAudit>,
    main_test: ValidationDependencyScopeCounts,
    final_test: ValidationDependencyScopeCounts,
    facts: ValidationRollingAuditFacts,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationCompleteRollingAudit {
    pub fn graph_hash(&self) -> &str {
        &self.graph_hash
    }
    pub fn inventory_hash(&self) -> &str {
        &self.inventory_hash
    }
    pub fn sources(&self) -> &[ValidationRollingSourceAudit] {
        &self.sources
    }
    pub fn scenarios(&self) -> &[ValidationDependencyScenario] {
        &self.scenarios
    }
    pub fn main_test(&self) -> &ValidationDependencyScopeCounts {
        &self.main_test
    }
    pub fn final_test(&self) -> &ValidationDependencyScopeCounts {
        &self.final_test
    }
    pub fn facts(&self) -> &ValidationRollingAuditFacts {
        &self.facts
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
    pub fn scenario_source(&self, id: &str) -> Result<Option<&ValidationRollingSourceAudit>> {
        let s = self
            .scenarios
            .iter()
            .find(|s| s.scenario_id == id)
            .ok_or_else(|| conflict("validation_rolling_scenario"))?;
        Ok(match s.binding {
            Binding::Actual { source_index } | Binding::ReusedMain { source_index } => {
                Some(&self.sources[source_index])
            }
            Binding::NoAlternativeSelected => None,
        })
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
        .ok_or_else(|| capacity("validation_rolling_audit_visits"))?;
    Ok(())
}

impl<'g, 'i, 'p> ValidationRollingCollector<'g, 'i, 'p> {
    pub fn new(
        graph: &'g ValidationCompleteDependencyGraph<'i, 'p>,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        bytes(&[reserved, graph.retained_bytes(), SCRATCH])?;
        let mut visits = graph.scopes().reference_visits;
        tick(&mut visits, check)?;
        Ok(Self {
            graph,
            labels: (0..graph.inventory().sources().len())
                .map(|_| None)
                .collect(),
            visits,
        })
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn accepted_sources(&self) -> usize {
        self.labels.iter().filter(|s| s.is_some()).count()
    }
    /// Includes the graph and complete compact sources; other live original readers remain extra.
    pub fn retained_bytes(&self) -> Result<usize> {
        self.labels
            .iter()
            .try_fold(bytes(&[self.graph.retained_bytes(), SCRATCH])?, |n, s| {
                bytes(&[n, s.as_ref().map_or(0, |s| s.retained_bytes())])
            })
    }
    pub fn accept(
        &mut self,
        labels: ValidationRollingLabelSource,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        bytes(&[
            reserved,
            self.retained_bytes()?,
            labels.retained_bytes(),
            SCRATCH,
        ])?;
        let inventory = self.graph.inventory();
        let index = inventory
            .sources()
            .iter()
            .position(|s| s.source_hash == labels.source_hash())
            .ok_or_else(|| conflict("validation_rolling_audit_source"))?;
        if self.labels[index].is_some() || labels.starting_reference_visits() < self.visits {
            return Err(conflict("validation_rolling_audit_source_prefix").into());
        }
        let publication = &inventory.sources()[index];
        let projection = inventory
            .projection(publication.scenario_id)?
            .expect("actual complete source");
        let scenario = inventory
            .manifest()
            .scenarios
            .iter()
            .find(|s| s.scenario_id == publication.scenario_id)
            .ok_or_else(|| conflict("validation_rolling_audit_scenario"))?;
        let fold = inventory
            .manifest()
            .folds
            .iter()
            .find(|f| f.fold_id == scenario.fold_id)
            .ok_or_else(|| conflict("validation_rolling_audit_fold"))?;
        let partitions = match &scenario.evaluation {
            ValidationScenarioKind::TrainingWindow { partitions, .. } => partitions,
            _ => &fold.partitions,
        };
        if labels.dependency_source_hash() != publication.dependency_source_hash
            || labels.projection_hash() != publication.projection_hash
            || labels.dependency_hash() != projection.facts().original_dependency_hash
            || labels.target() != &inventory.manifest().target
            || labels.partitions() != partitions
            || labels.rows().len() != publication.registered_samples
            || labels.original_counts().registered != publication.registered_samples
        {
            return Err(conflict("validation_rolling_audit_original_binding").into());
        }
        let mut visits = labels.reference_visits();
        tick(&mut visits, check)?;
        for (ordinal, (label, original)) in labels
            .rows()
            .iter()
            .zip(&projection.facts().rows)
            .enumerate()
        {
            tick(&mut visits, check)?;
            if label.ordinal != ordinal
                || label.sample_id != original.sample_id
                || label.sample_hash != original.sample_hash
                || label.observation_id != original.observation_id
                || label.coordinate.snapshot_id != original.snapshot_id
                || label.stage != original.isolation.stage
                || label.label.as_ref().map(|l| &l.label_hash)
                    != original.isolation.interval.label_hash.as_ref()
            {
                return Err(conflict("validation_rolling_audit_original_row").into());
            }
        }
        check()?;
        self.labels[index] = Some(labels);
        self.visits = visits;
        Ok(())
    }
    pub fn finish(
        &self,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationCompleteRollingAudit> {
        check()?;
        if self.accepted_sources() != self.labels.len() || previous_visits < self.visits {
            return Err(conflict("validation_rolling_audit_incomplete").into());
        }
        let held = bytes(&[reserved, self.retained_bytes()?, SCRATCH])?;
        let inventory = self.graph.inventory();
        let manifest = inventory.manifest();
        let mut views = Vec::with_capacity(self.labels.len());
        let mut metadata = Vec::with_capacity(self.labels.len());
        let mut final_source = None;
        let mut visits = previous_visits;
        for (index, publication) in inventory.sources().iter().enumerate() {
            tick(&mut visits, check)?;
            let labels = self.labels[index]
                .as_ref()
                .expect("complete sources checked");
            let scenario = manifest
                .scenarios
                .iter()
                .find(|s| s.scenario_id == publication.scenario_id)
                .ok_or_else(|| conflict("validation_rolling_audit_scenario"))?;
            let fold = manifest
                .folds
                .iter()
                .position(|f| f.fold_id == scenario.fold_id)
                .ok_or_else(|| conflict("validation_rolling_audit_fold"))?;
            let main = matches!(scenario.evaluation, ValidationScenarioKind::Main { .. });
            let final_holdout = main && scenario.fold_id == manifest.final_holdout_fold_id;
            if final_holdout {
                final_source = Some(index);
            }
            views.push(RollingSource {
                fold,
                main,
                partitions: labels.partitions(),
                rows: &inventory
                    .projection(publication.scenario_id)?
                    .expect("actual complete source")
                    .facts()
                    .rows,
            });
            metadata.push(ValidationRollingSourceAudit {
                scenario_id: publication.scenario_id.into(),
                fold_id: scenario.fold_id.clone(),
                fold_index: fold,
                main,
                final_holdout,
                source_hash: publication.source_hash.into(),
                projection_hash: publication.projection_hash.into(),
                labels_hash: labels.content_hash().into(),
                original_counts: labels.original_counts().clone(),
            });
        }
        let final_source =
            final_source.ok_or_else(|| conflict("validation_rolling_audit_final"))?;
        let facts = audit_rolling_sources(
            &views,
            final_source,
            &|r| {
                let label = self.labels[r.source_index]
                    .as_ref()
                    .expect("complete sources checked")
                    .rows()[r.ordinal]
                    .label
                    .as_ref();
                Ok(label.map(|l| RollingClock {
                    read_as_of: l.label_read_as_of,
                    version_visible: l.selected.as_ref().map(|s| s.version.visible_from),
                    knowledge_floor: l.selected.as_ref().and_then(|s| s.knowledge_floor),
                    label_end: l.actual_label_end,
                    evidence_available: l.required_evidence_available_at,
                    outcome_available: l.outcome_available_at,
                    value_known: l.value_known,
                    observed: l.status == Some(OutcomeStatus::Observed),
                    temporal_eligible: l.temporal_eligible,
                    research_eligible: l.research_eligible,
                }))
            },
            visits,
            held,
            &check,
        )?;
        visits = facts.reference_visits;
        let meta = size(
            &(
                &metadata,
                inventory.scenarios(),
                &self.graph.scopes().main_test,
                &self.graph.scopes().source_test[final_source],
            ),
            ValidationRules::baseline().maximum_frozen_bytes,
        )?;
        bytes(&[held, facts.retained_bytes, meta, meta, meta, SCRATCH])?;
        let mut out = ValidationCompleteRollingAudit {
            version: VERSION,
            graph_hash: self.graph.content_hash().into(),
            inventory_hash: inventory.content_hash().into(),
            scenarios: inventory.scenarios().to_vec(),
            sources: metadata,
            main_test: self.graph.scopes().main_test.clone(),
            final_test: self.graph.scopes().source_test[final_source].clone(),
            facts,
            content_hash: String::new(),
            retained: 0,
            visits: 0,
        };
        let encoded = size(&out, ValidationRules::baseline().maximum_frozen_bytes)?;
        bytes(&[held, encoded, encoded, encoded, encoded, SCRATCH])?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = bytes(&[encoded, encoded, SCRATCH])?;
        out.visits = visits;
        check()?;
        Ok(out)
    }
}
