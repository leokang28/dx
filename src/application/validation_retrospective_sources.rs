//! Complete retrospective preparation. No protocol registration, child ownership or Test eligibility.
use super::{
    comparison_queries::ComparisonReadContext,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    history_inputs::capacity,
    research_capability_sources::ResearchCapabilityInventory,
    validation_comparison_original::{
        ValidationComparisonOriginal, ValidationComparisonOriginalQuery,
        ValidationComparisonOriginalRepository,
    },
    validation_dependency_inventory::ValidationDependencyScenarioBinding as Binding,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_manifest::ValidationScenarioKind,
    validation_parent_plan::{
        ValidationParentPlan, ValidationParentStageKind, ValidationSourceCoordination,
    },
    validation_planning_inventory::{
        ValidationPlanningCoverage, ValidationPlanningInventory, ValidationPlanningOutcome,
    },
    validation_planning_source::ValidationPlanningSource,
    validation_protocol::ValidationProtocolRequest,
    validation_registered_sources::{RegistrationSourceCheck, candidates},
    validation_sensitivity::{
        ValidationSensitivityAssessment, ValidationSensitivityReason, assessment,
    },
    validation_sensitivity_source::{
        ValidationRegisteredModelRules, ValidationSensitivityParameters, registered,
        registered_validation_model_rules,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

const VERSION: &str = "m4-validation-retrospective-sources-v1";
const SCRATCH: usize = 64 * 1024;

pub struct ValidationRetrospectiveSourceQuery<'a> {
    pub request: &'a ValidationProtocolRequest,
    /// Other live data, excluding the borrowed request, which this preparation charges.
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
}

#[derive(Debug, Serialize)]
pub struct ValidationRetrospectiveSource {
    source_index: usize,
    scenario_id: String,
    fold_id: String,
    selection_hash: String,
    source_index_hash: String,
    research_preparation_hash: String,
    first_manifest_id: Uuid,
    capabilities: ResearchCapabilityInventory,
    parameters: ValidationSensitivityParameters,
    registered_rules: ValidationRegisteredModelRules,
    planning: ValidationPlanningSource,
}
impl ValidationRetrospectiveSource {
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn source_index_hash(&self) -> &str {
        &self.source_index_hash
    }
    pub fn first_manifest_id(&self) -> Uuid {
        self.first_manifest_id
    }
    pub fn capabilities(&self) -> &ResearchCapabilityInventory {
        &self.capabilities
    }
    pub fn parameters(&self) -> &ValidationSensitivityParameters {
        &self.parameters
    }
    pub fn registered_rules(&self) -> &ValidationRegisteredModelRules {
        &self.registered_rules
    }
    pub fn planning(&self) -> &ValidationPlanningSource {
        &self.planning
    }
}

/// Admission diagnostics only; statistical parameter differences, fitted state and rolling audit
/// are computed later from the complete evaluation inputs by the sensitivity pipeline.
#[derive(Debug, Serialize)]
pub struct ValidationRetrospectiveScenario {
    pub scenario_id: String,
    pub fold_id: String,
    pub source_index: Option<usize>,
    pub main_source_index: usize,
    pub assessment: ValidationSensitivityAssessment,
    pub reasons: Vec<ValidationSensitivityReason>,
}

/// Every selected source must be physically restored before this value can exist.
/// ```compile_fail
/// let _: dx::application::validation_retrospective_sources::ValidationRetrospectiveSources = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(p: &mut dx::application::validation_retrospective_sources::ValidationRetrospectiveSources) {
///     p.sources()[0].capabilities().matrix.research_eligible = true;
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationRetrospectiveSources {
    version: &'static str,
    request: Box<ValidationProtocolRequest>,
    parent: Box<ValidationParentPlan>,
    sources: Vec<ValidationRetrospectiveSource>,
    scenarios: Vec<ValidationRetrospectiveScenario>,
    coverage: ValidationPlanningCoverage,
    planning_inventory_hash: String,
    content_hash: String,
    #[serde(skip)]
    source_bytes_used: usize,
    #[serde(skip)]
    reference_visits: usize,
    #[serde(skip)]
    retained: usize,
}
impl ValidationRetrospectiveSources {
    pub fn request(&self) -> &ValidationProtocolRequest {
        &self.request
    }
    pub fn parent(&self) -> &ValidationParentPlan {
        &self.parent
    }
    pub fn sources(&self) -> &[ValidationRetrospectiveSource] {
        &self.sources
    }
    pub fn scenarios(&self) -> &[ValidationRetrospectiveScenario] {
        &self.scenarios
    }
    pub fn coverage(&self) -> &ValidationPlanningCoverage {
        &self.coverage
    }
    pub fn planning_inventory_hash(&self) -> &str {
        &self.planning_inventory_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn source_bytes_used(&self) -> usize {
        self.source_bytes_used
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

struct Builder {
    request: Box<ValidationProtocolRequest>,
    parent: Box<ValidationParentPlan>,
    sources: Vec<ValidationRetrospectiveSource>,
    base_bytes: usize,
    caller_bytes: usize,
    source_bytes: usize,
    visits: usize,
    physical: usize,
    logical: usize,
}
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn bytes(value: &impl Serialize) -> Result<usize> {
    size(value, ValidationRules::baseline().maximum_frozen_bytes)
}
fn count(value: usize, maximum: usize) -> Result<usize> {
    if value > maximum {
        Err(capacity("validation_retrospective_budget").into())
    } else {
        Ok(value)
    }
}
impl Builder {
    fn new(
        query: &ValidationRetrospectiveSourceQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let rules = ValidationRules::baseline();
        count(query.previous_source_bytes, rules.maximum_source_bytes)?;
        count(query.previous_visits, rules.maximum_visits)?;
        let input = size(query.request, rules.maximum_request_bytes)?;
        space(&[
            query.reserved_bytes,
            input,
            input,
            input,
            input,
            input,
            input,
            SCRATCH,
        ])?;
        let request = Box::new(query.request.normalized()?);
        let caller_bytes = space(&[query.reserved_bytes, input])?;
        let parent = Box::new(ValidationParentPlan::new(
            &request,
            crate::BUILD_FINGERPRINT,
            query.previous_visits,
            caller_bytes,
            check,
        )?);
        for stage in parent.stages() {
            if let ValidationParentStageKind::Source { coordination, .. } = &stage.work
                && !matches!(
                    coordination.as_ref(),
                    ValidationSourceCoordination::RetrospectiveReview { .. }
                )
            {
                return Err(conflict("validation_retrospective_source_mode").into());
            }
        }
        let base_bytes = space(&[
            caller_bytes,
            bytes(&request)?,
            parent.retained_bytes(),
            SCRATCH,
        ])?;
        let visits = parent.reference_visits();
        check()?;
        Ok(Self {
            request,
            parent,
            sources: Vec::new(),
            base_bytes,
            caller_bytes,
            source_bytes: query.previous_source_bytes,
            visits,
            physical: 0,
            logical: 0,
        })
    }
    fn len(&self) -> usize {
        self.parent.total_stages() - 1
    }
    fn context(&self, index: usize) -> Result<&ComparisonReadContext> {
        let stage = self
            .parent
            .stages()
            .get(index)
            .ok_or_else(|| conflict("validation_retrospective_source_order"))?;
        match &stage.work {
            ValidationParentStageKind::Source {
                coordination,
                source_index,
                ..
            } if *source_index == index => match coordination.as_ref() {
                ValidationSourceCoordination::RetrospectiveReview { comparison } => Ok(comparison),
                _ => Err(conflict("validation_retrospective_source_mode").into()),
            },
            _ => Err(conflict("validation_retrospective_source_order").into()),
        }
    }
    fn held(&self) -> Result<usize> {
        space(&[self.base_bytes, bytes(&self.sources)?])
    }
    fn accept(
        &mut self,
        index: usize,
        original: ValidationComparisonOriginal,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        check()?;
        let rules = &self.request.rules;
        if index != self.sources.len()
            || original.origin().view().context != *self.context(index)?
            || original.source_bytes_used() < self.source_bytes
            || original.reference_visits() < self.visits
        {
            return Err(conflict("validation_retrospective_source_order_or_budget").into());
        }
        count(original.source_bytes_used(), rules.maximum_source_bytes)?;
        count(original.reference_visits(), rules.maximum_visits)?;
        let ValidationParentStageKind::Source {
            scenario_id,
            fold_id,
            selection_hash,
            ..
        } = &self.parent.stages()[index].work
        else {
            return Err(conflict("validation_retrospective_source_order").into());
        };
        let research = original.research();
        // Evaluation binding itself charges the original origin and private model bodies.
        let other_live = space(&[self.held()?, bytes(research)?, bytes(original.summary())?])?;
        let source = ValidationEvaluationSource::bind(
            &self.request.manifest,
            scenario_id,
            original.origin(),
            original.summary().summary.models(),
            rules,
            other_live,
            check,
        )?;
        let planning = ValidationPlanningSource::capture(
            &self.request.manifest,
            &source,
            original.reference_visits(),
            0,
            check,
        )?;
        let aliases = self.parent.scenarios().iter().filter(|s| matches!(s.binding,
            Binding::Actual { source_index } | Binding::ReusedMain { source_index } if source_index == index)).count();
        let (physical, logical) = candidates(
            self.physical,
            self.logical,
            planning.original_counts().registered,
            aliases,
        )?;
        let schema = source.header.schema();
        let comparison = original.origin().registration().request();
        let input = bytes(&(
            &research.prepared.source.capabilities,
            &research.request,
            comparison,
            schema,
        ))?;
        space(&[
            self.held()?,
            original.retained_bytes(),
            source.retained_bytes(),
            planning.retained_bytes(),
            input,
            input,
            input,
            SCRATCH,
        ])?;
        let registered_rules = registered(
            &research.request.rules,
            &comparison.rules,
            schema.model_fields_version(),
            schema.feature_version(),
        )?;
        let fact = ValidationRetrospectiveSource {
            source_index: index,
            scenario_id: scenario_id.clone(),
            fold_id: fold_id.clone(),
            selection_hash: selection_hash.clone(),
            source_index_hash: research.prepared.source.content_hash.clone(),
            research_preparation_hash: research.prepared.content_hash.clone(),
            first_manifest_id: research
                .prepared
                .source
                .day_sources
                .first()
                .ok_or_else(|| conflict("validation_retrospective_source_days"))?
                .input_manifest_id,
            capabilities: research.prepared.source.capabilities.clone(),
            parameters: ValidationSensitivityParameters {
                research: research.request.clone(),
                comparison: comparison.clone(),
                schema: schema.clone(),
            },
            registered_rules,
            planning,
        };
        space(&[
            self.held()?,
            original.retained_bytes(),
            source.retained_bytes(),
            bytes(&fact)?,
            SCRATCH,
        ])?;
        check()?;
        self.visits = fact.planning.reference_visits();
        self.source_bytes = original.source_bytes_used();
        self.physical = physical;
        self.logical = logical;
        self.sources.push(fact);
        Ok(())
    }
    fn finish(self, check: RegistrationSourceCheck<'_>) -> Result<ValidationRetrospectiveSources> {
        check()?;
        if self.sources.len() != self.len() {
            return Err(conflict("validation_retrospective_incomplete_sources").into());
        }
        let outcomes: Vec<_> = self
            .sources
            .iter()
            .map(|s| ValidationPlanningOutcome::Published(&s.planning))
            .collect();
        let inventory = ValidationPlanningInventory::new(
            &self.request,
            &self.parent,
            &outcomes,
            self.visits,
            space(&[self.caller_bytes, bytes(&self.sources)?, SCRATCH])?,
            check,
        )?;
        if inventory.coverage().physical.total_samples != Some(self.physical)
            || inventory.coverage().logical.total_samples != Some(self.logical)
        {
            return Err(conflict("validation_retrospective_population").into());
        }
        let coverage = inventory.coverage().clone();
        let planning_inventory_hash = inventory.content_hash().to_owned();
        let mut visits = inventory.reference_visits();
        drop(inventory);
        let registry_count = registered_validation_model_rules()?.len();
        let mut scenarios = Vec::new();
        for (scenario, binding) in self
            .request
            .manifest
            .scenarios
            .iter()
            .zip(self.parent.scenarios())
        {
            check()?;
            visits = visits
                .checked_add(1)
                .ok_or_else(|| capacity("validation_retrospective_visits"))?;
            count(visits, self.request.rules.maximum_visits)?;
            let source_index = match binding.binding {
                Binding::Actual { source_index } | Binding::ReusedMain { source_index } => {
                    Some(source_index)
                }
                Binding::NoAlternativeSelected => None,
            };
            let main_id = match &scenario.evaluation {
                ValidationScenarioKind::Main { .. } => &scenario.scenario_id,
                ValidationScenarioKind::Threshold {
                    main_scenario_id, ..
                }
                | ValidationScenarioKind::TrainingWindow {
                    main_scenario_id, ..
                }
                | ValidationScenarioKind::ModelVersion {
                    main_scenario_id, ..
                } => main_scenario_id,
            };
            let main_source_index = self
                .sources
                .iter()
                .position(|s| &s.scenario_id == main_id)
                .ok_or_else(|| conflict("validation_retrospective_main_source"))?;
            let different_rules = source_index.is_some_and(|i| {
                self.sources[i].registered_rules != self.sources[main_source_index].registered_rules
            });
            let (assessment, reasons) = assessment(
                &scenario.evaluation,
                false,
                false,
                different_rules,
                registry_count,
            );
            scenarios.push(ValidationRetrospectiveScenario {
                scenario_id: scenario.scenario_id.clone(),
                fold_id: scenario.fold_id.clone(),
                source_index,
                main_source_index,
                assessment,
                reasons,
            });
        }
        let mut out = ValidationRetrospectiveSources {
            version: VERSION,
            request: self.request,
            parent: self.parent,
            sources: self.sources,
            scenarios,
            coverage,
            planning_inventory_hash,
            content_hash: String::new(),
            source_bytes_used: self.source_bytes,
            reference_visits: visits,
            retained: 0,
        };
        let body = bytes(&out)?;
        space(&[self.caller_bytes, body, body, body, SCRATCH])?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = space(&[bytes(&out)?, SCRATCH])?;
        check()?;
        Ok(out)
    }
}

fn remaining_seconds(deadline: Instant, now: Instant) -> Result<u32> {
    let remaining = deadline
        .checked_duration_since(now)
        .filter(|n| !n.is_zero())
        .ok_or(AppError::WorkTimeout)?;
    u32::try_from(remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0))
        .map_err(|_| AppError::WorkTimeout)
}

/// Serial physical reads keep one original body live at a time. All sources share this deadline;
/// rounding the nested reader's seconds upward cannot extend the enclosing cancellation check.
pub async fn prepare_validation_retrospective_sources<
    R: ValidationComparisonOriginalRepository + Sync,
>(
    repository: &R,
    query: ValidationRetrospectiveSourceQuery<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationRetrospectiveSources> {
    let deadline =
        Instant::now() + Duration::from_secs(query.request.retry.unit_timeout_seconds.into());
    let bounded = || {
        check()?;
        remaining_seconds(deadline, Instant::now()).map(|_| ())
    };
    let mut builder = Builder::new(&query, &bounded)?;
    let read = async {
        for index in 0..builder.len() {
            bounded()?;
            let original = repository
                .validation_comparison_original(
                    ValidationComparisonOriginalQuery {
                        context: builder.context(index)?,
                        reserved_bytes: builder.held()?,
                        previous_source_bytes: builder.source_bytes,
                        previous_visits: builder.visits,
                        timeout_seconds: remaining_seconds(deadline, Instant::now())?,
                    },
                    &bounded,
                )
                .await?;
            builder.accept(index, original, &bounded)?;
        }
        builder.finish(&bounded)
    };
    let mut read = Box::pin(read);
    let mut cancellation = tokio::time::interval(Duration::from_millis(25));
    cancellation.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            result = &mut read => return result,
            _ = cancellation.tick() => bounded()?,
        }
    }
}

#[cfg(test)]
#[path = "validation_retrospective_sources_tests.rs"]
mod tests;
