//! Original-scope selection and bounded batch denominators, without statistical qualification.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_row::{ValidationEvaluationComponent, ValidationEvaluationRow},
};
use crate::domain::{
    comparison_trigger::{ComparisonTriggerPrediction, ComparisonTriggerState},
    error::DomainError,
    policy::content_hash,
    research_labels::ResearchLabelValue,
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
    state_inputs::conflict,
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;

pub const VALIDATION_COHORT_VERSION: &str = "m4-validation-cohort-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationEvaluationPurpose {
    TrainDiagnostic,
    TuneDiagnostic,
    CalibrationFit,
    TestEvaluation,
    OutsideRegisteredIntervals,
}
impl ValidationEvaluationPurpose {
    pub const ALL: [Self; 5] = [
        Self::TrainDiagnostic,
        Self::TuneDiagnostic,
        Self::CalibrationFit,
        Self::TestEvaluation,
        Self::OutsideRegisteredIntervals,
    ];
    pub(super) fn from_stage(stage: Option<ResearchStage>) -> Self {
        match stage {
            Some(ResearchStage::Train) => Self::TrainDiagnostic,
            Some(ResearchStage::Tune) => Self::TuneDiagnostic,
            Some(ResearchStage::Calibration) => Self::CalibrationFit,
            Some(ResearchStage::Test) => Self::TestEvaluation,
            None => Self::OutsideRegisteredIntervals,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationEvaluationScope {
    CommonCohort,
    DetectorConditional,
}
impl From<ResearchTrack> for ValidationEvaluationScope {
    fn from(track: ResearchTrack) -> Self {
        match track {
            ResearchTrack::Common => Self::CommonCohort,
            ResearchTrack::Detector => Self::DetectorConditional,
        }
    }
}

/// Borrows the complete original facts. A usable raw score is not a calibrated probability.
#[derive(Debug)]
pub struct ValidationComponentObservation<'a> {
    row: &'a ValidationEvaluationRow,
    component: ValidationEvaluationComponent<'a>,
}
impl<'a> ValidationComponentObservation<'a> {
    pub fn new(row: &'a ValidationEvaluationRow, component: ValidationComponent) -> Self {
        Self {
            row,
            component: row.component(component),
        }
    }
    pub fn original(&self) -> &ValidationEvaluationRow {
        self.row
    }
    pub fn component(&self) -> &ValidationEvaluationComponent<'a> {
        &self.component
    }
    pub fn purpose(&self) -> ValidationEvaluationPurpose {
        ValidationEvaluationPurpose::from_stage(self.row.original().isolation.stage)
    }
    pub fn scope(&self) -> ValidationEvaluationScope {
        self.row.selection().track.into()
    }
    /// Every Train observation has this use, including unavailable/outside-population predictions.
    pub fn in_sample(&self) -> bool {
        self.purpose() == ValidationEvaluationPurpose::TrainDiagnostic
    }
    pub fn response(&self) -> Option<&ResearchLabelValue> {
        self.row
            .original()
            .outcome
            .label
            .as_ref()
            .and_then(|l| l.value.as_ref())
    }
    pub fn prediction_available(&self) -> bool {
        self.component.score().score.is_some()
    }
    pub fn label_eligible(&self) -> bool {
        self.component.model().cohort().label_use_eligible
    }
    /// Includes legal non-triggered predictions; independent of a continuous event definition.
    pub fn response_eligible(&self) -> bool {
        self.label_eligible() && self.prediction_available()
    }
    pub fn event_eligible(&self) -> bool {
        self.response_eligible() && self.component.model().outcome().evaluation_eligible
    }
    /// Original Test membership only; exposure, fold independence and release gates remain separate.
    pub fn test_response_eligible(&self) -> bool {
        self.purpose() == ValidationEvaluationPurpose::TestEvaluation && self.response_eligible()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationPairPredictionGap {
    NeitherMissing,
    CandidateMissing,
    BaselineMissing,
    BothMissing,
}

/// Both sides always refer to the same immutable original observation.
#[derive(Debug)]
pub struct ValidationPairObservation<'a> {
    candidate: ValidationComponentObservation<'a>,
    baseline: ValidationComponentObservation<'a>,
}
impl<'a> ValidationPairObservation<'a> {
    pub fn new(
        row: &'a ValidationEvaluationRow,
        candidate: ValidationComponent,
        baseline: ValidationComponent,
    ) -> Result<Self> {
        if candidate == baseline {
            return Err(DomainError::invalid(
                "validation_pair_components",
                "distinct candidate and baseline components required",
            )
            .into());
        }
        Ok(Self {
            candidate: ValidationComponentObservation::new(row, candidate),
            baseline: ValidationComponentObservation::new(row, baseline),
        })
    }
    pub fn candidate(&self) -> &ValidationComponentObservation<'a> {
        &self.candidate
    }
    pub fn baseline(&self) -> &ValidationComponentObservation<'a> {
        &self.baseline
    }
    pub fn scope(&self) -> ValidationEvaluationScope {
        self.candidate.scope()
    }
    pub fn purpose(&self) -> ValidationEvaluationPurpose {
        self.candidate.purpose()
    }
    pub fn prediction_gap(&self) -> ValidationPairPredictionGap {
        match (
            self.candidate.prediction_available(),
            self.baseline.prediction_available(),
        ) {
            (true, true) => ValidationPairPredictionGap::NeitherMissing,
            (false, true) => ValidationPairPredictionGap::CandidateMissing,
            (true, false) => ValidationPairPredictionGap::BaselineMissing,
            (false, false) => ValidationPairPredictionGap::BothMissing,
        }
    }
    pub fn common_response_eligible(&self) -> bool {
        self.scope() == ValidationEvaluationScope::CommonCohort
            && self.candidate.response_eligible()
            && self.baseline.response_eligible()
    }
    pub fn common_event_eligible(&self) -> bool {
        self.scope() == ValidationEvaluationScope::CommonCohort
            && self.candidate.event_eligible()
            && self.baseline.event_eligible()
    }
    pub fn common_test_response_eligible(&self) -> bool {
        self.purpose() == ValidationEvaluationPurpose::TestEvaluation
            && self.common_response_eligible()
    }
}

/// Orthogonal counts: unknown labels and missing predictions may overlap.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationSideCounts {
    pub registered: usize,
    pub population: usize,
    pub population_known_labels: usize,
    pub population_unknown_labels: usize,
    pub known_labels: usize,
    pub unknown_labels: usize,
    pub prediction_inputs: usize,
    pub eligible_labels: usize,
    pub predictions: usize,
    pub missing_predictions: usize,
    pub eligible_labels_without_prediction: usize,
    pub eligible_responses: usize,
    pub eligible_events: usize,
    pub triggered: usize,
    pub not_triggered: usize,
    pub unknown_trigger: usize,
    pub eligible_triggered_responses: usize,
    pub eligible_nontriggered_responses: usize,
}
impl ValidationSideCounts {
    pub(super) fn observe(&mut self, row: &ValidationComponentObservation<'_>) {
        self.observe_state(row, row.component().score().state);
    }
    pub(super) fn observe_state(
        &mut self,
        row: &ValidationComponentObservation<'_>,
        state: ComparisonTriggerState,
    ) {
        // The caller bounds the batch or complete source before advancing these counts.
        let known = row.response().is_some();
        let population = row.original().original().population_member;
        let predicted = row.prediction_available();
        self.registered += 1;
        self.population += usize::from(population);
        self.population_known_labels += usize::from(population && known);
        self.population_unknown_labels += usize::from(population && !known);
        self.known_labels += usize::from(known);
        self.unknown_labels += usize::from(!known);
        self.prediction_inputs +=
            usize::from(row.component().model().cohort().prediction_input_eligible);
        self.eligible_labels += usize::from(row.label_eligible());
        self.predictions += usize::from(predicted);
        self.missing_predictions += usize::from(!predicted);
        self.eligible_labels_without_prediction += usize::from(row.label_eligible() && !predicted);
        self.eligible_responses += usize::from(row.response_eligible());
        self.eligible_events += usize::from(row.event_eligible());
        match state {
            ComparisonTriggerState::Triggered => {
                self.triggered += 1;
                self.eligible_triggered_responses += usize::from(row.response_eligible());
            }
            ComparisonTriggerState::NotTriggered => {
                self.not_triggered += 1;
                self.eligible_nontriggered_responses += usize::from(row.response_eligible());
            }
            ComparisonTriggerState::Unknown => self.unknown_trigger += 1,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationPairCounts {
    pub registered: usize,
    pub candidate: ValidationSideCounts,
    pub baseline: ValidationSideCounts,
    pub both_predictions: usize,
    pub candidate_missing: usize,
    pub baseline_missing: usize,
    pub both_missing: usize,
    /// Overlap diagnostics also remain visible on Detector; they are not Common counts.
    pub both_prediction_inputs: usize,
    pub both_eligible_labels: usize,
    pub common_paired_responses: usize,
    pub common_paired_events: usize,
}
impl ValidationPairCounts {
    // Caller bounds the complete original population before observing a row.
    pub(super) fn observe(&mut self, row: &ValidationPairObservation<'_>) {
        self.observe_states(
            row,
            row.candidate().component().score().state,
            row.baseline().component().score().state,
        );
    }
    pub(super) fn observe_states(
        &mut self,
        row: &ValidationPairObservation<'_>,
        candidate: ComparisonTriggerState,
        baseline: ComparisonTriggerState,
    ) {
        self.registered += 1;
        self.candidate.observe_state(row.candidate(), candidate);
        self.baseline.observe_state(row.baseline(), baseline);
        match row.prediction_gap() {
            ValidationPairPredictionGap::NeitherMissing => self.both_predictions += 1,
            ValidationPairPredictionGap::CandidateMissing => self.candidate_missing += 1,
            ValidationPairPredictionGap::BaselineMissing => self.baseline_missing += 1,
            ValidationPairPredictionGap::BothMissing => self.both_missing += 1,
        }
        self.both_prediction_inputs += usize::from(
            row.candidate
                .component()
                .model()
                .cohort()
                .prediction_input_eligible
                && row
                    .baseline
                    .component()
                    .model()
                    .cohort()
                    .prediction_input_eligible,
        );
        self.both_eligible_labels +=
            usize::from(row.candidate.label_eligible() && row.baseline.label_eligible());
        self.common_paired_responses += usize::from(row.common_response_eligible());
        self.common_paired_events += usize::from(row.common_event_eligible());
    }
}

/// Counts exactly the supplied original batch. Complete source/observation binding is separate.
/// ```compile_fail
/// let _: dx::application::validation_cohorts::ValidationPairBatch = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationPairBatch {
    version: String,
    track: ResearchTrack,
    candidate: ValidationComponent,
    baseline: ValidationComponent,
    first_ordinal: Option<usize>,
    registered: usize,
    policy_hash: Option<String>,
    model_set_hash: Option<String>,
    input_hash: String,
    purposes: BTreeMap<ValidationEvaluationPurpose, ValidationPairCounts>,
    content_hash: String,
}
impl ValidationPairBatch {
    pub(super) fn model_set_hash(&self) -> Option<&str> {
        self.model_set_hash.as_deref()
    }
    pub fn track(&self) -> ResearchTrack {
        self.track
    }
    pub fn registered(&self) -> usize {
        self.registered
    }
    pub fn purposes(&self) -> &BTreeMap<ValidationEvaluationPurpose, ValidationPairCounts> {
        &self.purposes
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

pub(super) fn model_set_hash(row: &ValidationEvaluationRow) -> Result<String> {
    let identities: Vec<_> = row
        .model_rows()
        .iter()
        .map(|m| match m.prediction() {
            ComparisonTriggerPrediction::B0 { prediction } => {
                (m.baseline(), "b0", prediction.model_hash.as_str(), None)
            }
            ComparisonTriggerPrediction::Linear {
                prediction,
                tuning_hash,
                ..
            } => (
                m.baseline(),
                "linear",
                prediction.model_hash.as_str(),
                Some(tuning_hash.as_str()),
            ),
            ComparisonTriggerPrediction::PreparationFailure {
                model_hash,
                tuning_hash,
                ..
            } => (
                m.baseline(),
                "preparation_failure",
                model_hash.as_str(),
                Some(tuning_hash.as_str()),
            ),
        })
        .collect();
    Ok(content_hash(&(
        VALIDATION_COHORT_VERSION,
        row.selection().schema_hash.as_str(),
        identities,
    ))?)
}

pub fn summarize_validation_pair_batch(
    rows: &[ValidationEvaluationRow],
    track: ResearchTrack,
    pair: (ValidationComponent, ValidationComponent),
    rules: &ValidationRules,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ValidationPairBatch> {
    check()?;
    rules.validate()?;
    if pair.0 == pair.1 {
        return Err(DomainError::invalid(
            "validation_pair_components",
            "distinct candidate and baseline components required",
        )
        .into());
    }
    if rows.len() > rules.batch_size {
        return Err(DomainError::new(
            "capacity_exceeded",
            "validation_cohort_batch",
            "complete original batch exceeds 128 rows",
        )
        .into());
    }
    // Borrow all original rows; 64KiB bounds five pairs of counters, roots and hash temporaries.
    budget(
        rules.maximum_frozen_bytes,
        &[
            reserved,
            size(&rows, rules.maximum_frozen_bytes)?,
            64 * 1024,
        ],
    )?;
    let mut result = ValidationPairBatch {
        version: VALIDATION_COHORT_VERSION.into(),
        track,
        candidate: pair.0,
        baseline: pair.1,
        first_ordinal: rows.first().map(|r| r.original().ordinal),
        registered: 0,
        policy_hash: rows.first().map(|r| r.policy().content_hash().into()),
        model_set_hash: rows.first().map(model_set_hash).transpose()?,
        input_hash: String::new(),
        purposes: ValidationEvaluationPurpose::ALL
            .into_iter()
            .map(|p| (p, ValidationPairCounts::default()))
            .collect(),
        content_hash: String::new(),
    };
    let mut previous: Option<&ValidationEvaluationRow> = None;
    for row in rows {
        check()?;
        if row.selection().track != track
            || Some(row.policy().content_hash()) != result.policy_hash.as_deref()
            || Some(model_set_hash(row)?.as_str()) != result.model_set_hash.as_deref()
            || previous.is_some_and(|p| {
                p.original().ordinal.checked_add(1) != Some(row.original().ordinal)
                    || p.original().sample_id >= row.original().sample_id
            })
        {
            return Err(conflict("validation_cohort_original_batch").into());
        }
        let observation = ValidationPairObservation::new(row, pair.0, pair.1)?;
        result
            .purposes
            .get_mut(&observation.purpose())
            .expect("all purposes initialized")
            .observe(&observation);
        result.registered += 1;
        previous = Some(row);
    }
    result.input_hash = content_hash(&(
        VALIDATION_COHORT_VERSION,
        rows.iter()
            .map(ValidationEvaluationRow::content_hash)
            .collect::<Vec<_>>(),
    ))?;
    result.content_hash = content_hash(&(VALIDATION_COHORT_VERSION, &result))?;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_cohorts_tests.rs"]
pub(crate) mod tests;
