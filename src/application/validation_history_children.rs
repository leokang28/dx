//! Physical declarations and actual registration relations, never child execution authority.
use super::{
    comparison_request::ComparisonRequest,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_manifest::{ValidationModelAlternative, ValidationScenarioKind},
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration::{ValidationRegistration, ValidationReservedChild},
    validation_registration_scope::{ValidationRegistrationScopes, tick},
    validation_research_input_history::space,
    validation_source_history::ValidationSourceHistory,
    validation_sources::{ValidationComparisonTemplate, ValidationSourceSelection},
};
use crate::domain::{
    policy::content_hash, research_request::ResearchRunRequest, state_inputs::conflict,
    validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::BTreeMap;
use uuid::Uuid;
const VERSION: &str = "m4-validation-history-children-v1";
const RESEARCH: &str = "research_experiment";
const COMPARISON: &str = "research_comparison";

#[derive(Debug, Serialize)]
pub struct ValidationHistoryChildDeclaration {
    source_index: usize,
    source_index_hash: String,
    selection: ValidationSourceSelection,
}
impl ValidationHistoryChildDeclaration {
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn source_index_hash(&self) -> &str {
        &self.source_index_hash
    }
    pub fn selection(&self) -> &ValidationSourceSelection {
        &self.selection
    }
}
/// Complete original declarations, including retrospective selections with no owned children.
/// ```compile_fail
/// let _: dx::application::validation_history_children::ValidationHistoryChildren = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationHistoryChildren {
    version: &'static str,
    protocol_id: Uuid,
    protocol_hash: String,
    inventory_hash: String,
    preparation_hash: String,
    registered_at: DateTime<Utc>,
    declarations: Vec<ValidationHistoryChildDeclaration>,
    reservations: Vec<ValidationReservedChild>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationHistoryChildren {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn declarations(&self) -> &[ValidationHistoryChildDeclaration] {
        &self.declarations
    }
    pub fn reservations(&self) -> &[ValidationReservedChild] {
        &self.reservations
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}
/// Inputs have already been physically restored. Full immutable roots must agree; the
/// original registration/observation schema and persisted bodies are not changed.
pub fn prepare_validation_history_children(
    original: &ValidationRegistration,
    scopes: &ValidationRegistrationScopes,
    reserved: usize,
    previous_visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationHistoryChildren> {
    check()?;
    if original.job().id != scopes.protocol_id()
        || original.document().parent().protocol_hash() != scopes.protocol_hash()
        || original.document().content()["content_hash"].as_str() != Some(scopes.preparation_hash())
        || previous_visits < original.reference_visits().max(scopes.reference_visits())
    {
        return Err(conflict("validation_history_children_original").into());
    }
    let max = ValidationRules::baseline().maximum_frozen_bytes;
    let raw = size(original.document().request(), max)?;
    // Source bodies are owned by the caller. Admit typed declaration clones before copying.
    space(&[
        reserved,
        original.retained_bytes(),
        scopes.retained_bytes(),
        raw,
        raw,
        raw,
        raw,
        65536,
    ])?;
    let mut visits = previous_visits;
    let mut declarations = Vec::new();
    for source in scopes.sources() {
        tick(&mut visits, 1, check)?;
        let scenario = original
            .document()
            .request()
            .manifest
            .scenarios
            .iter()
            .find(|s| s.scenario_id == source.scenario_id())
            .ok_or_else(|| conflict("validation_history_children_source"))?;
        let selection = match &scenario.evaluation {
            ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. }
            | ValidationScenarioKind::ModelVersion {
                alternative: ValidationModelAlternative::Selected { source },
                ..
            } => source.as_ref(),
            _ => return Err(conflict("validation_history_children_source").into()),
        };
        declarations.push(ValidationHistoryChildDeclaration {
            source_index: source.source_index(),
            source_index_hash: source.source_index_hash().into(),
            selection: selection.clone(),
        });
    }
    let mut reservations = Vec::new();
    for child in original.children() {
        tick(&mut visits, 1, check)?;
        reservations.push(ValidationReservedChild {
            source_ordinal: child.source_ordinal(),
            kind: child.kind().into(),
            intent_key: child.intent_key().into(),
            build_fingerprint: child.build_fingerprint().into(),
            reserved_at: child.reserved_at(),
        });
    }
    let mut out = ValidationHistoryChildren {
        version: VERSION,
        protocol_id: scopes.protocol_id(),
        protocol_hash: scopes.protocol_hash().into(),
        inventory_hash: scopes.content_hash().into(),
        preparation_hash: scopes.preparation_hash().into(),
        registered_at: original.registered_at(),
        declarations,
        reservations,
        content_hash: "0".repeat(64),
        retained: 0,
        visits,
    };
    let bytes = size(&out, max)?;
    out.retained = space(&[bytes, bytes, bytes, 65536])?;
    space(&[reserved, out.retained])?;
    out.content_hash = content_hash(&out)?;
    check()?;
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationHistoryChildIssue {
    NotRegistered,
    BuildMismatch,
    RequestMismatch,
    SourceMismatch,
    OriginalResearchMismatch,
    BeforeChildReservation,
    BeforeHoldoutReservation,
    HoldoutNotReserved,
    FirstResultUnavailable,
}
#[derive(Debug, Serialize)]
pub struct ValidationHistoryChildRelation {
    protocol_id: Uuid,
    source_index: usize,
    kind: &'static str,
    intent_key: String,
    original_reserved_at: DateTime<Utc>,
    holdout_reserved_at: Option<DateTime<Utc>>,
    job_id: Option<Uuid>,
    registered_at: Option<DateTime<Utc>>,
    first_result_at: Option<DateTime<Utc>>,
    issues: Vec<ValidationHistoryChildIssue>,
    /// A reservation and even an exact request match do not prove fenced child execution.
    execution_ownership_attested: bool,
}
impl ValidationHistoryChildRelation {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn kind(&self) -> &str {
        self.kind
    }
    pub fn intent_key(&self) -> &str {
        &self.intent_key
    }
    pub fn job_id(&self) -> Option<Uuid> {
        self.job_id
    }
    pub fn registered_at(&self) -> Option<DateTime<Utc>> {
        self.registered_at
    }
    pub fn first_result_at(&self) -> Option<DateTime<Utc>> {
        self.first_result_at
    }
    pub fn issues(&self) -> &[ValidationHistoryChildIssue] {
        &self.issues
    }
    pub fn execution_ownership_attested(&self) -> bool {
        self.execution_ownership_attested
    }
}
/// All old parents, optionally the current actual parent, share one original source history.
/// ```compile_fail
/// let _: dx::application::validation_history_children::ValidationHistoryChildRelations<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn erase(r: &mut dx::application::validation_history_children::ValidationHistoryChildRelations<'_>) { r.relations().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationHistoryChildRelations<'a> {
    version: &'static str,
    source_history_hash: &'a str,
    declaration_hashes: Vec<&'a str>,
    relations: Vec<ValidationHistoryChildRelation>,
    content_hash: String,
    #[serde(skip)]
    original: &'a ValidationSourceHistory,
    #[serde(skip)]
    declarations: Vec<&'a ValidationHistoryChildren>,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationHistoryChildRelations<'a> {
    pub fn original(&self) -> &'a ValidationSourceHistory {
        self.original
    }
    pub fn declarations(&self) -> &[&'a ValidationHistoryChildren] {
        &self.declarations
    }
    pub fn relations(&self) -> &[ValidationHistoryChildRelation] {
        &self.relations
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
    pub fn source_bytes_used(&self) -> usize {
        self.original.source_bytes_used()
    }
    pub(crate) fn into_relations(self) -> Vec<ValidationHistoryChildRelation> {
        self.relations
    }
}
#[derive(Clone, Copy)]
struct Actual<'a> {
    id: Uuid,
    at: DateTime<Utc>,
    first: Option<DateTime<Utc>>,
    build: &'a str,
    research: &'a ResearchRunRequest,
    research_build: &'a str,
    source: &'a str,
    comparison: Option<&'a ComparisonRequest>,
    original_research_id: Uuid,
}
fn compare_template(a: &ComparisonRequest, b: &ValidationComparisonTemplate) -> bool {
    a.intent_key == b.intent_key
        && a.score_threshold == b.score_threshold
        && a.outcome_event == b.outcome_event
        && a.rules == b.rules
        && a.retry == b.retry
}
fn relation(
    parent: &ValidationHistoryChildren,
    child: &ValidationReservedChild,
    actual: Option<Actual<'_>>,
    original_research_id: Option<Uuid>,
    holdout: Option<DateTime<Utc>>,
) -> Result<ValidationHistoryChildRelation> {
    let declared = parent
        .declarations
        .get(child.source_ordinal())
        .filter(|d| d.source_index == child.source_ordinal())
        .ok_or_else(|| conflict("validation_history_children_declaration"))?;
    let ValidationSourceSelection::RegisteredRun {
        research,
        research_build_fingerprint,
        comparison,
        comparison_build_fingerprint,
    } = &declared.selection
    else {
        return Err(conflict("validation_history_children_declaration").into());
    };
    let (kind, intent, build) = match child.kind() {
        RESEARCH => (
            RESEARCH,
            research.intent_key.as_str(),
            research_build_fingerprint.as_str(),
        ),
        COMPARISON => (
            COMPARISON,
            comparison.intent_key.as_str(),
            comparison_build_fingerprint.as_str(),
        ),
        _ => return Err(conflict("validation_history_children_kind").into()),
    };
    if child.intent_key() != intent
        || child.build_fingerprint() != build
        || child.reserved_at() < parent.registered_at
    {
        return Err(conflict("validation_history_children_reservation").into());
    }
    let mut issues = Vec::new();
    if holdout.is_none() {
        issues.push(ValidationHistoryChildIssue::HoldoutNotReserved);
    }
    if let Some(a) = actual {
        if a.build != build {
            issues.push(ValidationHistoryChildIssue::BuildMismatch);
        }
        let request_matches = if kind == RESEARCH {
            a.comparison.is_none() && a.research == research.as_ref()
        } else {
            a.comparison
                .is_some_and(|c| compare_template(c, comparison))
        };
        if !request_matches {
            issues.push(ValidationHistoryChildIssue::RequestMismatch);
        }
        if a.source != declared.source_index_hash {
            issues.push(ValidationHistoryChildIssue::SourceMismatch);
        }
        if kind == COMPARISON
            && (a.research != research.as_ref()
                || a.research_build != research_build_fingerprint
                || Some(a.original_research_id) != original_research_id)
        {
            issues.push(ValidationHistoryChildIssue::OriginalResearchMismatch);
        }
        if a.at < child.reserved_at() {
            issues.push(ValidationHistoryChildIssue::BeforeChildReservation);
        }
        if holdout.is_some_and(|at| a.at < at) {
            issues.push(ValidationHistoryChildIssue::BeforeHoldoutReservation);
        }
        if a.first.is_none() {
            issues.push(ValidationHistoryChildIssue::FirstResultUnavailable);
        }
        if a.first.is_some_and(|first| first < a.at) {
            return Err(conflict("validation_history_children_publication_clock").into());
        }
    } else {
        issues.push(ValidationHistoryChildIssue::NotRegistered);
    }
    Ok(ValidationHistoryChildRelation {
        protocol_id: parent.protocol_id,
        source_index: child.source_ordinal(),
        kind,
        intent_key: intent.into(),
        original_reserved_at: child.reserved_at(),
        holdout_reserved_at: holdout,
        job_id: actual.map(|a| a.id),
        registered_at: actual.map(|a| a.at),
        first_result_at: actual.and_then(|a| a.first),
        issues,
        execution_ownership_attested: false,
    })
}

/// The optional current declaration must be bound to this snapshot's actual parent/scope.
/// It is not a caller-supplied alternative protocol. All old declarations remain present.
pub fn prepare_validation_history_child_relations<'a>(
    original: &'a ValidationSourceHistory,
    current: Option<&'a ValidationHistoryChildren>,
    reserved: usize,
    previous_visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationHistoryChildRelations<'a>> {
    check()?;
    let mut visits = previous_visits;
    if previous_visits < original.reference_visits()
        || current.is_some_and(|c| previous_visits < c.reference_visits())
    {
        return Err(conflict("validation_history_children_prefix").into());
    }
    tick(&mut visits, 1, check)?;
    let r = original.research();
    if current.is_some_and(|c| {
        c.protocol_id != r.protocol_id
            || c.protocol_hash != r.protocol_hash
            || c.inventory_hash != r.inventory_hash
            || c.registered_at > r.snapshot_read_at()
    }) {
        return Err(conflict("validation_history_children_anchor").into());
    }
    let mut declarations = Vec::new();
    let mut holdouts = BTreeMap::new();
    let rules = ValidationRules::baseline();
    let count = budget(
        rules.maximum_total_samples,
        &[
            r.sources().len(),
            original.comparisons().sources().len(),
            original.reservations().reservations().len(),
        ],
    )?;
    let held = space(&[
        reserved,
        original.retained_bytes(),
        current.map_or(0, |c| c.retained_bytes()),
        count * 1024,
        65536,
    ])?;
    for old in original.reservations().reservations() {
        tick(&mut visits, 1, check)?;
        if holdouts
            .insert(old.job_id(), old.clocks().reserved_at())
            .is_some()
        {
            return Err(conflict("validation_history_children_duplicate_parent").into());
        }
        declarations.push(old.children());
    }
    if let Some(c) = current {
        if let Some(old) = declarations.iter().find(|d| d.protocol_id == c.protocol_id) {
            if old.content_hash != c.content_hash {
                return Err(conflict("validation_history_children_original_parent").into());
            }
        } else {
            declarations.push(c);
        }
    }
    let child_count = budget(
        rules.maximum_total_samples,
        &declarations
            .iter()
            .map(|d| d.reservations.len())
            .collect::<Vec<_>>(),
    )?;
    space(&[held, child_count * 2048])?;
    let mut actual = BTreeMap::new();
    for (s, p) in r.sources().iter().zip(r.publications()) {
        tick(
            &mut visits,
            1 + actual.len().checked_ilog2().unwrap_or(0) as usize,
            check,
        )?;
        let value = Actual {
            id: s.job_id(),
            at: s.registered_at(),
            first: p.receipts().first().map(|r| r.committed_at),
            build: s.build_fingerprint(),
            research: s.request(),
            research_build: s.build_fingerprint(),
            source: s.source_index_hash(),
            comparison: None,
            original_research_id: s.job_id(),
        };
        if actual
            .insert((RESEARCH, s.request().intent_key.as_str()), value)
            .is_some()
        {
            return Err(conflict("validation_history_children_duplicate_job").into());
        }
    }
    for s in original.comparisons().sources() {
        tick(
            &mut visits,
            1 + actual.len().checked_ilog2().unwrap_or(0) as usize,
            check,
        )?;
        let input = s.original();
        let value = Actual {
            id: s.context().job_id,
            at: s.context().registered_at,
            first: s
                .publications()
                .training()
                .map(|t| t.publication().receipt_committed_at),
            build: &s.context().build_fingerprint,
            research: input.request(),
            research_build: input.build_fingerprint(),
            source: input.source_index_hash(),
            comparison: Some(s.request()),
            original_research_id: input.job_id(),
        };
        if actual
            .insert((COMPARISON, s.request().intent_key.as_str()), value)
            .is_some()
        {
            return Err(conflict("validation_history_children_duplicate_job").into());
        }
    }
    let mut out = ValidationHistoryChildRelations {
        version: VERSION,
        source_history_hash: original.content_hash(),
        declaration_hashes: declarations.iter().map(|c| c.content_hash()).collect(),
        relations: Vec::new(),
        content_hash: "0".repeat(64),
        original,
        declarations,
        retained: 0,
        visits,
    };
    for parent in &out.declarations {
        for child in &parent.reservations {
            tick(
                &mut out.visits,
                2 * (1 + actual.len().checked_ilog2().unwrap_or(0) as usize),
                check,
            )?;
            let expected = parent
                .declarations
                .get(child.source_ordinal())
                .and_then(|d| match &d.selection {
                    ValidationSourceSelection::RegisteredRun { research, .. } => actual
                        .get(&(RESEARCH, research.intent_key.as_str()))
                        .map(|a| a.id),
                    _ => None,
                });
            out.relations.push(relation(
                parent,
                child,
                actual.get(&(child.kind(), child.intent_key())).copied(),
                expected,
                holdouts.get(&parent.protocol_id).copied(),
            )?);
        }
    }
    let bytes = size(&out, rules.maximum_frozen_bytes)?;
    out.retained = space(&[held, bytes, bytes, bytes, child_count * 2048])?;
    out.content_hash = content_hash(&out)?;
    check()?;
    Ok(out)
}
#[cfg(test)]
#[path = "validation_history_children_tests.rs"]
pub(crate) mod tests;
