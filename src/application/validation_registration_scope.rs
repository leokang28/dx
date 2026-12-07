//! Complete original Test scopes before child execution; no exposure or first-use authority.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_source_index::ResearchSourceIndex,
    validation_dependency_inventory::{
        ValidationDependencyScenario, ValidationDependencyScenarioBinding as Binding,
    },
    validation_manifest::{ValidationModelAlternative, ValidationScenarioKind},
    validation_observation_scope::{
        ValidationObservationTarget, ValidationTestObservationScope, union_scope,
    },
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration::ValidationRegistration,
    validation_sources::ValidationSourceSelection,
};
use crate::domain::{
    policy::content_hash, research_request::ResearchRunRequest, state_inputs::conflict,
    validation_rules::ValidationRules,
};
use serde::Serialize;
use uuid::Uuid;

#[path = "validation_registration_scope_projection.rs"]
mod projection;
const VERSION: &str = "m4-validation-registration-scopes-v1";
const SCRATCH: usize = 64 * 1024;

pub struct ValidationRegistrationScopeQuery<'a> {
    pub registration: &'a ValidationRegistration,
    /// Other live values, excluding the borrowed actual registration.
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    pub timeout_seconds: u32,
}
pub trait ValidationRegistrationScopeRepository {
    fn validation_registration_scopes(
        &self,
        query: ValidationRegistrationScopeQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationRegistrationScopes>> + Send;
}

#[derive(Debug, Serialize)]
pub struct ValidationRegistrationSourceScope {
    source_index: usize,
    scenario_id: String,
    fold_id: String,
    source_index_hash: String,
    /// Train, Tune, Calibration, Test, outside: all original rows, before exclusions.
    purpose_counts: [usize; 5],
    test: ValidationTestObservationScope,
}
impl ValidationRegistrationSourceScope {
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn source_index_hash(&self) -> &str {
        &self.source_index_hash
    }
    pub fn purpose_counts(&self) -> &[usize; 5] {
        &self.purpose_counts
    }
    pub fn test(&self) -> &ValidationTestObservationScope {
        &self.test
    }
}

/// Bound to a physical registration and its complete original source bodies.
/// This is not an exposure history scan or a reservation of evaluation rights.
/// ```compile_fail
/// let _: dx::application::validation_registration_scope::ValidationRegistrationScopes = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(p: &mut dx::application::validation_registration_scope::ValidationRegistrationScopes) { p.sources().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationRegistrationScopes {
    version: &'static str,
    protocol_id: Uuid,
    protocol_hash: String,
    preparation_hash: String,
    scenarios: Vec<ValidationDependencyScenario>,
    sources: Vec<ValidationRegistrationSourceScope>,
    all_test: ValidationTestObservationScope,
    main_test: ValidationTestObservationScope,
    final_source: usize,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    source_bytes: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationRegistrationScopes {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn protocol_hash(&self) -> &str {
        &self.protocol_hash
    }
    pub fn preparation_hash(&self) -> &str {
        &self.preparation_hash
    }
    pub fn sources(&self) -> &[ValidationRegistrationSourceScope] {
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
        &self.sources[self.final_source].test
    }
    pub fn scenario_test(&self, id: &str) -> Result<Option<&ValidationTestObservationScope>> {
        let s = self
            .scenarios
            .iter()
            .find(|s| s.scenario_id == id)
            .ok_or_else(|| conflict("validation_registration_scope_scenario"))?;
        Ok(match s.binding {
            Binding::Actual { source_index } | Binding::ReusedMain { source_index } => {
                Some(&self.sources[source_index].test)
            }
            Binding::NoAlternativeSelected => None,
        })
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn source_bytes_used(&self) -> usize {
        self.source_bytes
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

pub(crate) fn selection(kind: &ValidationScenarioKind) -> Option<&ValidationSourceSelection> {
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
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
pub(crate) fn tick(visits: &mut usize, n: usize, check: RegistrationSourceCheck<'_>) -> Result<()> {
    check()?;
    *visits = budget(ValidationRules::baseline().maximum_visits, &[*visits, n])?;
    Ok(())
}
pub(crate) struct ScopeSource<'a> {
    pub request: &'a ResearchRunRequest,
    pub source: &'a ResearchSourceIndex,
    pub retained: usize,
    pub bytes: usize,
    pub visits: usize,
}
pub(crate) struct ScopeBuilder<'a> {
    registration: &'a ValidationRegistration,
    sources: Vec<ValidationRegistrationSourceScope>,
    slots: Vec<usize>,
    base: usize,
    pub(crate) source_bytes: usize,
    pub(crate) visits: usize,
}
impl<'a> ScopeBuilder<'a> {
    pub(crate) fn new(
        q: &ValidationRegistrationScopeQuery<'a>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        if q.previous_source_bytes < q.registration.source_bytes_used()
            || q.previous_visits < q.registration.reference_visits()
        {
            return Err(conflict("validation_registration_scope_prefix").into());
        }
        budget(
            ValidationRules::baseline().maximum_source_bytes,
            &[q.previous_source_bytes],
        )?;
        let mut visits = q.previous_visits;
        tick(&mut visits, 1, check)?;
        let registration = q.registration;
        let base = space(&[
            q.reserved_bytes,
            registration.retained_bytes(),
            SCRATCH,
            ValidationRules::baseline().maximum_scenarios * 2048,
        ])?;
        let slots = registration
            .document()
            .request()
            .manifest
            .scenarios
            .iter()
            .enumerate()
            .filter_map(|(i, s)| selection(&s.evaluation).map(|_| i))
            .collect();
        Ok(Self {
            registration,
            sources: vec![],
            slots,
            base,
            source_bytes: q.previous_source_bytes,
            visits,
        })
    }
    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }
    pub(crate) fn source(&self, index: usize) -> Result<&'a ValidationSourceSelection> {
        selection(
            &self.registration.document().request().manifest.scenarios[*self
                .slots
                .get(index)
                .ok_or_else(|| conflict("validation_registration_scope_slot"))?]
            .evaluation,
        )
        .ok_or_else(|| conflict("validation_registration_scope_slot").into())
    }
    pub(crate) fn held(&self) -> Result<usize> {
        space(&[
            self.base,
            self.sources
                .iter()
                .map(|s| s.test.retained_bytes())
                .sum::<usize>(),
            self.sources.len() * 2048,
        ])
    }
    pub(crate) fn accept(
        &mut self,
        index: usize,
        input: ScopeSource<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        let ScopeSource {
            request,
            source,
            retained: source_held,
            bytes: source_bytes,
            visits,
        } = input;
        check()?;
        if index != self.sources.len() || source_bytes < self.source_bytes || visits < self.visits {
            return Err(conflict("validation_registration_scope_order").into());
        }
        budget(
            ValidationRules::baseline().maximum_source_bytes,
            &[source_bytes],
        )?;
        let raw = size(source, ValidationRules::baseline().maximum_frozen_bytes)?;
        let held = space(&[self.held()?, source_held, raw, raw])?;
        let expected = &self.registration.document().content()["sources"][index];
        if expected["source_index_hash"].as_str() != Some(source.content_hash.as_str())
            || source.fingerprint(request)? != source.content_hash
        {
            return Err(conflict("validation_registration_scope_original").into());
        }
        let mut visits = visits;
        let projected = projection::project(request, source, held, &mut visits, check)?;
        let scenario =
            &self.registration.document().request().manifest.scenarios[self.slots[index]];
        let next = ValidationRegistrationSourceScope {
            source_index: index,
            scenario_id: scenario.scenario_id.clone(),
            fold_id: scenario.fold_id.clone(),
            source_index_hash: source.content_hash.clone(),
            purpose_counts: projected.0,
            test: projected.1,
        };
        let total: usize = self
            .sources
            .iter()
            .flat_map(|s| s.purpose_counts)
            .sum::<usize>()
            + next.purpose_counts.iter().sum::<usize>();
        if total > ValidationRules::baseline().maximum_total_samples {
            return Err(capacity("validation_registration_scope_rows").into());
        }
        // Metadata and output still coexist with this source until accept returns.
        space(&[held, next.test.retained_bytes(), 4096])?;
        check()?;
        self.sources.push(next);
        self.source_bytes = source_bytes;
        self.visits = visits;
        Ok(())
    }
    pub(crate) fn finish(
        mut self,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationRegistrationScopes> {
        check()?;
        if self.sources.len() != self.slots.len() {
            return Err(conflict("validation_registration_scope_incomplete").into());
        }
        let request = self.registration.document().request();
        let target = ValidationObservationTarget::from(&request.manifest.target);
        let mut main = Vec::new();
        let mut final_source = None;
        for (i, slot) in self.slots.iter().enumerate() {
            let s = &request.manifest.scenarios[*slot];
            if matches!(s.evaluation, ValidationScenarioKind::Main { .. }) {
                main.push(&self.sources[i].test);
                if s.fold_id == request.manifest.final_holdout_fold_id {
                    final_source = Some(i);
                }
            }
        }
        let held = self.held()?;
        let all_test = union_scope(
            target,
            &self.sources.iter().map(|s| &s.test).collect::<Vec<_>>(),
            held,
            &mut self.visits,
            check,
        )?;
        let main_test = union_scope(
            target,
            &main,
            space(&[held, all_test.retained_bytes()])?,
            &mut self.visits,
            check,
        )?;
        let mut out = ValidationRegistrationScopes {
            version: VERSION,
            protocol_id: self.registration.job().id,
            protocol_hash: self.registration.document().parent().protocol_hash().into(),
            preparation_hash: self.registration.document().content()["content_hash"]
                .as_str()
                .ok_or_else(|| conflict("validation_registration_scope_original"))?
                .into(),
            scenarios: self.registration.document().parent().scenarios().to_vec(),
            sources: self.sources,
            all_test,
            main_test,
            final_source: final_source
                .ok_or_else(|| conflict("validation_registration_scope_final"))?,
            content_hash: String::new(),
            retained: 0,
            source_bytes: self.source_bytes,
            visits: self.visits,
        };
        let n = size(&out, ValidationRules::baseline().maximum_frozen_bytes)?;
        space(&[self.base, n, n, n, n, SCRATCH])?;
        tick(&mut out.visits, 1, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = space(&[n, n, SCRATCH])?;
        check()?;
        Ok(out)
    }
}
