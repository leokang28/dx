//! Original first-use conditions bound to a fully restored physical first record.
use super::{
    comparison_samples::size,
    error::Result,
    history_inputs::capacity,
    validation_first_record::{ValidationFirstRecord, ValidationFirstScan},
    validation_preparation_document::{array, number, string},
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration_scope::tick,
    validation_research_input_history::space,
    validation_sources::ValidationSourceSelection,
};
use crate::domain::{
    research_partitions::ResearchStage,
    state_inputs::conflict,
    validation_holdout::{
        ValidationFirstChildConflict, ValidationFirstUseFacts, ValidationFirstUseRuleAssessment,
        ValidationHoldoutChild, ValidationHoldoutChildRegistration, ValidationHoldoutHistory,
        ValidationHoldoutIdentity, ValidationHoldoutMode, ValidationHoldoutReservation,
        ValidationHoldoutSource, ValidationHoldoutUse, ValidationHoldoutUseKind,
        ValidationHoldoutUseOwner, assess_validation_first_use_rules,
    },
    validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use uuid::Uuid;

/// Original-boundary assessment, never a final statistics seal or child execution authority.
/// ```compile_fail
/// let _: dx::application::validation_first_assessment::ValidationFirstAssessment = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(a: &mut dx::application::validation_first_assessment::ValidationFirstAssessment) { a.rules().reasons.clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationFirstAssessment {
    version: &'static str,
    inventory_hash: String,
    ledger_hash: String,
    scan_hash: Option<String>,
    snapshot_revision: Option<i64>,
    snapshot_read_at: Option<DateTime<Utc>>,
    first_evaluation_at: DateTime<Utc>,
    children: Vec<ValidationFirstChildDiagnostic>,
    rules: ValidationFirstUseRuleAssessment,
    #[serde(skip)]
    retained: usize,
}

/// Complete original current-parent relation diagnostics; later jobs do not replace them.
#[derive(Debug, Serialize)]
pub struct ValidationFirstChildDiagnostic {
    protocol_id: Uuid,
    source_index: usize,
    kind: String,
    intent_key: String,
    original_reserved_at: DateTime<Utc>,
    holdout_reserved_at: Option<DateTime<Utc>>,
    job_id: Option<Uuid>,
    registered_at: Option<DateTime<Utc>>,
    first_result_at: Option<DateTime<Utc>>,
    issues: Vec<String>,
    execution_ownership_attested: bool,
}
impl ValidationFirstChildDiagnostic {
    pub fn issues(&self) -> &[String] {
        &self.issues
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    fn conflicts_with_original(&self) -> bool {
        self.issues.iter().any(|issue| {
            matches!(
                issue.as_str(),
                "build_mismatch"
                    | "request_mismatch"
                    | "source_mismatch"
                    | "original_research_mismatch"
            )
        })
    }
}
impl ValidationFirstAssessment {
    pub fn rules(&self) -> &ValidationFirstUseRuleAssessment {
        &self.rules
    }
    pub fn inventory_hash(&self) -> &str {
        &self.inventory_hash
    }
    pub fn ledger_hash(&self) -> &str {
        &self.ledger_hash
    }
    pub fn scan_hash(&self) -> Option<&str> {
        self.scan_hash.as_deref()
    }
    pub fn first_evaluation_at(&self) -> DateTime<Utc> {
        self.first_evaluation_at
    }
    pub fn children(&self) -> &[ValidationFirstChildDiagnostic] {
        &self.children
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.rules.reference_visits
    }
}

/// No current history query or task-state interpretation. `reserved` excludes `record`;
/// all projection copies and the domain assessment share the original remaining budget.
pub fn assess_validation_first_record(
    record: &ValidationFirstRecord,
    reserved: usize,
    mut visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationFirstAssessment> {
    check()?;
    if visits < record.reference_visits() {
        return Err(conflict("validation_first_assessment_prefix").into());
    }
    let ledger = record.ledger().content();
    let original_uses = array(&ledger["uses"])?;
    let declarations = record.children().declarations();
    let children = record.children().reservations();
    // Exact-sized vectors below, fixed hashes, optional owners and two child identities.
    // Strings are bounded by the already validated original contracts.
    let held = space(&[
        reserved,
        record.retained_bytes(),
        slots(original_uses.len(), 1024)?,
        slots(declarations.len(), 4096)?,
        slots(children.len(), 2048)?,
        65536,
    ])?;
    let identity = ValidationHoldoutIdentity {
        protocol_id: record.scopes().protocol_id(),
        protocol_hash: record.scopes().protocol_hash().into(),
        scope_hash: record.scopes().all_test().observation_scope_hash().into(),
    };
    let first = record.clocks().reserved_at();
    let reservation = ValidationHoldoutReservation {
        identity: identity.clone(),
        reserved_at: first,
    };
    let scan = match record.scan() {
        ValidationFirstScan::LegacyMissingEvidence => None,
        ValidationFirstScan::Recorded { document, .. } => Some(document.content()),
    };
    let mut current_children = BTreeMap::new();
    let mut child_diagnostics = Vec::with_capacity(children.len());
    if let Some(scan) = scan {
        for relation in array(&scan["child_relations"])? {
            tick(&mut visits, 1, check)?;
            if id(&relation["protocol_id"])? == identity.protocol_id {
                if current_children.len() >= children.len()
                    || current_children
                        .insert(
                            (
                                number(&relation["source_index"])?,
                                string(&relation["kind"])?,
                            ),
                            relation,
                        )
                        .is_some()
                {
                    return Err(conflict("validation_first_assessment_child_relation").into());
                }
                child_diagnostics.push(child_diagnostic(relation)?);
            }
        }
        if current_children.len() != children.len() {
            return Err(conflict("validation_first_assessment_child_relation").into());
        }
    }
    let registered = match declarations.first().map(|d| d.selection()) {
        Some(ValidationSourceSelection::RegisteredRun { .. }) => true,
        Some(ValidationSourceSelection::RetrospectiveReview { .. }) => false,
        None => return Err(conflict("validation_first_assessment_sources").into()),
    };
    let mut sources = Vec::with_capacity(declarations.len());
    for declaration in declarations {
        tick(&mut visits, 1, check)?;
        let ordinal = declaration.source_index();
        let source = record
            .scopes()
            .sources()
            .get(ordinal)
            .filter(|s| s.source_index() == ordinal)
            .ok_or_else(|| conflict("validation_first_assessment_sources"))?;
        match declaration.selection() {
            ValidationSourceSelection::RegisteredRun {
                research,
                comparison,
                ..
            } if registered => {
                let mut child = |kind: &str, intent: &str| -> Result<ValidationHoldoutChild> {
                    tick(&mut visits, children.len(), check)?;
                    let original = children
                        .iter()
                        .find(|c| c.source_ordinal() == ordinal && c.kind() == kind)
                        .filter(|c| c.intent_key() == intent)
                        .ok_or_else(|| conflict("validation_first_assessment_child"))?;
                    if original.reserved_at() > first {
                        return Err(conflict("validation_first_assessment_child_clock").into());
                    }
                    // This is the actual atomic scope binding, not the earlier intent clock.
                    // The original scan may correctly say holdout_not_reserved before commit.
                    let registration = current_children
                        .get(&(ordinal, kind))
                        .map(|relation| child_registration(relation, intent))
                        .transpose()?
                        .flatten();
                    Ok(ValidationHoldoutChild {
                        intent_key: intent.into(),
                        reservation: Some(reservation.clone()),
                        registration,
                    })
                };
                sources.push(ValidationHoldoutSource {
                    scenario_id: source.scenario_id().into(),
                    research: child("research_experiment", &research.intent_key)?,
                    comparison: child("research_comparison", &comparison.intent_key)?,
                });
            }
            ValidationSourceSelection::RetrospectiveReview { .. } if !registered => {}
            _ => return Err(conflict("validation_first_assessment_mode").into()),
        }
    }
    let mut uses = Vec::with_capacity(original_uses.len());
    for original in original_uses {
        tick(&mut visits, 1, check)?;
        uses.push(usage(&original["facts"], scan.is_some())?);
    }
    let history = ValidationHoldoutHistory {
        scope_hash: identity.scope_hash.clone(),
        // The immutable revision barrier covers read_at through this actual first commit.
        // This does not rewrite the saved snapshot_read_at, or attest external access.
        checked_through: first,
        incomplete_reason: if scan.is_none() {
            Some("original_scan_evidence_missing".into())
        } else if !array(&ledger["incomplete_reasons"])?.is_empty() {
            Some("original_recorded_history_incomplete".into())
        } else {
            None
        },
        uses,
    };
    let child_conflicts: Vec<_> = child_diagnostics
        .iter()
        .filter(|child| child.conflicts_with_original())
        .map(|child| ValidationFirstChildConflict {
            source: child.source_index,
            comparison: child.kind == "research_comparison",
        })
        .collect();
    let facts = ValidationFirstUseFacts {
        identity: &identity,
        mode: if registered {
            ValidationHoldoutMode::RegisteredRun
        } else {
            ValidationHoldoutMode::RetrospectiveReview
        },
        registered_at: Some(record.registration().registered_at()),
        reservation: Some(&reservation),
        protected_observations: record.scopes().all_test().observations().len(),
        declared_scenarios: record
            .registration()
            .document()
            .request()
            .manifest
            .scenarios
            .len(),
        sources: &sources,
        child_conflicts: &child_conflicts,
        history: Some(&history),
        as_of: first,
    };
    let rules = assess_validation_first_use_rules(&facts, visits, held, &|| check())?;
    let mut out = ValidationFirstAssessment {
        version: "m4-validation-first-assessment-v1",
        inventory_hash: record.scopes().content_hash().into(),
        ledger_hash: string(&ledger["content_hash"])?.into(),
        scan_hash: scan
            .map(|s| string(&s["content_hash"]).map(str::to_owned))
            .transpose()?,
        snapshot_revision: scan
            .map(|s| {
                s["snapshot_revision"]
                    .as_i64()
                    .ok_or_else(|| conflict("validation_first_assessment_revision"))
            })
            .transpose()?,
        snapshot_read_at: scan.map(|s| time(&s["snapshot_read_at"])).transpose()?,
        first_evaluation_at: first,
        children: child_diagnostics,
        rules,
        retained: 0,
    };
    let bytes = size(&out, ValidationRules::baseline().maximum_frozen_bytes)?;
    out.retained = space(&[slots(bytes, 4)?, 65536])?;
    space(&[held, out.retained])?;
    check()?;
    Ok(out)
}
fn slots(count: usize, bytes: usize) -> Result<usize> {
    count
        .checked_mul(bytes)
        .ok_or_else(|| capacity("validation_first_assessment_workspace").into())
}
fn child_diagnostic(relation: &Value) -> Result<ValidationFirstChildDiagnostic> {
    let mut issues = Vec::new();
    for issue in array(&relation["issues"])? {
        let issue = string(issue)?;
        if !matches!(
            issue,
            "not_registered"
                | "build_mismatch"
                | "request_mismatch"
                | "source_mismatch"
                | "original_research_mismatch"
                | "before_child_reservation"
                | "before_holdout_reservation"
                | "holdout_not_reserved"
                | "first_result_unavailable"
        ) {
            return Err(conflict("validation_first_assessment_child_issue").into());
        }
        issues.push(issue.to_owned());
    }
    Ok(ValidationFirstChildDiagnostic {
        protocol_id: id(&relation["protocol_id"])?,
        source_index: number(&relation["source_index"])?,
        kind: string(&relation["kind"])?.into(),
        intent_key: string(&relation["intent_key"])?.into(),
        original_reserved_at: time(&relation["original_reserved_at"])?,
        holdout_reserved_at: optional_time(&relation["holdout_reserved_at"])?,
        job_id: if relation["job_id"].is_null() {
            None
        } else {
            Some(id(&relation["job_id"])?)
        },
        registered_at: optional_time(&relation["registered_at"])?,
        first_result_at: optional_time(&relation["first_result_at"])?,
        issues,
        execution_ownership_attested: false,
    })
}
fn id(value: &Value) -> Result<Uuid> {
    string(value)?
        .parse()
        .map_err(|_| conflict("validation_first_assessment_id").into())
}
fn time(value: &Value) -> Result<DateTime<Utc>> {
    string(value)?
        .parse()
        .map_err(|_| conflict("validation_first_assessment_clock").into())
}
fn optional_time(value: &Value) -> Result<Option<DateTime<Utc>>> {
    if value.is_null() {
        Ok(None)
    } else {
        time(value).map(Some)
    }
}
fn child_registration(
    relation: &Value,
    intent: &str,
) -> Result<Option<ValidationHoldoutChildRegistration>> {
    if relation["intent_key"] != intent {
        return Err(conflict("validation_first_assessment_child_intent").into());
    }
    if relation["job_id"].is_null() {
        return Ok(None);
    }
    Ok(Some(ValidationHoldoutChildRegistration {
        job_id: id(&relation["job_id"])?,
        registered_at: time(&relation["registered_at"])?,
        first_result_at: optional_time(&relation["first_result_at"])?,
    }))
}
fn original_identity(value: &Value) -> Result<ValidationHoldoutIdentity> {
    Ok(ValidationHoldoutIdentity {
        protocol_id: id(&value["protocol_id"])?,
        protocol_hash: string(&value["protocol_hash"])?.into(),
        scope_hash: string(&value["scope_hash"])?.into(),
    })
}
fn usage(value: &Value, original_scan_present: bool) -> Result<ValidationHoldoutUse> {
    let original_stage = if value["original_stage"].is_null() {
        None
    } else {
        Some(match string(&value["original_stage"])? {
            "train" => ResearchStage::Train,
            "tune" => ResearchStage::Tune,
            "calibration" => ResearchStage::Calibration,
            "test" => ResearchStage::Test,
            _ => return Err(conflict("validation_first_assessment_stage").into()),
        })
    };
    let kind = if !original_scan_present {
        ValidationHoldoutUseKind::UnknownUse
    } else {
        match string(&value["kind"])? {
            "visible_label" => ValidationHoldoutUseKind::VisibleLabel,
            "model_fit" => ValidationHoldoutUseKind::ModelFit,
            "parameter_selection" => ValidationHoldoutUseKind::ParameterSelection,
            "published_result" => ValidationHoldoutUseKind::PublishedResult,
            "evaluation_reservation" => ValidationHoldoutUseKind::EvaluationReservation,
            "unknown_use" => ValidationHoldoutUseKind::UnknownUse,
            _ => return Err(conflict("validation_first_assessment_kind").into()),
        }
    };
    let owner = if original_scan_present && !value["owner"].is_null() {
        Some(ValidationHoldoutUseOwner {
            identity: original_identity(&value["owner"]["identity"])?,
            child_job_id: if value["owner"]["child_job_id"].is_null() {
                None
            } else {
                Some(id(&value["owner"]["child_job_id"])?)
            },
        })
    } else {
        None
    };
    Ok(ValidationHoldoutUse {
        evidence_hash: string(&value["evidence_hash"])?.into(),
        shared_observations: number(&value["shared_observations"])?,
        original_stage,
        kind,
        used_at: if original_scan_present {
            optional_time(&value["used_at"])?
        } else {
            None
        },
        owner,
    })
}

#[cfg(test)]
#[path = "validation_first_assessment_tests.rs"]
mod tests;
