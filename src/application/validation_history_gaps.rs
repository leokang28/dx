//! Explicit uncertainty over immutable internal history, not evidence that a use occurred.
//! External viewing is outside this system-internal execution-order attestation.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_history_uses::ValidationHistoryUses,
    validation_observation_scope::ValidationObservationKey,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration_scope::tick,
    validation_research_input_history::{ValidationResearchInputObservation, space},
};
use crate::domain::{
    policy::content_hash,
    research_partitions::ResearchStage,
    state_inputs::conflict,
    validation_holdout::{ValidationHoldoutUse, ValidationHoldoutUseKind},
    validation_rules::ValidationRules,
};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;
#[path = "validation_history_gap_scope.rs"]
mod scope;
const VERSION: &str = "m4-validation-history-gaps-v2";
const PURPOSES: [Option<ResearchStage>; 5] = [
    Some(ResearchStage::Train),
    Some(ResearchStage::Tune),
    Some(ResearchStage::Calibration),
    Some(ResearchStage::Test),
    None,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationHistoryGapOrigin {
    ResearchExecutionOrRead {
        source_index: usize,
    },
    ComparisonExecutionOrRead {
        source_index: usize,
    },
    UnverifiedRecordedUse {
        reservation_index: usize,
        use_index: usize,
    },
    RecordedIncompleteReason {
        reservation_index: usize,
        reason_index: usize,
    },
}
#[derive(Debug, Serialize)]
pub struct ValidationHistoryGap<'a> {
    origin: ValidationHistoryGapOrigin,
    job_id: Uuid,
    facts: ValidationHoldoutUse,
    reason: &'a str,
    /// Some only when the complete original physical row envelope is known.
    possible_rows: Option<usize>,
    label_counts: Option<[usize; 3]>,
    overlap_physical_rows: Option<usize>,
    observations: Vec<ValidationObservationKey>,
    #[serde(skip)]
    original_claim: Option<&'a Value>,
}
impl<'a> ValidationHistoryGap<'a> {
    pub fn origin(&self) -> ValidationHistoryGapOrigin {
        self.origin
    }
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn facts(&self) -> &ValidationHoldoutUse {
        &self.facts
    }
    pub fn reason(&self) -> &str {
        self.reason
    }
    pub fn possible_rows(&self) -> Option<usize> {
        self.possible_rows
    }
    pub fn label_counts(&self) -> Option<&[usize; 3]> {
        self.label_counts.as_ref()
    }
    pub fn overlap_physical_rows(&self) -> Option<usize> {
        self.overlap_physical_rows
    }
    pub fn observations(&self) -> &[ValidationObservationKey] {
        &self.observations
    }
    pub fn original_claim(&self) -> Option<&'a Value> {
        self.original_claim
    }
}

/// A gap inventory, not complete ownership/first-use authority. Publication never erases a
/// missing execution/read audit; zero internal sources do not fabricate an unknown use.
/// ```compile_fail
/// let _: dx::application::validation_history_gaps::ValidationHistoryGaps<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn erase(g: &mut dx::application::validation_history_gaps::ValidationHistoryGaps<'_>) { g.gaps().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationHistoryGaps<'a> {
    version: &'static str,
    source_uses_hash: &'a str,
    source_history_hash: &'a str,
    /// This explicit scope limit is not an internal unknown-use record or a blanket rejection.
    external_access_attested: bool,
    gaps: Vec<ValidationHistoryGap<'a>>,
    content_hash: String,
    #[serde(skip)]
    original: &'a ValidationHistoryUses<'a>,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationHistoryGaps<'a> {
    pub fn original(&self) -> &'a ValidationHistoryUses<'a> {
        self.original
    }
    pub fn gaps(&self) -> &[ValidationHistoryGap<'a>] {
        &self.gaps
    }
    pub fn external_access_attested(&self) -> bool {
        self.external_access_attested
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
struct Builder<'a> {
    output: ValidationHistoryGaps<'a>,
    held: usize,
    encoded: usize,
    prior_use_count: usize,
}
impl<'a> Builder<'a> {
    fn held(&self, extra: usize) -> Result<usize> {
        space(&[self.held, self.encoded, self.encoded, self.encoded, extra])
    }
    fn add(
        &mut self,
        gap: ValidationHistoryGap<'a>,
        extra: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        budget(
            ValidationRules::baseline().maximum_total_samples,
            &[self.prior_use_count, self.output.gaps.len(), 1],
        )?;
        tick(&mut self.output.visits, 1, check)?;
        let bytes = size(&gap, ValidationRules::baseline().maximum_frozen_bytes)?;
        self.encoded = space(&[self.encoded, bytes, 1])?;
        self.held(extra)?;
        self.output.gaps.push(gap);
        Ok(())
    }
    fn source(
        &mut self,
        origin: ValidationHistoryGapOrigin,
        job_id: Uuid,
        root: &str,
        rows: &[ValidationResearchInputObservation],
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        let groups = scope::collect(
            rows.iter().map(scope::row),
            self.held(0)?,
            &mut self.output.visits,
            check,
        )?;
        let workspace = groups.iter().map(|g| g.observations.len()).sum::<usize>() * 512 + 4096;
        for (stage, group) in PURPOSES.into_iter().zip(groups) {
            self.held(workspace)?;
            // Original source identity and purpose remain stable after new receipts or a
            // different current Test intersection. No actual-use clock is invented.
            let family = match origin {
                ValidationHistoryGapOrigin::ResearchExecutionOrRead { .. } => "research",
                ValidationHistoryGapOrigin::ComparisonExecutionOrRead { .. } => "comparison",
                _ => return Err(conflict("validation_history_gap_source").into()),
            };
            let gap = ValidationHistoryGap {
                origin,
                job_id,
                facts: unknown(
                    content_hash(&(VERSION, family, job_id, root, stage))?,
                    stage,
                    group.observations.len(),
                ),
                reason: "unrecorded_execution_or_read_before_or_outside_publication",
                possible_rows: Some(group.rows),
                label_counts: Some(group.labels),
                overlap_physical_rows: Some(group.overlap_rows),
                observations: group.observations,
                original_claim: None,
            };
            self.add(gap, workspace, check)?;
        }
        Ok(())
    }
    fn recorded(&mut self, index: usize, check: RegistrationSourceCheck<'_>) -> Result<()> {
        let original = self.output.original.original();
        let proof = original
            .prior_scans()
            .get(index)
            .ok_or_else(|| conflict("validation_history_gap_scan_directory"))?;
        let old = &self
            .output
            .original
            .original()
            .reservations()
            .reservations()[index];
        if proof.job_id() != old.job_id()
            || proof.ledger_hash() != old.recorded_ledger().content()["content_hash"]
            || proof.first_evaluation_at() != old.clocks().reserved_at()
        {
            return Err(conflict("validation_history_gap_scan_directory").into());
        }
        tick(&mut self.output.visits, 1, check)?;
        // The actual reservation and current original sources remain in their own
        // sections. This old scan is preserved as a complete reference in scan v2.
        if proof.scan().is_some() {
            return Ok(());
        }
        let body = old.recorded_ledger().content();
        let root = body["content_hash"]
            .as_str()
            .ok_or_else(|| conflict("validation_history_gap_ledger"))?;
        let claims = body["uses"]
            .as_array()
            .ok_or_else(|| conflict("validation_history_gap_ledger"))?;
        let reasons = body["incomplete_reasons"]
            .as_array()
            .ok_or_else(|| conflict("validation_history_gap_ledger"))?;
        for (use_index, claim) in claims.iter().enumerate() {
            let observations = scope::intersection(
                claim,
                &old.overlap().shared,
                self.held(0)?,
                &mut self.output.visits,
                check,
            )?;
            let workspace = observations.len() * 512 + 4096;
            self.held(workspace)?;
            let hash = claim["facts"]["evidence_hash"]
                .as_str()
                .ok_or_else(|| conflict("validation_history_gap_claim"))?;
            let stage = scope::stage(&claim["facts"]["original_stage"])?;
            self.add(
                ValidationHistoryGap {
                    origin: ValidationHistoryGapOrigin::UnverifiedRecordedUse {
                        reservation_index: index,
                        use_index,
                    },
                    job_id: old.job_id(),
                    facts: unknown(
                        content_hash(&(VERSION, "recorded_use", old.job_id(), root, hash))?,
                        stage,
                        observations.len(),
                    ),
                    reason: claim["unknown_reason"]
                        .as_str()
                        .unwrap_or("recorded_use_is_not_certified_by_physical_restoration"),
                    possible_rows: None,
                    label_counts: None,
                    overlap_physical_rows: None,
                    observations,
                    original_claim: Some(claim),
                },
                workspace,
                check,
            )?;
        }
        for (reason_index, reason) in reasons.iter().enumerate() {
            let reason = reason
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| conflict("validation_history_gap_reason"))?;
            let workspace = old.overlap().shared.len() * 512 + 4096;
            self.held(workspace)?;
            tick(&mut self.output.visits, old.overlap().shared.len(), check)?;
            self.add(
                ValidationHistoryGap {
                    origin: ValidationHistoryGapOrigin::RecordedIncompleteReason {
                        reservation_index: index,
                        reason_index,
                    },
                    job_id: old.job_id(),
                    facts: unknown(
                        content_hash(&(
                            VERSION,
                            "recorded_reason",
                            old.job_id(),
                            root,
                            reason_index,
                        ))?,
                        None,
                        old.overlap().shared.len(),
                    ),
                    reason,
                    possible_rows: None,
                    label_counts: None,
                    overlap_physical_rows: None,
                    observations: old.overlap().shared.clone(),
                    original_claim: None,
                },
                workspace,
                check,
            )?;
        }
        Ok(())
    }
}
fn unknown(
    evidence_hash: String,
    stage: Option<ResearchStage>,
    shared: usize,
) -> ValidationHoldoutUse {
    ValidationHoldoutUse {
        evidence_hash,
        shared_observations: shared,
        original_stage: stage,
        kind: ValidationHoldoutUseKind::UnknownUse,
        used_at: None,
        owner: None,
    }
}

/// All source evidence and existing uses stay retained. The check is the caller's original
/// cancellation/deadline; no attempt counter, current job state or publication count clears gaps.
pub fn prepare_validation_history_gaps<'a>(
    original: &'a ValidationHistoryUses<'a>,
    reserved_bytes: usize,
    previous_visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationHistoryGaps<'a>> {
    check()?;
    if previous_visits < original.reference_visits() {
        return Err(conflict("validation_history_gap_prefix").into());
    }
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    if original.original().prior_scans().len() != original.reservations().len() {
        return Err(conflict("validation_history_gap_scan_directory").into());
    }
    let held = space(&[reserved_bytes, original.retained_bytes(), 65536])?;
    let prior_use_count = budget(
        ValidationRules::baseline().maximum_total_samples,
        original.use_counts(),
    )?;
    let output = ValidationHistoryGaps {
        version: VERSION,
        source_uses_hash: original.content_hash(),
        source_history_hash: original.original().content_hash(),
        external_access_attested: false,
        gaps: vec![],
        content_hash: "0".repeat(64),
        original,
        retained: 0,
        visits: previous_visits,
    };
    let mut builder = Builder {
        encoded: size(&output, maximum)?,
        output,
        held,
        prior_use_count,
    };
    tick(&mut builder.output.visits, 1, check)?;
    for (source_index, (source, publication)) in original
        .original()
        .research()
        .sources()
        .iter()
        .zip(original.original().research().publications())
        .enumerate()
    {
        builder.source(
            ValidationHistoryGapOrigin::ResearchExecutionOrRead { source_index },
            source.job_id(),
            &publication.view().context.preparation_hash,
            source.rows(),
            check,
        )?;
    }
    for (source_index, source) in original
        .original()
        .comparisons()
        .sources()
        .iter()
        .enumerate()
    {
        builder.source(
            ValidationHistoryGapOrigin::ComparisonExecutionOrRead { source_index },
            source.context().job_id,
            &source.context().header_hash,
            source.original().rows(),
            check,
        )?;
    }
    for index in 0..original.reservations().len() {
        builder.recorded(index, check)?;
    }
    let bytes = size(&builder.output, maximum)?;
    builder.output.retained = space(&[held, bytes, bytes, bytes])?;
    builder.output.content_hash = content_hash(&builder.output)?;
    check()?;
    Ok(builder.output)
}

#[cfg(test)]
#[path = "validation_history_gaps_tests.rs"]
mod tests;
