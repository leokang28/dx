//! Uses proved by actual comparison publications; no first-use or execution authority.
pub use super::validation_comparison_use_rules::ValidationComparisonUseOutcome;
use super::{
    comparison_samples::size,
    comparison_statistics_restoration::ComparisonPublication,
    error::Result,
    history_inputs::capacity,
    validation_comparison_model_history::{
        ValidationCandidateEvidence, ValidationComparisonModelHistory,
        ValidationPriorComparisonModels, ValidationPriorModel, ValidationPublishedModelEvidence,
        ValidationTuningEvidence,
    },
    validation_comparison_use_rules::{self as rules, Plan, Selection},
    validation_observation_scope::ValidationObservationKey,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration_scope::tick,
    validation_research_input_history::space,
    validation_research_uses::ValidationUsedObservation,
};
use crate::domain::{
    policy::content_hash, research_capabilities::ResearchBaseline,
    research_partitions::ResearchStage, state_inputs::conflict,
    validation_holdout::ValidationHoldoutUseKind, validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{collections::BTreeMap, ops::Range};
use uuid::Uuid;
const VERSION: &str = "m4-validation-comparison-uses-v1";
const PURPOSES: [Option<ResearchStage>; 5] = [
    Some(ResearchStage::Train),
    Some(ResearchStage::Tune),
    Some(ResearchStage::Calibration),
    Some(ResearchStage::Test),
    None,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationComparisonUsePhase {
    FrozenLabels,
    Scaling,
    Statistics,
    HistoricalControl,
    CandidatePreparation,
    CandidateFit,
    TuningInputs,
    CandidateScore,
    PredictionBatch,
    Summary,
}
impl ValidationComparisonUsePhase {
    fn kind(self, stage: Option<ResearchStage>) -> ValidationHoldoutUseKind {
        match self {
            Self::FrozenLabels | Self::TuningInputs => ValidationHoldoutUseKind::VisibleLabel,
            Self::CandidateScore => ValidationHoldoutUseKind::ParameterSelection,
            Self::Statistics if stage == Some(ResearchStage::Tune) => {
                ValidationHoldoutUseKind::ParameterSelection
            }
            Self::PredictionBatch | Self::Summary => ValidationHoldoutUseKind::PublishedResult,
            _ => ValidationHoldoutUseKind::ModelFit,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationComparisonUseScope {
    Confirmed,
    NotExecuted,
    Possible,
}

/// Possible is the complete eligible envelope, never a claim that every row was used.
/// All original exclusions, model states, raw labels and diagnostics remain in original().
#[derive(Debug, Serialize)]
pub struct ValidationComparisonUse<'a> {
    source_index: usize,
    job_id: Uuid,
    phase: ValidationComparisonUsePhase,
    baseline: Option<ResearchBaseline>,
    penalty: Option<&'a str>,
    original_stage: Option<ResearchStage>,
    receipt: Option<&'a ComparisonPublication>,
    used_at: DateTime<Utc>,
    body_hash: &'a str,
    evidence_hash: String,
    first_sample: usize,
    scope_samples: usize,
    original_rows: usize,
    label_counts: [usize; 3],
    eligible_rows: usize,
    scope: ValidationComparisonUseScope,
    scope_rows: usize,
    used_rows: Option<usize>,
    overlap_physical_rows: usize,
    observations: Vec<ValidationUsedObservation>,
    outcome: ValidationComparisonUseOutcome<'a>,
}
impl ValidationComparisonUse<'_> {
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn phase(&self) -> ValidationComparisonUsePhase {
        self.phase
    }
    pub fn baseline(&self) -> Option<ResearchBaseline> {
        self.baseline
    }
    pub fn penalty(&self) -> Option<&str> {
        self.penalty
    }
    pub fn original_stage(&self) -> Option<ResearchStage> {
        self.original_stage
    }
    pub fn receipt(&self) -> Option<&ComparisonPublication> {
        self.receipt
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
    pub fn eligible_rows(&self) -> usize {
        self.eligible_rows
    }
    pub fn scope(&self) -> ValidationComparisonUseScope {
        self.scope
    }
    pub fn scope_rows(&self) -> usize {
        self.scope_rows
    }
    pub fn used_rows(&self) -> Option<usize> {
        self.used_rows
    }
    pub fn overlap_physical_rows(&self) -> usize {
        self.overlap_physical_rows
    }
    pub fn observations(&self) -> &[ValidationUsedObservation] {
        &self.observations
    }
    pub fn outcome(&self) -> &ValidationComparisonUseOutcome<'_> {
        &self.outcome
    }
    pub fn kind(&self) -> ValidationHoldoutUseKind {
        if self.scope == ValidationComparisonUseScope::Possible {
            ValidationHoldoutUseKind::UnknownUse
        } else {
            self.phase.kind(self.original_stage)
        }
    }
}

/// Complete actual comparison section, including sources with no published model.
/// ```compile_fail
/// let _: dx::application::validation_comparison_uses::ValidationComparisonUses<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn alter(v: &mut dx::application::validation_comparison_uses::ValidationComparisonUses<'_>) { v.uses().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationComparisonUses<'a> {
    version: &'static str,
    protocol_id: Uuid,
    protocol_hash: &'a str,
    inventory_hash: &'a str,
    original_history_hash: &'a str,
    snapshot_revision: i64,
    snapshot_read_at: DateTime<Utc>,
    source_count: usize,
    uses: Vec<ValidationComparisonUse<'a>>,
    content_hash: String,
    #[serde(skip)]
    original: &'a ValidationComparisonModelHistory,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationComparisonUses<'a> {
    pub fn original(&self) -> &'a ValidationComparisonModelHistory {
        self.original
    }
    pub fn uses(&self) -> &[ValidationComparisonUse<'a>] {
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
struct Evidence<'a> {
    source_index: usize,
    job_id: Uuid,
    phase: ValidationComparisonUsePhase,
    baseline: Option<ResearchBaseline>,
    penalty: Option<&'a str>,
    stage: Option<ResearchStage>,
    receipt: Option<&'a ComparisonPublication>,
    at: DateTime<Utc>,
    body_hash: &'a str,
    range: Range<usize>,
}
impl<'a> Evidence<'a> {
    fn new(
        index: usize,
        source: &'a ValidationPriorComparisonModels,
        phase: ValidationComparisonUsePhase,
        stage: Option<ResearchStage>,
        range: Range<usize>,
    ) -> Self {
        Self {
            source_index: index,
            job_id: source.context().job_id,
            phase,
            baseline: None,
            penalty: None,
            stage,
            receipt: None,
            at: source.context().registered_at,
            body_hash: &source.context().header_hash,
            range,
        }
    }
    fn published(mut self, receipt: &'a ComparisonPublication) -> Self {
        self.receipt = Some(receipt);
        self.at = receipt.receipt_committed_at;
        self.body_hash = &receipt.content_hash;
        self
    }
    fn model(mut self, baseline: ResearchBaseline, penalty: Option<&'a str>) -> Self {
        self.baseline = Some(baseline);
        self.penalty = penalty;
        self
    }
}
struct Collector<'a> {
    output: ValidationComparisonUses<'a>,
    held: usize,
    encoded: usize,
}
impl<'a> Collector<'a> {
    fn add(
        &mut self,
        source: &'a ValidationPriorComparisonModels,
        evidence: Evidence<'a>,
        plan: Plan<'a>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        if self.output.uses.len() >= ValidationRules::baseline().maximum_total_samples {
            return Err(capacity("validation_comparison_use_count").into());
        }
        let rows = source
            .original()
            .rows()
            .get(evidence.range.clone())
            .ok_or_else(|| conflict("validation_comparison_use_range"))?;
        let masks = source
            .label_eligibility()
            .get(evidence.range.clone())
            .ok_or_else(|| conflict("validation_comparison_use_range"))?;
        let held = space(&[self.held, self.encoded, self.encoded, self.encoded])?;
        let output = collect(
            evidence,
            plan,
            rows.iter().zip(masks).map(|(r, &mask)| UseRow {
                ordinal: r.ordinal(),
                stage: r.stage(),
                label: match r.label() {
                    None => 2,
                    Some(l) if l.value.is_some() => 0,
                    Some(_) => 1,
                },
                mask,
                key: r.key(),
                scope_source: r.scope_source(),
            }),
            held,
            &mut self.output.visits,
            check,
        )?;
        let bytes = size(&output, ValidationRules::baseline().maximum_frozen_bytes)?;
        self.encoded = space(&[self.encoded, bytes, 1])?;
        space(&[self.held, self.encoded, self.encoded, self.encoded])?;
        self.output.uses.push(output);
        Ok(())
    }
    fn source(
        &mut self,
        index: usize,
        source: &'a ValidationPriorComparisonModels,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        tick(&mut self.output.visits, 1, check)?;
        let count = source.original().rows().len();
        if count != source.label_eligibility().len()
            || source.context().read_as_of != self.output.snapshot_read_at
        {
            return Err(conflict("validation_comparison_use_source").into());
        }
        let evidence = |phase, stage, range| Evidence::new(index, source, phase, stage, range);
        for stage in PURPOSES {
            self.add(
                source,
                evidence(ValidationComparisonUsePhase::FrozenLabels, stage, 0..count),
                Plan::new(
                    Selection::KnownLabels,
                    ValidationComparisonUseOutcome::Observed,
                ),
                check,
            )?;
        }
        if let Some(training) = source.publications().training() {
            for (&baseline, scale) in training.training().scales() {
                self.add(
                    source,
                    evidence(
                        ValidationComparisonUsePhase::Scaling,
                        Some(ResearchStage::Train),
                        0..count,
                    )
                    .published(training.publication())
                    .model(baseline, None),
                    rules::scaler(scale),
                    check,
                )?;
            }
        }
        for batch in source.publications().statistics() {
            let end = batch
                .first_sample()
                .checked_add(batch.samples())
                .ok_or_else(|| conflict("validation_comparison_use_range"))?;
            for (&baseline, body) in batch.models() {
                for stage in [ResearchStage::Train, ResearchStage::Tune] {
                    self.add(
                        source,
                        evidence(
                            ValidationComparisonUsePhase::Statistics,
                            Some(stage),
                            batch.first_sample()..end,
                        )
                        .published(batch.receipt())
                        .model(baseline, None),
                        rules::statistics(body, stage)?,
                        check,
                    )?;
                }
            }
        }
        self.models(index, source, check)?;
        for batch in source.publications().predictions() {
            let end = batch
                .first_sample()
                .checked_add(batch.samples())
                .ok_or_else(|| conflict("validation_comparison_use_range"))?;
            for stage in PURPOSES {
                self.add(
                    source,
                    evidence(
                        ValidationComparisonUsePhase::PredictionBatch,
                        stage,
                        batch.first_sample()..end,
                    )
                    .published(batch.receipt()),
                    Plan::new(Selection::All, ValidationComparisonUseOutcome::Observed),
                    check,
                )?;
            }
        }
        if let Some(summary) = source.publications().summary() {
            for stage in PURPOSES {
                self.add(
                    source,
                    evidence(ValidationComparisonUsePhase::Summary, stage, 0..count)
                        .published(summary.receipt()),
                    Plan::new(Selection::All, ValidationComparisonUseOutcome::Observed),
                    check,
                )?;
            }
        }
        Ok(())
    }
}

/// Excludes the borrowed comparison history from reserved_bytes; retain all other live
/// sections there, and pass the full cumulative caller visit prefix without resetting it.
pub fn prepare_validation_comparison_uses<'a>(
    original: &'a ValidationComparisonModelHistory,
    reserved_bytes: usize,
    previous_visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationComparisonUses<'a>> {
    check()?;
    if previous_visits < original.reference_visits() {
        return Err(conflict("validation_comparison_use_prefix").into());
    }
    let mut visits = previous_visits;
    tick(&mut visits, 0, check)?;
    let max = ValidationRules::baseline().maximum_frozen_bytes;
    let held = space(&[reserved_bytes, size(original, max)?, 65536])?;
    let output = ValidationComparisonUses {
        version: VERSION,
        protocol_id: original.protocol_id,
        protocol_hash: &original.protocol_hash,
        inventory_hash: &original.inventory_hash,
        original_history_hash: original.content_hash(),
        snapshot_revision: original.snapshot_revision(),
        snapshot_read_at: original.snapshot_read_at(),
        source_count: original.sources().len(),
        uses: vec![],
        content_hash: "0".repeat(64),
        original,
        retained: 0,
        visits,
    };
    let mut collector = Collector {
        encoded: size(&output, max)?,
        output,
        held,
    };
    for (index, source) in original.sources().iter().enumerate() {
        collector.source(index, source, check)?;
    }
    let bytes = size(&collector.output, max)?;
    collector.output.retained = space(&[held, bytes, bytes, bytes])?;
    collector.output.content_hash = content_hash(&collector.output)?;
    check()?;
    Ok(collector.output)
}

#[path = "validation_comparison_use_scope.rs"]
mod scope;
use scope::{UseRow, collect};
#[path = "validation_comparison_use_models.rs"]
mod models;
#[cfg(test)]
#[path = "validation_comparison_uses_tests.rs"]
mod tests;
