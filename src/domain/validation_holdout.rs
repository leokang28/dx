//! Pure rules over repository facts, never a registration, ownership or exposure capability.
//! The storage adapter must verify complete bodies, intersections and the atomic history scan.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    research_lineage::capacity,
    research_partitions::ResearchStage,
    state_inputs::{conflict, encoded_size},
    time::validate_timestamp,
    validation_rules::ValidationRules,
    validation_scope::validate_id,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationHoldoutIdentity {
    pub protocol_id: Uuid,
    /// The complete normalized protocol and build, not an intent or a child business hash.
    pub protocol_hash: String,
    /// The actual protected observations and target, independent of protocol naming.
    pub scope_hash: String,
}
impl ValidationHoldoutIdentity {
    fn validate(&self) -> Result<()> {
        if self.protocol_id.is_nil() || !digest(&self.protocol_hash) || !digest(&self.scope_hash) {
            return Err(conflict("validation_holdout_identity"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationHoldoutMode {
    RegisteredRun,
    RetrospectiveReview,
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationHoldoutReservation {
    pub identity: ValidationHoldoutIdentity,
    pub reserved_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationHoldoutChildRegistration {
    pub job_id: Uuid,
    pub registered_at: DateTime<Utc>,
    pub first_result_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationHoldoutChild {
    pub intent_key: String,
    pub reservation: Option<ValidationHoldoutReservation>,
    pub registration: Option<ValidationHoldoutChildRegistration>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationHoldoutSource {
    pub scenario_id: String,
    pub research: ValidationHoldoutChild,
    pub comparison: ValidationHoldoutChild,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationHoldoutUseKind {
    VisibleLabel,
    ModelFit,
    ParameterSelection,
    PublishedResult,
    EvaluationReservation,
    UnknownUse,
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationHoldoutUseOwner {
    pub identity: ValidationHoldoutIdentity,
    pub child_job_id: Option<Uuid>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationHoldoutUse {
    /// An actual receipt identity; equal clocks do not merge different original uses.
    pub evidence_hash: String,
    /// Complete intersection count, not merely equality of whole scope hashes.
    pub shared_observations: usize,
    pub original_stage: Option<ResearchStage>,
    pub kind: ValidationHoldoutUseKind,
    pub used_at: Option<DateTime<Utc>>,
    pub owner: Option<ValidationHoldoutUseOwner>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationHoldoutHistory {
    pub scope_hash: String,
    pub checked_through: DateTime<Utc>,
    /// None only after a complete actual scan of all potentially overlapping original uses.
    pub incomplete_reason: Option<String>,
    pub uses: Vec<ValidationHoldoutUse>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationHoldoutAction {
    FirstEvaluation,
    ResumeOriginal,
    ReadOriginal,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ValidationHoldoutEvaluation {
    NotStarted,
    Partial {
        identity: ValidationHoldoutIdentity,
        started_at: DateTime<Utc>,
        completed_scenarios: usize,
    },
    Failed {
        identity: ValidationHoldoutIdentity,
        started_at: DateTime<Utc>,
        completed_scenarios: usize,
    },
    Cancelled {
        identity: ValidationHoldoutIdentity,
        started_at: DateTime<Utc>,
        completed_scenarios: usize,
    },
    Sealed {
        identity: ValidationHoldoutIdentity,
        started_at: DateTime<Utc>,
        sealed_at: DateTime<Utc>,
        completed_scenarios: usize,
        /// Includes the complete original source/result inventory, not just its successes.
        result_hash: String,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct ValidationHoldoutFacts {
    pub identity: ValidationHoldoutIdentity,
    pub mode: ValidationHoldoutMode,
    pub registered_at: Option<DateTime<Utc>>,
    pub reservation: Option<ValidationHoldoutReservation>,
    pub protected_observations: usize,
    pub declared_scenarios: usize,
    /// Exactly the actual source pairs in the complete protocol; no threshold duplicate children.
    pub sources: Vec<ValidationHoldoutSource>,
    pub history: Option<ValidationHoldoutHistory>,
    pub evaluation: ValidationHoldoutEvaluation,
    pub as_of: DateTime<Utc>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationFirstUseRuleStatus {
    ConditionsMet,
    Violated,
    Unknown,
    EmptyScope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationOriginalActionRule {
    BeginOriginal,
    ContinueOriginal,
    ReturnOriginalSeal,
    NotStarted,
    Incomplete,
    TerminalIncomplete,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ValidationHoldoutReason {
    NotPreregistered,
    RegistrationUnknown,
    ReservationUnknown,
    RegistrationAfterReservation,
    ChildReservationUnknown { source: usize, comparison: bool },
    ChildBeforeReservation { source: usize, comparison: bool },
    ChildOriginalMismatch { source: usize, comparison: bool },
    EvaluationBeforeReservation,
    HoldoutExposureUnknown,
    HistoryStopsBeforeReservation,
    UnknownUse { record: usize },
    PreviouslyUsed { record: usize },
    CompetingReservation { record: usize },
    EmptyScope,
}

/// A diagnostic decision, not permission to publish or consume a holdout.
/// ```compile_fail
/// let _: dx::domain::validation_holdout::ValidationHoldoutRuleAssessment = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationHoldoutRuleAssessment {
    pub identity: ValidationHoldoutIdentity,
    pub mode: ValidationHoldoutMode,
    pub requested_action: ValidationHoldoutAction,
    pub as_of: DateTime<Utc>,
    pub first_use: ValidationFirstUseRuleStatus,
    pub action: ValidationOriginalActionRule,
    pub protected_observations: usize,
    pub reservation_cutoff: Option<DateTime<Utc>>,
    pub history_records: usize,
    /// Original indices; no loss or reclassification of an input record's stage, count or receipt.
    pub reasons: Vec<ValidationHoldoutReason>,
    pub physical_evidence_required: bool,
    pub external_blindness_established: bool,
    pub reference_visits: usize,
}

fn sum(parts: &[usize], maximum: usize, field: &str) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, v| {
        n.checked_add(*v)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity(field))
    })
}

fn timestamp(at: DateTime<Utc>, as_of: DateTime<Utc>) -> Result<()> {
    validate_timestamp(at, "validation_holdout_clock")?;
    if at > as_of {
        return Err(conflict("validation_holdout_future_evidence"));
    }
    Ok(())
}

fn binding(actual: &ValidationHoldoutIdentity, expected: &ValidationHoldoutIdentity) -> Result<()> {
    actual.validate()?;
    if actual != expected {
        return Err(conflict("validation_holdout_original_identity"));
    }
    Ok(())
}

/// Borrowed original first-use facts. No task progress or final seal is inferred here.
#[derive(Serialize)]
pub struct ValidationFirstUseFacts<'a> {
    pub identity: &'a ValidationHoldoutIdentity,
    pub mode: ValidationHoldoutMode,
    pub registered_at: Option<DateTime<Utc>>,
    pub reservation: Option<&'a ValidationHoldoutReservation>,
    pub protected_observations: usize,
    pub declared_scenarios: usize,
    pub sources: &'a [ValidationHoldoutSource],
    pub child_conflicts: &'a [ValidationFirstChildConflict],
    pub history: Option<&'a ValidationHoldoutHistory>,
    pub as_of: DateTime<Utc>,
}
impl ValidationHoldoutFacts {
    fn first_use_facts(&self) -> ValidationFirstUseFacts<'_> {
        ValidationFirstUseFacts {
            identity: &self.identity,
            mode: self.mode,
            registered_at: self.registered_at,
            reservation: self.reservation.as_ref(),
            protected_observations: self.protected_observations,
            declared_scenarios: self.declared_scenarios,
            sources: &self.sources,
            child_conflicts: &[],
            history: self.history.as_ref(),
            as_of: self.as_of,
        }
    }
}

/// An original saved child registration conflicts with its frozen declaration.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ValidationFirstChildConflict {
    pub source: usize,
    pub comparison: bool,
}

/// First-use conditions only, neither a physical receipt nor an evaluation lifecycle.
/// ```compile_fail
/// let _: dx::domain::validation_holdout::ValidationFirstUseRuleAssessment = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn grant(r: dx::domain::validation_holdout::ValidationFirstUseRuleAssessment) -> dx::domain::validation_holdout::ValidationHoldoutRuleAssessment { r }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationFirstUseRuleAssessment {
    pub identity: ValidationHoldoutIdentity,
    pub mode: ValidationHoldoutMode,
    pub as_of: DateTime<Utc>,
    pub first_use: ValidationFirstUseRuleStatus,
    pub protected_observations: usize,
    pub reservation_cutoff: Option<DateTime<Utc>>,
    pub history_records: usize,
    pub reasons: Vec<ValidationHoldoutReason>,
    pub physical_evidence_required: bool,
    pub external_blindness_established: bool,
    #[serde(skip)]
    pub reference_visits: usize,
}

/// Assess the original first-use boundary without inventing completed work or a seal.
pub fn assess_validation_first_use_rules<E: From<DomainError>>(
    facts: &ValidationFirstUseFacts<'_>,
    previous_visits: usize,
    reserved: usize,
    check: &(impl Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationFirstUseRuleAssessment, E> {
    let conditions = first_conditions(facts, facts, previous_visits, reserved, check)?;
    let assessment = conditions.finish(facts);
    check()?;
    Ok(assessment)
}

/// Existing full assessment keeps its original action, encoding budget and reason order.
pub fn assess_validation_holdout_rules<E: From<DomainError>>(
    facts: &ValidationHoldoutFacts,
    action: ValidationHoldoutAction,
    previous_visits: usize,
    reserved: usize,
    check: &(impl Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationHoldoutRuleAssessment, E> {
    let first = facts.first_use_facts();
    let mut conditions = first_conditions(&first, facts, previous_visits, reserved, check)?;
    let original_action =
        evaluation_action(facts, action, conditions.cutoff, &mut conditions.reasons)?;
    conditions.violated |= conditions
        .reasons
        .contains(&ValidationHoldoutReason::EvaluationBeforeReservation);
    let assessment = conditions.finish(&first);
    let out = ValidationHoldoutRuleAssessment {
        identity: assessment.identity,
        mode: assessment.mode,
        requested_action: action,
        as_of: assessment.as_of,
        first_use: assessment.first_use,
        action: original_action,
        protected_observations: assessment.protected_observations,
        reservation_cutoff: assessment.reservation_cutoff,
        history_records: assessment.history_records,
        reasons: assessment.reasons,
        physical_evidence_required: assessment.physical_evidence_required,
        external_blindness_established: assessment.external_blindness_established,
        reference_visits: assessment.reference_visits,
    };
    check()?;
    Ok(out)
}

struct FirstConditions {
    violated: bool,
    unknown: bool,
    cutoff: Option<DateTime<Utc>>,
    records: usize,
    reasons: Vec<ValidationHoldoutReason>,
    visits: usize,
}
impl FirstConditions {
    fn finish(mut self, facts: &ValidationFirstUseFacts<'_>) -> ValidationFirstUseRuleAssessment {
        let first_use = if facts.protected_observations == 0 {
            self.reasons.push(ValidationHoldoutReason::EmptyScope);
            ValidationFirstUseRuleStatus::EmptyScope
        } else if self.violated {
            ValidationFirstUseRuleStatus::Violated
        } else if self.unknown {
            ValidationFirstUseRuleStatus::Unknown
        } else {
            ValidationFirstUseRuleStatus::ConditionsMet
        };
        ValidationFirstUseRuleAssessment {
            identity: facts.identity.clone(),
            mode: facts.mode,
            as_of: facts.as_of,
            first_use,
            protected_observations: facts.protected_observations,
            reservation_cutoff: self.cutoff,
            history_records: self.records,
            reasons: self.reasons,
            physical_evidence_required: true,
            external_blindness_established: false,
            reference_visits: self.visits,
        }
    }
}
fn first_conditions<E: From<DomainError>>(
    facts: &ValidationFirstUseFacts<'_>,
    original: &impl Serialize,
    previous_visits: usize,
    reserved: usize,
    check: &(impl Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<FirstConditions, E> {
    check()?;
    let rules = ValidationRules::baseline();
    let records = facts.history.as_ref().map_or(0, |h| h.uses.len());
    if records > rules.maximum_total_samples
        || facts.protected_observations > rules.maximum_total_samples
        || facts.sources.len() > rules.maximum_scenarios
        || facts.declared_scenarios == 0
        || facts.declared_scenarios > rules.maximum_scenarios
        || facts.sources.len() > facts.declared_scenarios
        || facts.child_conflicts.len() > facts.sources.len().saturating_mul(2)
    {
        return Err(capacity("validation_holdout_counts").into());
    }
    let encoded = encoded_size(original, rules.maximum_frozen_bytes)?;
    // Input strings/encoding, borrowed receipt tree, full reasons, and output encoding coexist.
    sum(
        &[reserved, encoded, encoded, records * 128, 128 * 1024],
        rules.maximum_frozen_bytes,
        "validation_holdout_bytes",
    )?;
    let mut visits = previous_visits;
    let mut tick = || -> std::result::Result<(), E> {
        check()?;
        visits = sum(
            &[visits, 1],
            rules.maximum_visits,
            "validation_holdout_visits",
        )?;
        Ok(())
    };
    tick()?;
    facts.identity.validate()?;
    validate_timestamp(facts.as_of, "validation_holdout_as_of")?;
    if let Some(at) = facts.registered_at {
        timestamp(at, facts.as_of)?;
    }
    let mut reasons = Vec::new();
    let mut violated = facts.mode == ValidationHoldoutMode::RetrospectiveReview;
    let mut unknown = false;
    if violated {
        reasons.push(ValidationHoldoutReason::NotPreregistered);
    }
    if facts.registered_at.is_none() {
        unknown = true;
        reasons.push(ValidationHoldoutReason::RegistrationUnknown);
    }
    let cutoff = if let Some(reservation) = &facts.reservation {
        binding(&reservation.identity, facts.identity)?;
        timestamp(reservation.reserved_at, facts.as_of)?;
        if facts
            .registered_at
            .is_some_and(|at| at > reservation.reserved_at)
        {
            violated = true;
            reasons.push(ValidationHoldoutReason::RegistrationAfterReservation);
        }
        Some(reservation.reserved_at)
    } else {
        unknown = true;
        reasons.push(ValidationHoldoutReason::ReservationUnknown);
        None
    };
    if facts.mode == ValidationHoldoutMode::RegisteredRun && facts.sources.is_empty() {
        return Err(conflict("validation_holdout_missing_declared_children").into());
    }
    if facts.mode == ValidationHoldoutMode::RetrospectiveReview && !facts.sources.is_empty() {
        return Err(conflict("validation_holdout_review_child_ownership").into());
    }
    let mut scenario_ids = BTreeSet::new();
    let mut intents = BTreeSet::new();
    let mut jobs = BTreeMap::new();
    let mut child_conflicts = BTreeSet::new();
    for conflict in facts.child_conflicts {
        tick()?;
        if conflict.source >= facts.sources.len()
            || !child_conflicts.insert((conflict.source, conflict.comparison))
        {
            return Err(super::state_inputs::conflict("validation_holdout_child_conflict").into());
        }
    }
    for (source, pair) in facts.sources.iter().enumerate() {
        tick()?;
        validate_id(&pair.scenario_id, "validation_holdout_scenario")?;
        if !scenario_ids.insert(&pair.scenario_id) {
            return Err(conflict("validation_holdout_duplicate_source").into());
        }
        for (comparison, child) in [(false, &pair.research), (true, &pair.comparison)] {
            tick()?;
            if child_conflicts.contains(&(source, comparison)) {
                violated = true;
                reasons.push(ValidationHoldoutReason::ChildOriginalMismatch { source, comparison });
            }
            if child.intent_key.trim().is_empty()
                || child.intent_key.len() > 128
                || !intents.insert(&child.intent_key)
            {
                return Err(conflict("validation_holdout_child_intent").into());
            }
            if let Some(reservation) = &child.reservation {
                binding(&reservation.identity, facts.identity)?;
                timestamp(reservation.reserved_at, facts.as_of)?;
                // All child intents are reserved by the original atomic scope registration.
                if cutoff.is_some_and(|at| reservation.reserved_at != at) {
                    return Err(conflict("validation_holdout_child_reservation_clock").into());
                }
            } else {
                unknown = true;
                reasons
                    .push(ValidationHoldoutReason::ChildReservationUnknown { source, comparison });
            }
            if let Some(reg) = &child.registration {
                if reg.job_id.is_nil()
                    || jobs
                        .insert(
                            reg.job_id,
                            (
                                reg.registered_at,
                                reg.first_result_at,
                                child.reservation.is_some(),
                            ),
                        )
                        .is_some()
                {
                    return Err(conflict("validation_holdout_child_job").into());
                }
                timestamp(reg.registered_at, facts.as_of)?;
                if cutoff.is_some_and(|at| reg.registered_at < at) {
                    violated = true;
                    reasons.push(ValidationHoldoutReason::ChildBeforeReservation {
                        source,
                        comparison,
                    });
                }
                if let Some(at) = reg.first_result_at {
                    timestamp(at, facts.as_of)?;
                    if at < reg.registered_at {
                        return Err(conflict("validation_holdout_child_result_clock").into());
                    }
                }
            }
        }
        if let Some(comparison) = &pair.comparison.registration
            && pair
                .research
                .registration
                .as_ref()
                .is_none_or(|r| r.registered_at > comparison.registered_at)
            && !child_conflicts.contains(&(source, true))
        {
            return Err(conflict("validation_holdout_child_order").into());
        }
    }
    let mut receipts = BTreeSet::new();
    if let Some(history) = &facts.history {
        if history.scope_hash != facts.identity.scope_hash {
            return Err(conflict("validation_holdout_history_scope").into());
        }
        timestamp(history.checked_through, facts.as_of)?;
        if history
            .incomplete_reason
            .as_ref()
            .is_some_and(|s| s.trim().is_empty())
        {
            return Err(conflict("validation_holdout_history_reason").into());
        }
        if history.incomplete_reason.is_some() {
            unknown = true;
            reasons.push(ValidationHoldoutReason::HoldoutExposureUnknown);
        }
        if cutoff.is_some_and(|at| history.checked_through < at) {
            unknown = true;
            reasons.push(ValidationHoldoutReason::HistoryStopsBeforeReservation);
        }
        for (record, usage) in history.uses.iter().enumerate() {
            tick()?;
            if !digest(&usage.evidence_hash)
                || !receipts.insert(&usage.evidence_hash)
                || usage.shared_observations > facts.protected_observations
            {
                return Err(conflict("validation_holdout_use_record").into());
            }
            if let Some(at) = usage.used_at {
                timestamp(at, history.checked_through)?;
            }
            if let Some(owner) = &usage.owner {
                owner.identity.validate()?;
                if owner.child_job_id.is_some_and(|id| id.is_nil()) {
                    return Err(conflict("validation_holdout_use_child").into());
                }
            }
            if usage.shared_observations == 0
                || usage
                    .used_at
                    .zip(cutoff)
                    .is_some_and(|(at, cutoff)| at > cutoff)
            {
                continue;
            }
            if usage.used_at.is_none() || usage.kind == ValidationHoldoutUseKind::UnknownUse {
                unknown = true;
                reasons.push(ValidationHoldoutReason::UnknownUse { record });
                continue;
            }
            let owned = usage.owner.as_ref().is_some_and(|o| {
                o.identity == *facts.identity
                    && cutoff.is_some_and(|at| usage.used_at.is_some_and(|used| used >= at))
                    && match usage.kind {
                        ValidationHoldoutUseKind::EvaluationReservation => o.child_job_id.is_none(),
                        ValidationHoldoutUseKind::VisibleLabel
                        | ValidationHoldoutUseKind::PublishedResult => {
                            usage.original_stage == Some(ResearchStage::Test)
                                && o.child_job_id.and_then(|id| jobs.get(&id)).is_some_and(
                                    |(registered, first_result, reserved)| {
                                        *reserved
                                            && usage.used_at.is_some_and(|used| used >= *registered)
                                            && first_result
                                                .zip(usage.used_at)
                                                .is_some_and(|(first, used)| first <= used)
                                    },
                                )
                        }
                        _ => false,
                    }
            });
            if !owned {
                violated = true;
                reasons.push(
                    if usage.kind == ValidationHoldoutUseKind::EvaluationReservation {
                        ValidationHoldoutReason::CompetingReservation { record }
                    } else {
                        ValidationHoldoutReason::PreviouslyUsed { record }
                    },
                );
            }
        }
    } else {
        unknown = true;
        reasons.push(ValidationHoldoutReason::HoldoutExposureUnknown);
    }
    tick()?;
    Ok(FirstConditions {
        violated,
        unknown,
        cutoff,
        records,
        reasons,
        visits,
    })
}

fn evaluation_action(
    facts: &ValidationHoldoutFacts,
    action: ValidationHoldoutAction,
    cutoff: Option<DateTime<Utc>>,
    reasons: &mut Vec<ValidationHoldoutReason>,
) -> Result<ValidationOriginalActionRule> {
    use ValidationHoldoutEvaluation::*;
    use ValidationOriginalActionRule as A;
    let (identity, started_at, completed) = match &facts.evaluation {
        NotStarted => {
            return Ok(if action == ValidationHoldoutAction::FirstEvaluation {
                A::BeginOriginal
            } else {
                A::NotStarted
            });
        }
        Partial {
            identity,
            started_at,
            completed_scenarios,
        }
        | Failed {
            identity,
            started_at,
            completed_scenarios,
        }
        | Cancelled {
            identity,
            started_at,
            completed_scenarios,
        }
        | Sealed {
            identity,
            started_at,
            completed_scenarios,
            ..
        } => (identity, *started_at, *completed_scenarios),
    };
    binding(identity, &facts.identity)?;
    timestamp(started_at, facts.as_of)?;
    if completed > facts.declared_scenarios {
        return Err(conflict("validation_holdout_evaluation_count"));
    }
    if cutoff.is_some_and(|at| started_at < at) {
        reasons.push(ValidationHoldoutReason::EvaluationBeforeReservation);
    }
    match &facts.evaluation {
        Sealed {
            sealed_at,
            result_hash,
            ..
        } => {
            timestamp(*sealed_at, facts.as_of)?;
            if *sealed_at < started_at
                || completed != facts.declared_scenarios
                || !digest(result_hash)
            {
                return Err(conflict("validation_holdout_incomplete_seal"));
            }
            Ok(A::ReturnOriginalSeal)
        }
        Partial { .. } => Ok(if action == ValidationHoldoutAction::ReadOriginal {
            A::Incomplete
        } else {
            A::ContinueOriginal
        }),
        Failed { .. } | Cancelled { .. } => Ok(A::TerminalIncomplete),
        NotStarted => unreachable!("handled before original identity validation"),
    }
}

#[cfg(test)]
#[path = "validation_holdout_tests.rs"]
pub(crate) mod tests;
