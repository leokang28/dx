//! Complete internal history over one physical source snapshot. This is evidence for the
//! subsequent atomic reservation, not first-use permission or an audit of external access.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_comparison_uses::ValidationComparisonUseScope,
    validation_history_children::{
        ValidationHistoryChildRelation, ValidationHistoryChildren,
        prepare_validation_history_child_relations,
    },
    validation_history_gaps::{ValidationHistoryGapOrigin, prepare_validation_history_gaps},
    validation_history_uses::prepare_validation_history_uses,
    validation_observation_scope::ValidationObservationKey,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration_scope::{ValidationRegistrationScopes, tick},
    validation_research_input_history::space,
    validation_source_history::{ValidationSourceHistory, ValidationSourceHistoryQuery},
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_holdout::ValidationHoldoutUse,
    validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

const VERSION: &str = "m4-validation-complete-history-v2";

pub struct ValidationHistoryQuery<'a> {
    pub sources: ValidationSourceHistoryQuery<'a>,
    /// Prepared from the actual immutable parent. Its complete root is checked again.
    pub children: ValidationHistoryChildren,
}
pub trait ValidationHistoryRepository {
    fn validation_history(
        &self,
        query: ValidationHistoryQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationHistory>> + Send;
}

/// Coordinates into the complete original projection. use_index is local to the indicated
/// section, whose hash is retained. Original model diagnostics remain in the physical source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationHistoryUseOrigin {
    Research {
        source_index: usize,
        use_index: usize,
    },
    Comparison {
        source_index: usize,
        use_index: usize,
    },
    Reservation {
        source_index: usize,
    },
    Gap {
        origin: ValidationHistoryGapOrigin,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationHistoryUseCertainty {
    Confirmed,
    NotExecuted,
    Possible,
    Unknown,
}

/// Counts have their original meanings: physical rows, labels, eligible rows, potential
/// selected scope, actual used rows, and overlapping physical rows. None is never zero.
#[derive(Debug, Serialize)]
pub struct ValidationHistoryUseRecord {
    origin: ValidationHistoryUseOrigin,
    job_id: Uuid,
    evidence_unit: Option<usize>,
    certainty: ValidationHistoryUseCertainty,
    facts: ValidationHoldoutUse,
    physical_rows: Option<usize>,
    label_counts: Option<[usize; 3]>,
    eligible_rows: Option<usize>,
    scope_rows: Option<usize>,
    used_rows: Option<usize>,
    overlap_physical_rows: Option<usize>,
    observations: Vec<ValidationObservationKey>,
    unknown_reason: Option<String>,
}
impl ValidationHistoryUseRecord {
    pub fn origin(&self) -> ValidationHistoryUseOrigin {
        self.origin
    }
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn evidence_unit(&self) -> Option<usize> {
        self.evidence_unit
    }
    pub fn certainty(&self) -> ValidationHistoryUseCertainty {
        self.certainty
    }
    pub fn facts(&self) -> &ValidationHoldoutUse {
        &self.facts
    }
    pub fn observations(&self) -> &[ValidationObservationKey] {
        &self.observations
    }
    pub fn unknown_reason(&self) -> Option<&str> {
        self.unknown_reason.as_deref()
    }
    pub fn physical_rows(&self) -> Option<usize> {
        self.physical_rows
    }
    pub fn label_counts(&self) -> Option<&[usize; 3]> {
        self.label_counts.as_ref()
    }
    pub fn eligible_rows(&self) -> Option<usize> {
        self.eligible_rows
    }
    pub fn scope_rows(&self) -> Option<usize> {
        self.scope_rows
    }
    pub fn used_rows(&self) -> Option<usize> {
        self.used_rows
    }
    pub fn overlap_physical_rows(&self) -> Option<usize> {
        self.overlap_physical_rows
    }
}

/// Owns the original evidence exactly once. Temporary borrowed projections are discarded
/// only after their complete facts/coordinates and hashes have been retained.
/// ```compile_fail
/// let _: dx::application::validation_history_complete::ValidationHistory = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn erase(h: &mut dx::application::validation_history_complete::ValidationHistory) { h.uses().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationHistory {
    version: &'static str,
    inventory_hash: String,
    scope_hash: String,
    protected_observations: usize,
    source_counts: [usize; 3],
    /// Research, comparison, reservation, unknown gap; all zero/disjoint records remain.
    use_counts: [usize; 4],
    projection_hashes: [String; 3],
    internal_scan_complete: bool,
    external_access_attested: bool,
    uses: Vec<ValidationHistoryUseRecord>,
    child_relations: Vec<ValidationHistoryChildRelation>,
    children: ValidationHistoryChildren,
    original: ValidationSourceHistory,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationHistory {
    pub fn original(&self) -> &ValidationSourceHistory {
        &self.original
    }
    pub fn children(&self) -> &ValidationHistoryChildren {
        &self.children
    }
    pub fn child_relations(&self) -> &[ValidationHistoryChildRelation] {
        &self.child_relations
    }
    pub fn uses(&self) -> &[ValidationHistoryUseRecord] {
        &self.uses
    }
    pub fn inventory_hash(&self) -> &str {
        &self.inventory_hash
    }
    pub fn scope_hash(&self) -> &str {
        &self.scope_hash
    }
    pub fn protected_observations(&self) -> usize {
        self.protected_observations
    }
    pub fn source_counts(&self) -> &[usize; 3] {
        &self.source_counts
    }
    pub fn use_counts(&self) -> &[usize; 4] {
        &self.use_counts
    }
    pub fn internal_scan_complete(&self) -> bool {
        self.internal_scan_complete
    }
    pub fn external_access_attested(&self) -> bool {
        self.external_access_attested
    }
    pub fn snapshot_revision(&self) -> i64 {
        self.original.research().snapshot_revision()
    }
    pub fn snapshot_read_at(&self) -> DateTime<Utc> {
        self.original.research().snapshot_read_at()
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

struct Records<'a> {
    observations: &'a [ValidationObservationKey],
    held: usize,
    bytes: usize,
    visits: usize,
    records: Vec<ValidationHistoryUseRecord>,
}
impl Records<'_> {
    // Check before cloning even one complete overlap or its potentially large reason.
    fn admit(&self, rows: usize, reason_bytes: usize) -> Result<()> {
        let extra = rows
            .checked_mul(512)
            .and_then(|v| v.checked_add(reason_bytes))
            .ok_or_else(|| super::history_inputs::capacity("validation_history_workspace"))?;
        space(&[
            self.held, self.bytes, self.bytes, self.bytes, extra, extra, extra, 4096,
        ])?;
        Ok(())
    }
    fn push(
        &mut self,
        record: ValidationHistoryUseRecord,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        use crate::domain::validation_holdout::ValidationHoldoutUseKind as K;
        use ValidationHistoryUseCertainty as C;
        budget(
            ValidationRules::baseline().maximum_total_samples,
            &[self.records.len(), 1],
        )?;
        tick(&mut self.visits, 1, check)?;
        if record.facts.shared_observations != record.observations.len()
            || (record.certainty == C::Confirmed
                && (record.facts.used_at.is_none() || record.facts.kind == K::UnknownUse))
            || (record.certainty == C::NotExecuted
                && (!record.observations.is_empty() || record.used_rows != Some(0)))
            || (matches!(record.certainty, C::Possible | C::Unknown)
                && (record.facts.kind != K::UnknownUse
                    || record.facts.used_at.is_some()
                    || record.facts.owner.is_some()))
            || ((record.facts.kind == K::UnknownUse || record.facts.used_at.is_none())
                && record
                    .unknown_reason
                    .as_ref()
                    .is_none_or(|s| s.trim().is_empty()))
        {
            return Err(conflict("validation_history_use_mapping").into());
        }
        let mut previous = None;
        for key in &record.observations {
            tick(
                &mut self.visits,
                1 + self.observations.len().checked_ilog2().unwrap_or(0) as usize,
                check,
            )?;
            if previous.is_some_and(|p| p >= key) || self.observations.binary_search(key).is_err() {
                return Err(conflict("validation_history_use_overlap").into());
            }
            previous = Some(key);
        }
        self.bytes = space(&[
            self.bytes,
            size(&record, ValidationRules::baseline().maximum_frozen_bytes)?,
            1,
        ])?;
        self.admit(0, 0)?;
        self.records.push(record);
        Ok(())
    }
}

/// Pure preparation: the caller's existing deadline/cancellation remains in force. It takes
/// ownership of the single actual source and current declaration; no new clock or SQL read.
/// reserved_bytes excludes these two inputs and the borrowed scopes.
pub fn prepare_validation_history(
    original: ValidationSourceHistory,
    children: ValidationHistoryChildren,
    scopes: &ValidationRegistrationScopes,
    reserved_bytes: usize,
    previous_visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationHistory> {
    check()?;
    let r = original.research();
    if r.protocol_id != scopes.protocol_id()
        || r.protocol_hash != scopes.protocol_hash()
        || r.inventory_hash != scopes.content_hash()
        || previous_visits < scopes.reference_visits()
        || previous_visits < children.reference_visits()
    {
        return Err(conflict("validation_history_scope").into());
    }
    let reserved = space(&[
        reserved_bytes,
        size(scopes, ValidationRules::baseline().maximum_frozen_bytes)?,
    ])?;
    let uses = prepare_validation_history_uses(
        &original,
        space(&[reserved, children.retained_bytes()])?,
        previous_visits,
        check,
    )?;
    let gaps = prepare_validation_history_gaps(&uses, 0, uses.reference_visits(), check)?;
    let child_reserved = gaps
        .retained_bytes()
        .checked_sub(original.retained_bytes())
        .and_then(|n| n.checked_sub(children.retained_bytes()))
        .ok_or_else(|| conflict("validation_history_workspace"))?;
    let relations = prepare_validation_history_child_relations(
        &original,
        Some(&children),
        child_reserved,
        gaps.reference_visits(),
        check,
    )?;
    let counts = [
        uses.use_counts()[0],
        uses.use_counts()[1],
        uses.use_counts()[2],
        gaps.gaps().len(),
    ];
    budget(ValidationRules::baseline().maximum_total_samples, &counts)?;
    let mut out = Records {
        observations: scopes.all_test().observations(),
        held: relations.retained_bytes(),
        bytes: 0,
        visits: relations.reference_visits(),
        records: vec![],
    };
    for (use_index, item) in uses.research().uses().iter().enumerate() {
        out.admit(item.observations().len(), 0)?;
        out.push(
            ValidationHistoryUseRecord {
                origin: ValidationHistoryUseOrigin::Research {
                    source_index: item.source_index(),
                    use_index,
                },
                job_id: item.job_id(),
                evidence_unit: item.evidence_unit(),
                certainty: ValidationHistoryUseCertainty::Confirmed,
                facts: ValidationHoldoutUse {
                    evidence_hash: item.evidence_hash().into(),
                    shared_observations: item.observations().len(),
                    original_stage: item.original_stage(),
                    kind: item.kind(),
                    used_at: Some(item.used_at()),
                    owner: None,
                },
                physical_rows: Some(item.original_rows()),
                label_counts: Some(*item.label_counts()),
                eligible_rows: None,
                scope_rows: Some(item.selected_rows()),
                used_rows: Some(item.selected_rows()),
                overlap_physical_rows: Some(item.overlap_physical_rows()),
                observations: item
                    .observations()
                    .iter()
                    .map(|o| o.key().clone())
                    .collect(),
                unknown_reason: None,
            },
            check,
        )?;
    }
    for (use_index, item) in uses.comparisons().uses().iter().enumerate() {
        let certainty = match item.scope() {
            ValidationComparisonUseScope::Confirmed => ValidationHistoryUseCertainty::Confirmed,
            ValidationComparisonUseScope::NotExecuted => ValidationHistoryUseCertainty::NotExecuted,
            ValidationComparisonUseScope::Possible => ValidationHistoryUseCertainty::Possible,
        };
        let possible = certainty == ValidationHistoryUseCertainty::Possible;
        out.admit(item.observations().len(), 128)?;
        out.push(
            ValidationHistoryUseRecord {
                origin: ValidationHistoryUseOrigin::Comparison {
                    source_index: item.source_index(),
                    use_index,
                },
                job_id: item.job_id(),
                evidence_unit: item.receipt().map(|p| p.ordinal),
                certainty,
                facts: ValidationHoldoutUse {
                    evidence_hash: item.evidence_hash().into(),
                    shared_observations: item.observations().len(),
                    original_stage: item.original_stage(),
                    kind: item.kind(),
                    used_at: (!possible).then_some(item.used_at()),
                    owner: None,
                },
                physical_rows: Some(item.original_rows()),
                label_counts: Some(*item.label_counts()),
                eligible_rows: Some(item.eligible_rows()),
                scope_rows: Some(item.scope_rows()),
                used_rows: item.used_rows(),
                overlap_physical_rows: Some(item.overlap_physical_rows()),
                observations: item
                    .observations()
                    .iter()
                    .map(|o| o.key().clone())
                    .collect(),
                unknown_reason: possible
                    .then(|| "published_failure_preserves_only_possible_use_scope".into()),
            },
            check,
        )?;
    }
    for item in uses.reservations() {
        out.admit(item.overlap().shared.len(), 0)?;
        out.push(
            ValidationHistoryUseRecord {
                origin: ValidationHistoryUseOrigin::Reservation {
                    source_index: item.source_index(),
                },
                job_id: item.job_id(),
                evidence_unit: None,
                certainty: ValidationHistoryUseCertainty::Confirmed,
                facts: item.facts().clone(),
                physical_rows: None,
                label_counts: None,
                eligible_rows: None,
                scope_rows: None,
                used_rows: None,
                overlap_physical_rows: None,
                observations: item.overlap().shared.clone(),
                unknown_reason: None,
            },
            check,
        )?;
    }
    for item in gaps.gaps() {
        out.admit(item.observations().len(), item.reason().len())?;
        out.push(
            ValidationHistoryUseRecord {
                origin: ValidationHistoryUseOrigin::Gap {
                    origin: item.origin(),
                },
                job_id: item.job_id(),
                evidence_unit: None,
                certainty: ValidationHistoryUseCertainty::Unknown,
                facts: item.facts().clone(),
                physical_rows: item.possible_rows(),
                label_counts: item.label_counts().copied(),
                eligible_rows: None,
                scope_rows: item.possible_rows(),
                used_rows: None,
                overlap_physical_rows: item.overlap_physical_rows(),
                observations: item.observations().to_vec(),
                unknown_reason: Some(item.reason().into()),
            },
            check,
        )?;
    }
    let source_counts = *uses.source_counts();
    let hashes = [
        uses.content_hash().into(),
        gaps.content_hash().into(),
        relations.content_hash().into(),
    ];
    let child_relations = relations.into_relations();
    drop(gaps);
    drop(uses);
    let mut result = ValidationHistory {
        version: VERSION,
        inventory_hash: scopes.content_hash().into(),
        scope_hash: scopes.all_test().observation_scope_hash().into(),
        protected_observations: scopes.all_test().observations().len(),
        source_counts,
        use_counts: counts,
        projection_hashes: hashes,
        internal_scan_complete: true,
        external_access_attested: false,
        uses: out.records,
        child_relations,
        children,
        original,
        content_hash: "0".repeat(64),
        retained: 0,
        visits: out.visits,
    };
    let bytes = size(&result, ValidationRules::baseline().maximum_frozen_bytes)?;
    result.retained = space(&[
        reserved,
        bytes,
        bytes,
        bytes,
        result.original.reservations().retained_extra(),
        65536,
    ])?;
    // The borrowed projections are gone, but hashing the full original source
    // still temporarily duplicates its ledger trees. Charge that copy here.
    space(&[
        result.retained,
        result.original.reservations().retained_extra(),
    ])?;
    result.content_hash = content_hash(&result)?;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_history_complete_tests.rs"]
mod tests;
