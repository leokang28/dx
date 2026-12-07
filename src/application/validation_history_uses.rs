//! All actual use sections over one physically restored source history. Ownership of old
//! child uses and unrecorded execution/access gaps still precede first-use assessment.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_comparison_uses::{ValidationComparisonUses, prepare_validation_comparison_uses},
    validation_observation_scope::ValidationObservationOverlap,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration_scope::tick,
    validation_research_input_history::space,
    validation_research_uses::{ValidationResearchUses, prepare_validation_research_uses},
    validation_reservation_scopes::ValidationPriorReservationScope,
    validation_source_history::ValidationSourceHistory,
};
use crate::domain::{
    policy::content_hash,
    state_inputs::conflict,
    validation_holdout::{
        ValidationHoldoutIdentity, ValidationHoldoutUse, ValidationHoldoutUseKind,
        ValidationHoldoutUseOwner,
    },
    validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

const VERSION: &str = "m4-validation-history-uses-v1";

/// An actual reserved scope. Its old recorded claims remain accessible as original evidence,
/// and are never imported as confirmed uses of the current scan.
#[derive(Debug, Serialize)]
pub struct ValidationReservationUse<'a> {
    source_index: usize,
    job_id: Uuid,
    facts: ValidationHoldoutUse,
    overlap: &'a ValidationObservationOverlap,
    recorded_ledger_hash: &'a str,
    #[serde(skip)]
    original: &'a ValidationPriorReservationScope,
}
impl<'a> ValidationReservationUse<'a> {
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn facts(&self) -> &ValidationHoldoutUse {
        &self.facts
    }
    pub fn overlap(&self) -> &'a ValidationObservationOverlap {
        self.overlap
    }
    pub fn original(&self) -> &'a ValidationPriorReservationScope {
        self.original
    }
}

/// Every source and use survives, including empty/disjoint scopes and non-executed or
/// possible comparison uses. Only a single actual source history can construct this view.
/// It is not a complete execution/access history or a first-evaluation authorization.
/// ```compile_fail
/// let _: dx::application::validation_history_uses::ValidationHistoryUses<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn erase(h: &mut dx::application::validation_history_uses::ValidationHistoryUses<'_>) { h.reservations().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationHistoryUses<'a> {
    version: &'static str,
    protocol_id: Uuid,
    protocol_hash: &'a str,
    inventory_hash: &'a str,
    source_history_hash: &'a str,
    snapshot_revision: i64,
    snapshot_read_at: DateTime<Utc>,
    /// Research, comparison, prior reservation; no successful-only filtering.
    source_counts: [usize; 3],
    use_counts: [usize; 3],
    research: ValidationResearchUses<'a>,
    comparisons: ValidationComparisonUses<'a>,
    reservations: Vec<ValidationReservationUse<'a>>,
    content_hash: String,
    #[serde(skip)]
    original: &'a ValidationSourceHistory,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationHistoryUses<'a> {
    pub fn original(&self) -> &'a ValidationSourceHistory {
        self.original
    }
    pub fn research(&self) -> &ValidationResearchUses<'a> {
        &self.research
    }
    pub fn comparisons(&self) -> &ValidationComparisonUses<'a> {
        &self.comparisons
    }
    pub fn reservations(&self) -> &[ValidationReservationUse<'a>] {
        &self.reservations
    }
    pub fn source_counts(&self) -> &[usize; 3] {
        &self.source_counts
    }
    pub fn use_counts(&self) -> &[usize; 3] {
        &self.use_counts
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
}

fn anchors(original: &ValidationSourceHistory) -> Result<()> {
    let r = original.research();
    let c = original.comparisons();
    let p = original.reservations();
    if r.protocol_id != c.protocol_id
        || r.protocol_id != p.protocol_id
        || r.protocol_hash != c.protocol_hash
        || r.protocol_hash != p.protocol_hash
        || r.inventory_hash != c.inventory_hash
        || r.inventory_hash != p.inventory_hash
        || r.snapshot_revision() != c.snapshot_revision()
        || r.snapshot_revision() != p.snapshot_revision()
        || r.snapshot_read_at() != c.snapshot_read_at()
        || r.snapshot_read_at() != p.snapshot_read_at()
        || original.reference_visits()
            < r.reference_visits()
                .max(c.reference_visits())
                .max(p.reference_visits())
        || original.source_bytes_used()
            < r.source_bytes_used()
                .max(c.source_bytes_used())
                .max(p.source_bytes_used())
    {
        return Err(conflict("validation_history_uses_anchor").into());
    }
    Ok(())
}
fn reservation(
    source_index: usize,
    original: &ValidationPriorReservationScope,
) -> Result<ValidationReservationUse<'_>> {
    let identity = ValidationHoldoutIdentity {
        protocol_id: original.job_id(),
        protocol_hash: original.scopes().protocol_hash().into(),
        scope_hash: original.scopes().all_test().observation_scope_hash().into(),
    };
    let at = original.clocks().reserved_at();
    let evidence_hash = content_hash(&("m4-validation-reservation-use-v1", &identity, at))?;
    let recorded_ledger_hash = original.recorded_ledger().content()["content_hash"]
        .as_str()
        .ok_or_else(|| conflict("validation_history_uses_ledger"))?;
    Ok(ValidationReservationUse {
        source_index,
        job_id: original.job_id(),
        facts: ValidationHoldoutUse {
            evidence_hash,
            shared_observations: original.overlap().shared.len(),
            original_stage: None,
            kind: ValidationHoldoutUseKind::EvaluationReservation,
            used_at: Some(at),
            owner: Some(ValidationHoldoutUseOwner {
                identity,
                child_job_id: None,
            }),
        },
        overlap: original.overlap(),
        recorded_ledger_hash,
        original,
    })
}

/// Pure preparation over one immutable snapshot. reserved_bytes contains other live values
/// beyond original.retained_bytes(); previous_visits includes every earlier preparation.
/// The caller supplies its existing cancellation/deadline check; this function starts no clock.
/// Counts, source bytes, retained originals and visits are cumulative across all sections.
pub fn prepare_validation_history_uses<'a>(
    original: &'a ValidationSourceHistory,
    reserved_bytes: usize,
    previous_visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationHistoryUses<'a>> {
    check()?;
    anchors(original)?;
    if previous_visits < original.reference_visits() {
        return Err(conflict("validation_history_uses_prefix").into());
    }
    let rules = ValidationRules::baseline();
    let maximum = rules.maximum_frozen_bytes;
    let source_counts = [
        original.research().sources().len(),
        original.comparisons().sources().len(),
        original.reservations().reservations().len(),
    ];
    budget(rules.maximum_total_samples, &source_counts)?;
    let mut visits = previous_visits;
    tick(&mut visits, 1, check)?;
    let held = space(&[reserved_bytes, original.retained_bytes()])?;
    // Each existing projector admits its borrowed section itself. Subtract only that section
    // from the complete live prefix; every other section and previously built use stays held.
    let research_reserved = held
        .checked_sub(size(original.research(), maximum)?)
        .ok_or_else(|| conflict("validation_history_uses_workspace"))?;
    let research =
        prepare_validation_research_uses(original.research(), research_reserved, visits, check)?;
    let comparison_reserved = research
        .retained_bytes()
        .checked_sub(size(original.comparisons(), maximum)?)
        .ok_or_else(|| conflict("validation_history_uses_workspace"))?;
    let comparisons = prepare_validation_comparison_uses(
        original.comparisons(),
        comparison_reserved,
        research.reference_visits(),
        check,
    )?;
    let use_counts = [
        research.uses().len(),
        comparisons.uses().len(),
        source_counts[2],
    ];
    budget(rules.maximum_total_samples, &use_counts)?;
    visits = comparisons.reference_visits();
    let prefix = comparisons.retained_bytes();
    let mut result = ValidationHistoryUses {
        version: VERSION,
        protocol_id: original.research().protocol_id,
        protocol_hash: &original.research().protocol_hash,
        inventory_hash: &original.research().inventory_hash,
        source_history_hash: original.content_hash(),
        snapshot_revision: original.research().snapshot_revision(),
        snapshot_read_at: original.research().snapshot_read_at(),
        source_counts,
        use_counts,
        research,
        comparisons,
        reservations: vec![],
        content_hash: "0".repeat(64),
        original,
        retained: 0,
        visits: 0,
    };
    let mut reservation_bytes = 0;
    for (index, item) in original.reservations().reservations().iter().enumerate() {
        tick(&mut visits, 1, check)?;
        space(&[
            prefix,
            reservation_bytes,
            reservation_bytes,
            reservation_bytes,
            4096,
        ])?;
        let usage = reservation(index, item)?;
        let bytes = size(&usage, maximum)?;
        reservation_bytes = space(&[reservation_bytes, bytes, 1])?;
        space(&[
            prefix,
            reservation_bytes,
            reservation_bytes,
            reservation_bytes,
        ])?;
        result.reservations.push(usage);
    }
    let bytes = size(&result, maximum)?;
    result.retained = space(&[held, bytes, bytes, bytes, 65536])?;
    result.content_hash = content_hash(&result)?;
    result.visits = visits;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_history_uses_tests.rs"]
pub(crate) mod tests;
