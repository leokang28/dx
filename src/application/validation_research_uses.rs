//! Actual frozen labels and published research ranges. Comparison use and prior
//! reservations remain separate evidence; this ledger cannot grant first-use rights.
use super::{
    comparison_samples::size,
    error::Result,
    history_inputs::capacity,
    validation_observation_scope::ValidationObservationKey,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration_scope::tick,
    validation_research_input_history::{
        ValidationResearchInputHistory, ValidationResearchInputObservation, space,
    },
};
use crate::domain::{
    policy::content_hash, research_partitions::ResearchStage, state_inputs::conflict,
    validation_holdout::ValidationHoldoutUseKind, validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{collections::BTreeMap, ops::Range};
use uuid::Uuid;

const VERSION: &str = "m4-validation-research-uses-v1";
const PURPOSES: [Option<ResearchStage>; 5] = [
    Some(ResearchStage::Train),
    Some(ResearchStage::Tune),
    Some(ResearchStage::Calibration),
    Some(ResearchStage::Test),
    None,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationResearchUsePhase {
    FrozenLabels,
    SampleBatch,
    Summary,
}

#[derive(Debug, Serialize)]
pub struct ValidationUsedObservation {
    scope_source: usize,
    key: ValidationObservationKey,
}
impl ValidationUsedObservation {
    pub(crate) fn new(scope_source: usize, key: ValidationObservationKey) -> Self {
        Self { scope_source, key }
    }
    pub fn scope_source(&self) -> usize {
        self.scope_source
    }
    pub fn key(&self) -> &ValidationObservationKey {
        &self.key
    }
}

/// Zero selected rows is an observed absence of this use, not an unknown use or a
/// fictitious publication. Unknown/absent labels remain in the physical denominator.
#[derive(Debug, Serialize)]
pub struct ValidationResearchUse {
    source_index: usize,
    job_id: Uuid,
    phase: ValidationResearchUsePhase,
    original_stage: Option<ResearchStage>,
    evidence_unit: Option<usize>,
    generation: Option<i64>,
    used_at: DateTime<Utc>,
    sealed_at: Option<DateTime<Utc>>,
    body_hash: String,
    evidence_hash: String,
    first_sample: usize,
    scope_samples: usize,
    original_rows: usize,
    /// Known (including 0/false), unknown, no label, before use selection.
    label_counts: [usize; 3],
    selected_rows: usize,
    overlap_physical_rows: usize,
    observations: Vec<ValidationUsedObservation>,
}
impl ValidationResearchUse {
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn phase(&self) -> ValidationResearchUsePhase {
        self.phase
    }
    pub fn kind(&self) -> ValidationHoldoutUseKind {
        match self.phase {
            ValidationResearchUsePhase::FrozenLabels => ValidationHoldoutUseKind::VisibleLabel,
            ValidationResearchUsePhase::SampleBatch | ValidationResearchUsePhase::Summary => {
                ValidationHoldoutUseKind::PublishedResult
            }
        }
    }
    pub fn original_stage(&self) -> Option<ResearchStage> {
        self.original_stage
    }
    pub fn evidence_unit(&self) -> Option<usize> {
        self.evidence_unit
    }
    pub fn used_at(&self) -> DateTime<Utc> {
        self.used_at
    }
    pub fn evidence_hash(&self) -> &str {
        &self.evidence_hash
    }
    pub fn original_rows(&self) -> usize {
        self.original_rows
    }
    pub fn label_counts(&self) -> &[usize; 3] {
        &self.label_counts
    }
    pub fn selected_rows(&self) -> usize {
        self.selected_rows
    }
    pub fn overlap_physical_rows(&self) -> usize {
        self.overlap_physical_rows
    }
    pub fn observations(&self) -> &[ValidationUsedObservation] {
        &self.observations
    }
}

/// Borrowed actual source evidence must remain alive. Counts of publications never assert
/// successful fitting, known labels, complete holdout history, or a reservation owner.
/// ```compile_fail
/// let _: dx::application::validation_research_uses::ValidationResearchUses<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn alter(u: &mut dx::application::validation_research_uses::ValidationResearchUses<'_>) { u.uses().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationResearchUses<'a> {
    version: &'static str,
    protocol_id: Uuid,
    protocol_hash: String,
    inventory_hash: String,
    original_history_hash: String,
    snapshot_revision: i64,
    snapshot_read_at: DateTime<Utc>,
    source_count: usize,
    uses: Vec<ValidationResearchUse>,
    content_hash: String,
    #[serde(skip)]
    original: &'a ValidationResearchInputHistory,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationResearchUses<'a> {
    pub fn original(&self) -> &'a ValidationResearchInputHistory {
        self.original
    }
    pub fn uses(&self) -> &[ValidationResearchUse] {
        &self.uses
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LabelVisibility {
    Known,
    Unknown,
    Absent,
}
fn visibility(label: Option<&crate::domain::research_labels::ResearchLabel>) -> LabelVisibility {
    match label {
        Some(l) if l.value.is_some() => LabelVisibility::Known,
        Some(_) => LabelVisibility::Unknown,
        None => LabelVisibility::Absent,
    }
}
#[derive(Clone, Copy)]
struct UseRow<'a> {
    ordinal: usize,
    stage: Option<ResearchStage>,
    label: LabelVisibility,
    key: &'a ValidationObservationKey,
    scope_source: Option<usize>,
}
fn row(value: &ValidationResearchInputObservation) -> UseRow<'_> {
    UseRow {
        ordinal: value.ordinal(),
        stage: value.stage(),
        key: value.key(),
        scope_source: value.scope_source(),
        label: visibility(value.label()),
    }
}
struct Evidence<'a> {
    source_index: usize,
    job_id: Uuid,
    phase: ValidationResearchUsePhase,
    unit: Option<usize>,
    generation: Option<i64>,
    at: DateTime<Utc>,
    sealed_at: Option<DateTime<Utc>>,
    body_hash: &'a str,
    range: Range<usize>,
}

fn collect<'a>(
    evidence: &Evidence<'_>,
    stage: Option<ResearchStage>,
    rows: impl IntoIterator<Item = UseRow<'a>>,
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationResearchUse> {
    tick(visits, 1, check)?;
    let mut value = ValidationResearchUse {
        source_index: evidence.source_index,
        job_id: evidence.job_id,
        phase: evidence.phase,
        original_stage: stage,
        evidence_unit: evidence.unit,
        generation: evidence.generation,
        used_at: evidence.at,
        sealed_at: evidence.sealed_at,
        body_hash: evidence.body_hash.into(),
        evidence_hash: "0".repeat(64),
        first_sample: evidence.range.start,
        scope_samples: evidence
            .range
            .end
            .checked_sub(evidence.range.start)
            .ok_or_else(|| conflict("validation_research_use_range"))?,
        original_rows: 0,
        label_counts: [0; 3],
        selected_rows: 0,
        overlap_physical_rows: 0,
        observations: vec![],
    };
    // Bounded counters/identity plus map and encoding workspace; include map and final vector
    // simultaneously before cloning any canonical key.
    let fixed = space(&[held, 65536])?;
    let mut observations = BTreeMap::new();
    let mut ordinal = evidence.range.start;
    for r in rows {
        tick(visits, 1, check)?;
        if r.ordinal != ordinal || ordinal >= evidence.range.end {
            return Err(conflict("validation_research_use_range").into());
        }
        ordinal += 1;
        if r.stage != stage {
            continue;
        }
        value.original_rows += 1;
        value.label_counts[match r.label {
            LabelVisibility::Known => 0,
            LabelVisibility::Unknown => 1,
            LabelVisibility::Absent => 2,
        }] += 1;
        if evidence.phase == ValidationResearchUsePhase::FrozenLabels
            && !matches!(r.label, LabelVisibility::Known)
        {
            continue;
        }
        value.selected_rows += 1;
        if let Some(source) = r.scope_source {
            value.overlap_physical_rows += 1;
            if let Some(previous) = observations.get(r.key) {
                if *previous != source {
                    return Err(conflict("validation_research_use_alias").into());
                }
            } else {
                let map_bytes = (observations.len() + 1)
                    .checked_mul(512)
                    .ok_or_else(|| capacity("validation_research_use_workspace"))?;
                space(&[fixed, map_bytes])?;
                observations.insert(r.key.clone(), source);
            }
        }
    }
    if ordinal != evidence.range.end {
        return Err(conflict("validation_research_use_range").into());
    }
    value.observations = observations
        .into_iter()
        .map(|(key, scope_source)| ValidationUsedObservation { key, scope_source })
        .collect();
    // Identity is the original use, independent of the caller's current Test subset or budgets.
    value.evidence_hash = content_hash(&(
        VERSION,
        evidence.job_id,
        evidence.phase,
        stage,
        evidence.unit,
        evidence.generation,
        evidence.at,
        evidence.sealed_at,
        evidence.body_hash,
        evidence.range.start,
        evidence.range.end,
    ))?;
    let bytes = size(&value, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[held, bytes, bytes, bytes])?;
    check()?;
    Ok(value)
}

struct Collector<'a> {
    result: ValidationResearchUses<'a>,
    held: usize,
    encoded: usize,
}
impl Collector<'_> {
    fn add(
        &mut self,
        evidence: Evidence<'_>,
        rows: &[ValidationResearchInputObservation],
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        let rows = rows
            .get(evidence.range.clone())
            .ok_or_else(|| conflict("validation_research_use_range"))?;
        for stage in PURPOSES {
            if self.result.uses.len() >= ValidationRules::baseline().maximum_total_samples {
                return Err(capacity("validation_research_use_count").into());
            }
            let held = space(&[self.held, self.encoded, self.encoded, self.encoded])?;
            let value = collect(
                &evidence,
                stage,
                rows.iter().map(row),
                held,
                &mut self.result.visits,
                check,
            )?;
            let bytes = size(&value, ValidationRules::baseline().maximum_frozen_bytes)?;
            self.encoded = space(&[self.encoded, bytes, 1])?;
            space(&[self.held, self.encoded, self.encoded, self.encoded])?;
            self.result.uses.push(value);
        }
        Ok(())
    }
}

/// `reserved_bytes` excludes this borrowed research history; include other live source sections.
/// `previous_visits` must carry the full caller prefix, including any later comparison scan.
pub fn prepare_validation_research_uses<'a>(
    original: &'a ValidationResearchInputHistory,
    reserved_bytes: usize,
    previous_visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationResearchUses<'a>> {
    check()?;
    if previous_visits < original.reference_visits() {
        return Err(conflict("validation_research_use_prefix").into());
    }
    let mut visits = previous_visits;
    tick(&mut visits, 0, check)?;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let held = space(&[reserved_bytes, size(original, maximum)?, 65536])?;
    let result = ValidationResearchUses {
        version: VERSION,
        protocol_id: original.protocol_id,
        protocol_hash: original.protocol_hash.clone(),
        inventory_hash: original.inventory_hash.clone(),
        original_history_hash: original.content_hash().into(),
        snapshot_revision: original.snapshot_revision(),
        snapshot_read_at: original.snapshot_read_at(),
        source_count: original.sources().len(),
        uses: vec![],
        content_hash: "0".repeat(64),
        original,
        retained: 0,
        visits,
    };
    let mut out = Collector {
        encoded: size(&result, maximum)?,
        result,
        held,
    };
    if original.sources().len() != original.publications().len() {
        return Err(conflict("validation_research_use_sources").into());
    }
    for (source_index, (source, published)) in original
        .sources()
        .iter()
        .zip(original.publications())
        .enumerate()
    {
        tick(&mut out.result.visits, 1, check)?;
        let view = published.view();
        if source.job_id() != view.context.job_id
            || source.rows().len() != view.counts.registered
            || view.context.read_as_of != original.snapshot_read_at()
            || published.receipts().len() != view.batches.len() + usize::from(view.result.is_some())
        {
            return Err(conflict("validation_research_use_source").into());
        }
        out.add(
            Evidence {
                source_index,
                job_id: source.job_id(),
                phase: ValidationResearchUsePhase::FrozenLabels,
                unit: None,
                generation: None,
                at: view.context.registered_at,
                sealed_at: None,
                body_hash: &view.context.preparation_hash,
                range: 0..source.rows().len(),
            },
            source.rows(),
            check,
        )?;
        for (batch, receipt) in view.batches.iter().zip(published.receipts()) {
            let end = batch
                .plan
                .first_sample
                .checked_add(batch.plan.samples)
                .ok_or_else(|| conflict("validation_research_use_range"))?;
            out.add(
                Evidence {
                    source_index,
                    job_id: source.job_id(),
                    phase: ValidationResearchUsePhase::SampleBatch,
                    unit: Some(receipt.ordinal),
                    generation: Some(receipt.generation),
                    at: receipt.committed_at,
                    sealed_at: receipt.sealed_at,
                    body_hash: &receipt.body_hash,
                    range: batch.plan.first_sample..end,
                },
                source.rows(),
                check,
            )?;
        }
        if view.result.is_some() {
            let receipt = published
                .receipts()
                .last()
                .ok_or_else(|| conflict("validation_research_use_result"))?;
            out.add(
                Evidence {
                    source_index,
                    job_id: source.job_id(),
                    phase: ValidationResearchUsePhase::Summary,
                    unit: Some(receipt.ordinal),
                    generation: Some(receipt.generation),
                    at: receipt.committed_at,
                    sealed_at: receipt.sealed_at,
                    body_hash: &receipt.body_hash,
                    range: 0..source.rows().len(),
                },
                source.rows(),
                check,
            )?;
        }
    }
    let bytes = size(&out.result, maximum)?;
    out.result.retained = space(&[held, bytes, bytes, bytes])?;
    out.result.content_hash = content_hash(&out.result)?;
    check()?;
    Ok(out.result)
}

#[cfg(test)]
#[path = "validation_research_uses_tests.rs"]
mod tests;
