//! Complete compact outcomes, before statistical scheduling or durable parent ownership.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_dependency_inventory::{
        ValidationDependencyScenario, ValidationDependencyScenarioBinding as Binding,
    },
    validation_parent_plan::ValidationParentPlan,
    validation_planning_failure::ValidationPlanningFailure,
    validation_planning_source::ValidationPlanningSource,
    validation_protocol::ValidationProtocolRequest,
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-planning-inventory-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

/// Both variants require a physically verified, immutable source fact.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", content = "source", rename_all = "snake_case")]
pub enum ValidationPlanningOutcome<'a> {
    Published(&'a ValidationPlanningSource),
    Failed(&'a ValidationPlanningFailure),
}
impl ValidationPlanningOutcome<'_> {
    fn binding(&self) -> SourceBinding<'_> {
        match self {
            Self::Published(p) => SourceBinding {
                scenario_id: p.scenario_id(),
                manifest_hash: p.manifest_hash(),
                samples: Some(p.original_counts().registered),
            },
            Self::Failed(p) => SourceBinding {
                scenario_id: p.scenario_id(),
                manifest_hash: p.manifest_hash(),
                samples: None,
            },
        }
    }
    fn retained_bytes(&self) -> usize {
        match self {
            Self::Published(p) => p.retained_bytes(),
            Self::Failed(p) => p.retained_bytes(),
        }
    }
    fn reference_visits(&self) -> usize {
        match self {
            Self::Published(p) => p.reference_visits(),
            Self::Failed(_) => 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationPlanningSampleCount {
    /// Complete published sources only; this is a lower bound when failed_scopes is nonzero.
    pub published_samples: usize,
    pub failed_scopes: usize,
    /// None means unknown, including when all sources failed; Some(0) means verified empty.
    pub total_samples: Option<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationPlanningCoverage {
    pub actual_sources: usize,
    pub declared_scenarios: usize,
    pub unselected_scenarios: usize,
    /// Each independent selected source once; not a deduplicated statistical population.
    pub physical: ValidationPlanningSampleCount,
    /// Actual and threshold-reused scopes; unselected alternatives have no source population.
    pub logical: ValidationPlanningSampleCount,
}

/// Complete source inventory, not a statistical plan, parent receipt or probability qualification.
/// ```compile_fail
/// let _: dx::application::validation_planning_inventory::ValidationPlanningInventory<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(p: &mut dx::application::validation_planning_inventory::ValidationPlanningInventory<'_>) {
///     p.coverage().physical.total_samples = Some(0);
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationPlanningInventory<'a> {
    version: &'static str,
    parent: &'a ValidationParentPlan,
    manifest_hash: String,
    sources: Vec<ValidationPlanningOutcome<'a>>,
    coverage: ValidationPlanningCoverage,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl<'a> ValidationPlanningInventory<'a> {
    /// `reserved` covers other live values, excluding request, parent and these compact outcomes.
    /// `previous_visits` is the cumulative counter after preparing all supplied outcomes.
    /// Missing inputs or cancellation leave every borrowed input available for a later attempt.
    pub fn new(
        request: &ValidationProtocolRequest,
        parent: &'a ValidationParentPlan,
        outcomes: &[ValidationPlanningOutcome<'a>],
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        let rules = ValidationRules::baseline();
        if outcomes.len() > rules.maximum_scenarios
            || previous_visits < parent.reference_visits()
            || previous_visits > rules.maximum_visits
        {
            return Err(capacity("validation_inventory_visits_or_sources").into());
        }
        let mut visits = previous_visits;
        let mut inputs = parent.retained_bytes();
        for outcome in outcomes {
            tick(&mut visits, check)?;
            if previous_visits < outcome.reference_visits() {
                return Err(conflict("validation_inventory_reset_visits").into());
            }
            inputs = budget(
                rules.maximum_frozen_bytes,
                &[inputs, outcome.retained_bytes()],
            )?;
        }
        let n = size(request, rules.maximum_request_bytes)?;
        let held = budget(
            rules.maximum_frozen_bytes,
            &[reserved, inputs, n, n, n, n, n, n, SCRATCH],
        )?;
        verify_parent(request, parent)?;
        let manifest_hash = content_hash(&request.manifest.normalized()?)?;
        let bindings: Vec<_> = outcomes
            .iter()
            .map(ValidationPlanningOutcome::binding)
            .collect();
        let (order, coverage) = arrange(
            parent.scenarios(),
            &manifest_hash,
            &bindings,
            &mut visits,
            check,
        )?;
        if order.len() + 1 != parent.total_stages() {
            return Err(conflict("validation_inventory_parent_stages").into());
        }
        let mut out = Self {
            version: VERSION,
            parent,
            manifest_hash,
            sources: order.into_iter().map(|i| outcomes[i]).collect(),
            coverage,
            content_hash: String::new(),
            retained: 0,
            reference_visits: 0,
        };
        let encoded = size(&out, rules.maximum_frozen_bytes)?;
        budget(
            rules.maximum_frozen_bytes,
            &[held, encoded, encoded, encoded, SCRATCH],
        )?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = budget(
            rules.maximum_frozen_bytes,
            &[inputs, size(&out, rules.maximum_frozen_bytes)?, SCRATCH],
        )?;
        budget(rules.maximum_frozen_bytes, &[reserved, out.retained])?;
        out.reference_visits = visits;
        check()?;
        Ok(out)
    }
    pub fn parent(&self) -> &ValidationParentPlan {
        self.parent
    }
    pub fn sources(&self) -> &[ValidationPlanningOutcome<'a>] {
        &self.sources
    }
    pub fn coverage(&self) -> &ValidationPlanningCoverage {
        &self.coverage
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
    /// Threshold scenarios borrow their main outcome; unselected alternatives explicitly have none.
    pub fn outcome(&self, scenario_id: &str) -> Result<Option<ValidationPlanningOutcome<'a>>> {
        let scenario = self
            .parent
            .scenarios()
            .iter()
            .find(|s| s.scenario_id == scenario_id)
            .ok_or_else(|| conflict("validation_inventory_scenario"))?;
        match scenario.binding {
            Binding::Actual { source_index } | Binding::ReusedMain { source_index } => {
                Ok(Some(self.sources[source_index]))
            }
            Binding::NoAlternativeSelected => Ok(None),
        }
    }
}

fn verify_parent(request: &ValidationProtocolRequest, parent: &ValidationParentPlan) -> Result<()> {
    if request.content_hash(parent.build_fingerprint())? != parent.protocol_hash() {
        return Err(conflict("validation_inventory_parent_protocol").into());
    }
    Ok(())
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_inventory_visits"))?;
    Ok(())
}
// Scalar helpers cannot construct source authority. Unit tests exercise ordering/count arithmetic;
// physical evidence admission is also checked with existing actual publication/failure fixtures.
struct SourceBinding<'a> {
    scenario_id: &'a str,
    manifest_hash: &'a str,
    samples: Option<usize>,
}
fn arrange(
    scenarios: &[ValidationDependencyScenario],
    manifest_hash: &str,
    bindings: &[SourceBinding<'_>],
    visits: &mut usize,
    check: Check<'_>,
) -> Result<(Vec<usize>, ValidationPlanningCoverage)> {
    let actual = scenarios
        .iter()
        .filter(|s| matches!(s.binding, Binding::Actual { .. }))
        .count();
    if bindings.len() != actual || actual == 0 {
        return Err(conflict("validation_inventory_incomplete").into());
    }
    let mut order = vec![None; actual];
    for (ordinal, binding) in bindings.iter().enumerate() {
        tick(visits, check)?;
        if binding.manifest_hash != manifest_hash {
            return Err(conflict("validation_inventory_manifest").into());
        }
        let scenario = scenarios
            .iter()
            .find(|s| s.scenario_id == binding.scenario_id)
            .ok_or_else(|| conflict("validation_inventory_scenario"))?;
        let Binding::Actual { source_index } = scenario.binding else {
            return Err(conflict("validation_inventory_nonactual").into());
        };
        let slot = order
            .get_mut(source_index)
            .ok_or_else(|| conflict("validation_inventory_slot"))?;
        if slot.replace(ordinal).is_some() {
            return Err(conflict("validation_inventory_duplicate").into());
        }
    }
    let order: Vec<_> = order
        .into_iter()
        .collect::<Option<_>>()
        .ok_or_else(|| conflict("validation_inventory_incomplete"))?;
    let mut physical = empty_count();
    for index in &order {
        tick(visits, check)?;
        add_count(&mut physical, bindings[*index].samples)?;
    }
    let mut logical = empty_count();
    let mut unselected = 0;
    for scenario in scenarios {
        tick(visits, check)?;
        match scenario.binding {
            Binding::Actual { source_index } | Binding::ReusedMain { source_index } => {
                let ordinal = order
                    .get(source_index)
                    .ok_or_else(|| conflict("validation_inventory_slot"))?;
                add_count(&mut logical, bindings[*ordinal].samples)?;
            }
            Binding::NoAlternativeSelected => unselected += 1,
        }
    }
    Ok((
        order,
        ValidationPlanningCoverage {
            actual_sources: actual,
            declared_scenarios: scenarios.len(),
            unselected_scenarios: unselected,
            physical,
            logical,
        },
    ))
}
fn empty_count() -> ValidationPlanningSampleCount {
    ValidationPlanningSampleCount {
        published_samples: 0,
        failed_scopes: 0,
        total_samples: Some(0),
    }
}
fn add_count(count: &mut ValidationPlanningSampleCount, samples: Option<usize>) -> Result<()> {
    let rules = ValidationRules::baseline();
    match samples {
        Some(n) if n <= rules.maximum_samples => {
            count.published_samples =
                budget(rules.maximum_total_samples, &[count.published_samples, n])?;
        }
        Some(_) => return Err(capacity("validation_inventory_source_samples").into()),
        None => count.failed_scopes += 1,
    }
    count.total_samples = (count.failed_scopes == 0).then_some(count.published_samples);
    Ok(())
}

#[cfg(test)]
#[path = "validation_planning_inventory_tests.rs"]
mod tests;
