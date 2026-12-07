//! Actual registration-time source checks. These are neither child results nor registration receipts.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_capability_sources::ResearchCapabilityInventory,
    research_source_index::ResearchSourceIndex,
    validation_dependency_inventory::ValidationDependencyScenarioBinding as Binding,
    validation_manifest::{ValidationModelAlternative, ValidationScenarioKind},
    validation_parent_plan::ValidationParentPlan,
    validation_protocol::ValidationProtocolRequest,
    validation_sources::ValidationSourceSelection,
};
use crate::domain::{
    policy::content_hash, research_candidates::ResearchCandidateCounts,
    research_request::ResearchRunRequest, state_inputs::conflict,
    validation_rules::ValidationRules,
};
use serde::Serialize;
use uuid::Uuid;

const VERSION: &str = "m4-validation-registered-sources-v1";
const SCRATCH: usize = 64 * 1024;
pub type RegistrationSourceCheck<'a> = &'a (dyn Fn() -> Result<()> + Sync);

pub struct ValidationRegisteredSourceQuery<'a> {
    pub request: &'a ValidationProtocolRequest,
    /// Other live state, excluding the borrowed request (charged by this reader).
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
}
pub trait ValidationRegisteredSourceRepository {
    fn validation_registered_sources(
        &self,
        query: ValidationRegisteredSourceQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationRegisteredSources>> + Send;
}

#[derive(Debug, Serialize)]
pub struct ValidationRegisteredSource {
    source_index: usize,
    scenario_id: String,
    fold_id: String,
    selection_hash: String,
    source_index_hash: String,
    first_manifest_id: Uuid,
    capabilities: ResearchCapabilityInventory,
    /// Observed original candidates, not a completed research/comparison population.
    candidates: ResearchCandidateCounts,
}
impl ValidationRegisteredSource {
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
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
    pub fn candidates(&self) -> &ResearchCandidateCounts {
        &self.candidates
    }
}

/// Only the physical reader constructs this complete source preparation.
/// ```compile_fail
/// let _: dx::application::validation_registered_sources::ValidationRegisteredSources = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(p: &mut dx::application::validation_registered_sources::ValidationRegisteredSources) {
///     p.sources()[0].capabilities().matrix.research_eligible = true;
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationRegisteredSources {
    version: &'static str,
    request: ValidationProtocolRequest,
    parent: ValidationParentPlan,
    sources: Vec<ValidationRegisteredSource>,
    observed_physical_candidates: usize,
    observed_scenario_candidates: usize,
    content_hash: String,
    #[serde(skip)]
    source_bytes_used: usize,
    #[serde(skip)]
    reference_visits: usize,
    #[serde(skip)]
    retained: usize,
}
impl ValidationRegisteredSources {
    pub fn request(&self) -> &ValidationProtocolRequest {
        &self.request
    }
    pub fn parent(&self) -> &ValidationParentPlan {
        &self.parent
    }
    pub fn sources(&self) -> &[ValidationRegisteredSource] {
        &self.sources
    }
    pub fn observed_physical_candidates(&self) -> usize {
        self.observed_physical_candidates
    }
    pub fn observed_scenario_candidates(&self) -> usize {
        self.observed_scenario_candidates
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

pub(crate) struct RegisteredSourceBuilder {
    out: ValidationRegisteredSources,
    base_bytes: usize,
    caller_bytes: usize,
    slots: Vec<usize>,
}
fn selection(kind: &ValidationScenarioKind) -> Option<&ValidationSourceSelection> {
    match kind {
        ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. }
        | ValidationScenarioKind::ModelVersion {
            alternative: ValidationModelAlternative::Selected { source },
            ..
        } => Some(source),
        _ => None,
    }
}
fn add(value: usize, extra: usize, maximum: usize, field: &str) -> Result<usize> {
    value
        .checked_add(extra)
        .filter(|n| *n <= maximum)
        .ok_or_else(|| capacity(field).into())
}
pub(super) fn candidates(
    physical: usize,
    logical: usize,
    observed: usize,
    aliases: usize,
) -> Result<(usize, usize)> {
    let rules = ValidationRules::baseline();
    if observed > rules.maximum_samples || aliases == 0 {
        return Err(capacity("validation_registration_candidate_count").into());
    }
    let repeated = observed
        .checked_mul(aliases)
        .ok_or_else(|| capacity("validation_registration_candidate_count"))?;
    Ok((
        add(
            physical,
            observed,
            rules.maximum_total_samples,
            "validation_registration_candidate_count",
        )?,
        add(
            logical,
            repeated,
            rules.maximum_total_samples,
            "validation_registration_candidate_count",
        )?,
    ))
}
impl RegisteredSourceBuilder {
    pub(crate) fn new(
        query: &ValidationRegisteredSourceQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let rules = ValidationRules::baseline();
        add(
            query.previous_source_bytes,
            0,
            rules.maximum_source_bytes,
            "validation_registration_source_bytes",
        )?;
        add(
            query.previous_visits,
            0,
            rules.maximum_visits,
            "validation_registration_visits",
        )?;
        let input = size(query.request, rules.maximum_request_bytes)?;
        budget(
            rules.maximum_frozen_bytes,
            &[
                query.reserved_bytes,
                input,
                input,
                input,
                input,
                input,
                input,
                SCRATCH,
            ],
        )?;
        let request = query.request.normalized()?;
        let mut slots = Vec::new();
        for (i, scenario) in request.manifest.scenarios.iter().enumerate() {
            if let Some(source) = selection(&scenario.evaluation) {
                match source {
                    ValidationSourceSelection::RegisteredRun {
                        research_build_fingerprint,
                        comparison_build_fingerprint,
                        ..
                    } if research_build_fingerprint == crate::BUILD_FINGERPRINT
                        && comparison_build_fingerprint == crate::BUILD_FINGERPRINT =>
                    {
                        slots.push(i)
                    }
                    _ => return Err(conflict("validation_registration_executable_source").into()),
                }
            }
        }
        let parent = ValidationParentPlan::new(
            &request,
            crate::BUILD_FINGERPRINT,
            query.previous_visits,
            budget(rules.maximum_frozen_bytes, &[query.reserved_bytes, input])?,
            check,
        )?;
        if slots.len() + 1 != parent.total_stages() {
            return Err(conflict("validation_registration_source_slots").into());
        }
        let base_bytes = budget(
            rules.maximum_frozen_bytes,
            &[
                query.reserved_bytes,
                input,
                size(&request, rules.maximum_request_bytes)?,
                parent.retained_bytes(),
                SCRATCH,
            ],
        )?;
        let reference_visits = parent.reference_visits();
        let out = ValidationRegisteredSources {
            version: VERSION,
            request,
            parent,
            sources: Vec::new(),
            observed_physical_candidates: 0,
            observed_scenario_candidates: 0,
            content_hash: String::new(),
            source_bytes_used: query.previous_source_bytes,
            reference_visits,
            retained: 0,
        };
        check()?;
        Ok(Self {
            out,
            base_bytes,
            caller_bytes: query.reserved_bytes + input,
            slots,
        })
    }
    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }
    pub(crate) fn research(&self, index: usize) -> Result<&ResearchRunRequest> {
        let slot = *self
            .slots
            .get(index)
            .ok_or_else(|| conflict("validation_registration_source_slot"))?;
        match selection(&self.out.request.manifest.scenarios[slot].evaluation) {
            Some(ValidationSourceSelection::RegisteredRun { research, .. }) => Ok(research),
            _ => Err(conflict("validation_registration_executable_source").into()),
        }
    }
    pub(crate) fn source_bytes_remaining(&self) -> usize {
        self.out.request.rules.maximum_source_bytes - self.out.source_bytes_used
    }
    pub(crate) fn read_allowance(&self) -> Result<usize> {
        let maximum = self.out.request.rules.maximum_frozen_bytes;
        let held = budget(
            maximum,
            &[self.base_bytes, size(&self.out.sources, maximum)?],
        )?;
        // Reserve original body plus its encoding/hash workspace before the source reader allocates it.
        Ok((maximum - held) / 3)
    }
    pub(crate) fn accept(
        &mut self,
        index: usize,
        source: ResearchSourceIndex,
        remaining: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        check()?;
        if index != self.out.sources.len() || remaining > self.source_bytes_remaining() {
            return Err(conflict("validation_registration_source_order").into());
        }
        let rules = &self.out.request.rules;
        let raw = size(&source, rules.maximum_frozen_bytes)?;
        if raw > self.read_allowance()? {
            return Err(capacity("validation_registration_source_workspace").into());
        }
        let scenario = &self.out.request.manifest.scenarios[self.slots[index]];
        let declared = selection(&scenario.evaluation)
            .ok_or_else(|| conflict("validation_registration_source_slot"))?;
        let research = self.research(index)?;
        if source.capabilities.history.request_hash
            != research.business_hash(crate::BUILD_FINGERPRINT)?
        {
            return Err(conflict("validation_registration_source_identity").into());
        }
        let first_manifest_id = source
            .day_sources
            .first()
            .ok_or_else(|| conflict("validation_registration_source_days"))?
            .input_manifest_id;
        let aliases=self.out.parent.scenarios().iter().filter(|s|matches!(s.binding,
            Binding::Actual {source_index} | Binding::ReusedMain {source_index} if source_index==index)).count();
        let (physical, logical) = candidates(
            self.out.observed_physical_candidates,
            self.out.observed_scenario_candidates,
            source.counts.registered_samples,
            aliases,
        )?;
        let mut visits = self.out.reference_visits;
        for count in [
            1,
            source.capabilities.days.len(),
            source.lineage.snapshots.len(),
            source.lineage.sources.len(),
            source.outcomes.labels.len(),
            source.counts.registered_samples,
        ] {
            visits = add(
                visits,
                count,
                rules.maximum_visits,
                "validation_registration_visits",
            )?;
        }
        let fact = ValidationRegisteredSource {
            source_index: index,
            scenario_id: scenario.scenario_id.clone(),
            fold_id: scenario.fold_id.clone(),
            selection_hash: content_hash(declared)?,
            source_index_hash: source.content_hash,
            first_manifest_id,
            capabilities: source.capabilities,
            candidates: source.counts,
        };
        // All unneeded original candidate/lineage bodies are dropped; full capabilities move without cloning.
        budget(
            rules.maximum_frozen_bytes,
            &[
                self.base_bytes,
                size(&self.out.sources, rules.maximum_frozen_bytes)?,
                size(&fact, rules.maximum_frozen_bytes)?,
                raw,
                raw,
            ],
        )?;
        check()?;
        self.out.sources.push(fact);
        self.out.observed_physical_candidates = physical;
        self.out.observed_scenario_candidates = logical;
        self.out.source_bytes_used = rules.maximum_source_bytes - remaining;
        self.out.reference_visits = visits;
        Ok(())
    }
    pub(crate) fn finish(
        mut self,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationRegisteredSources> {
        check()?;
        if self.out.sources.len() != self.slots.len() {
            return Err(conflict("validation_registration_incomplete_sources").into());
        }
        let maximum = self.out.request.rules.maximum_frozen_bytes;
        let body = size(&self.out, maximum)?;
        budget(maximum, &[self.caller_bytes, body, body, body, SCRATCH])?;
        self.out.content_hash = content_hash(&(VERSION, &self.out))?;
        self.out.retained = budget(maximum, &[size(&self.out, maximum)?, SCRATCH])?;
        check()?;
        Ok(self.out)
    }
}

#[cfg(test)]
#[path = "validation_registered_sources_tests.rs"]
mod tests;
