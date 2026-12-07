//! Fixed registration-time stages. Actual source outcomes and statistical units are frozen later.
use super::{
    comparison_queries::ComparisonReadContext,
    error::Result,
    validation_dependency_inventory::{
        ValidationDependencyScenario, ValidationDependencyScenarioBinding, layout,
    },
    validation_manifest::{ValidationModelAlternative, ValidationScenarioKind},
    validation_protocol::ValidationProtocolRequest,
    validation_sources::ValidationSourceSelection,
};
use crate::domain::{
    error::DomainError,
    policy::content_hash,
    state_inputs::{conflict, encoded_size},
    validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-parent-plan-v1";
const SCRATCH: usize = 512 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationCoordinationKind {
    RegisterProtocol,
    EnsureResearch,
    BindResearchOutcome,
    EnsureComparison,
    BindComparisonOutcome,
    BindOriginalComparison,
}
#[derive(Debug, Serialize)]
pub struct ValidationCoordinationAction {
    pub kind: ValidationCoordinationKind,
    pub work_key: String,
}
#[derive(Debug, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ValidationSourceCoordination {
    RegisteredRun {
        research_intent_key: String,
        research_build_fingerprint: String,
        comparison_intent_key: String,
        comparison_build_fingerprint: String,
    },
    RetrospectiveReview {
        comparison: ComparisonReadContext,
    },
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationParentStageKind {
    Source {
        source_index: usize,
        scenario_id: String,
        fold_id: String,
        /// Complete declared selection, not a proof of an actual publication.
        selection_hash: String,
        coordination: Box<ValidationSourceCoordination>,
        /// Possible actions on the successful path. Failed children do not require fabricated work.
        actions: Vec<ValidationCoordinationAction>,
    },
    /// No input count or statistical unit list is invented before complete original outcomes exist.
    Statistics,
}
#[derive(Debug, Serialize)]
pub struct ValidationParentStage {
    pub ordinal: usize,
    pub work: ValidationParentStageKind,
    pub content_hash: String,
}
/// Fixed declaration only. It cannot certify registration, completed stages or actual source counts.
/// ```compile_fail
/// let _: dx::application::validation_parent_plan::ValidationParentPlan = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn remove_source(p: &mut dx::application::validation_parent_plan::ValidationParentPlan) {
///     p.stages().remove(0);
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationParentPlan {
    version: &'static str,
    protocol_hash: String,
    build_fingerprint: String,
    scenarios: Vec<ValidationDependencyScenario>,
    registration: ValidationCoordinationAction,
    stages: Vec<ValidationParentStage>,
    coordination_units_upper_bound: usize,
    statistics_unit_capacity: usize,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "fixed parent and statistical work share the original validation budget",
    )
}
fn bytes(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, p| {
        n.checked_add(*p)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_parent_bytes").into())
    })
}
fn tick(used: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *used = used
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_parent_visits"))?;
    Ok(())
}
fn action(
    protocol_hash: &str,
    stage: Option<usize>,
    kind: ValidationCoordinationKind,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<ValidationCoordinationAction> {
    tick(visits, check)?;
    Ok(ValidationCoordinationAction {
        kind,
        work_key: content_hash(&(VERSION, "coordination", protocol_hash, stage, kind))?,
    })
}
impl ValidationParentPlan {
    pub fn new(
        request: &ValidationProtocolRequest,
        build: &str,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        if previous_visits > ValidationRules::baseline().maximum_visits {
            return Err(capacity("validation_parent_visits").into());
        }
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        let rules = ValidationRules::baseline();
        let encoded = encoded_size(request, rules.maximum_request_bytes)?;
        // Original request, normalization temporaries and hash tree/encoding share this reservation.
        let held = bytes(&[
            reserved, encoded, encoded, encoded, encoded, encoded, encoded, SCRATCH,
        ])?;
        let protocol_hash = request.content_hash(build)?;
        let normalized = request.normalized()?;
        let (scenarios, sources) = layout(&normalized.manifest, check)?;
        let registration = action(
            &protocol_hash,
            None,
            ValidationCoordinationKind::RegisterProtocol,
            &mut visits,
            check,
        )?;
        let mut stages = Vec::with_capacity(sources + 1);
        let mut coordination_units = 1usize;
        for (scenario, binding) in normalized.manifest.scenarios.iter().zip(&scenarios) {
            tick(&mut visits, check)?;
            let ValidationDependencyScenarioBinding::Actual { source_index } = binding.binding
            else {
                continue;
            };
            if source_index != stages.len() {
                return Err(conflict("validation_parent_source_order").into());
            }
            let source = match &scenario.evaluation {
                ValidationScenarioKind::Main { source }
                | ValidationScenarioKind::TrainingWindow { source, .. } => source.as_ref(),
                ValidationScenarioKind::ModelVersion {
                    alternative: ValidationModelAlternative::Selected { source },
                    ..
                } => source.as_ref(),
                _ => return Err(conflict("validation_parent_source_kind").into()),
            };
            let (coordination, kinds) = match source {
                ValidationSourceSelection::RegisteredRun {
                    research,
                    research_build_fingerprint,
                    comparison,
                    comparison_build_fingerprint,
                } => (
                    ValidationSourceCoordination::RegisteredRun {
                        research_intent_key: research.intent_key.clone(),
                        research_build_fingerprint: research_build_fingerprint.clone(),
                        comparison_intent_key: comparison.intent_key.clone(),
                        comparison_build_fingerprint: comparison_build_fingerprint.clone(),
                    },
                    vec![
                        ValidationCoordinationKind::EnsureResearch,
                        ValidationCoordinationKind::BindResearchOutcome,
                        ValidationCoordinationKind::EnsureComparison,
                        ValidationCoordinationKind::BindComparisonOutcome,
                    ],
                ),
                ValidationSourceSelection::RetrospectiveReview { comparison } => (
                    ValidationSourceCoordination::RetrospectiveReview {
                        comparison: comparison.clone(),
                    },
                    vec![ValidationCoordinationKind::BindOriginalComparison],
                ),
            };
            let mut actions = Vec::with_capacity(kinds.len());
            for kind in kinds {
                actions.push(action(
                    &protocol_hash,
                    Some(source_index),
                    kind,
                    &mut visits,
                    check,
                )?);
            }
            coordination_units = coordination_units
                .checked_add(actions.len())
                .filter(|n| *n < rules.maximum_work_units)
                .ok_or_else(|| capacity("validation_parent_work_units"))?;
            let work = ValidationParentStageKind::Source {
                source_index,
                scenario_id: scenario.scenario_id.clone(),
                fold_id: scenario.fold_id.clone(),
                selection_hash: content_hash(&(VERSION, "selection", source))?,
                coordination: Box::new(coordination),
                actions,
            };
            let hash = content_hash(&(VERSION, "stage", &protocol_hash, source_index, &work))?;
            stages.push(ValidationParentStage {
                ordinal: source_index,
                work,
                content_hash: hash,
            });
        }
        if stages.len() != sources || sources == 0 {
            return Err(conflict("validation_parent_sources").into());
        }
        tick(&mut visits, check)?;
        let work = ValidationParentStageKind::Statistics;
        let hash = content_hash(&(VERSION, "stage", &protocol_hash, sources, &work))?;
        stages.push(ValidationParentStage {
            ordinal: sources,
            work,
            content_hash: hash,
        });
        let mut out = Self {
            version: VERSION,
            protocol_hash,
            build_fingerprint: build.into(),
            scenarios,
            registration,
            stages,
            coordination_units_upper_bound: coordination_units,
            statistics_unit_capacity: rules.maximum_work_units - coordination_units,
            content_hash: String::new(),
            retained: 0,
            reference_visits: 0,
        };
        let size = encoded_size(&out, rules.maximum_frozen_bytes)?;
        bytes(&[held, size, size, size])?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = bytes(&[encoded_size(&out, rules.maximum_frozen_bytes)?, SCRATCH])?;
        out.reference_visits = visits;
        bytes(&[reserved, out.retained])?;
        check()?;
        Ok(out)
    }
    /// Immutable M1 total_units: one stage per actual source selection plus one statistics stage.
    pub fn total_stages(&self) -> usize {
        self.stages.len()
    }
    pub fn stages(&self) -> &[ValidationParentStage] {
        &self.stages
    }
    pub fn scenarios(&self) -> &[ValidationDependencyScenario] {
        &self.scenarios
    }
    pub fn registration(&self) -> &ValidationCoordinationAction {
        &self.registration
    }
    pub fn protocol_hash(&self) -> &str {
        &self.protocol_hash
    }
    pub fn build_fingerprint(&self) -> &str {
        &self.build_fingerprint
    }
    pub fn coordination_units_upper_bound(&self) -> usize {
        self.coordination_units_upper_bound
    }
    pub fn statistics_unit_capacity(&self) -> usize {
        self.statistics_unit_capacity
    }
    /// Capacity arithmetic only, not an input-count proof or a completed statistical plan.
    /// Reserving the full coordination path does not mark skipped actions completed.
    pub fn check_statistics_capacity(&self, units: usize) -> Result<usize> {
        if units == 0 {
            return Err(conflict("validation_parent_missing_statistics").into());
        }
        self.coordination_units_upper_bound
            .checked_add(units)
            .filter(|n| *n <= ValidationRules::baseline().maximum_work_units)
            .ok_or_else(|| capacity("validation_parent_work_units").into())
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
}

#[cfg(test)]
#[path = "validation_parent_plan_tests.rs"]
mod tests;
