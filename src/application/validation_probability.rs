//! Qualified probability scoring with the full original ledger and explicit paired coverage.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_cohorts::{
        ValidationComponentObservation, ValidationEvaluationPurpose, ValidationPairCounts,
        ValidationPairObservation, ValidationSideCounts, model_set_hash,
    },
    validation_evaluation_pages::{extend_evaluation_chain, initial_evaluation_chain},
    validation_mapping::ValidationCalibratedRow,
    validation_reliability::{TestReliabilityState, ValidationTestReliability},
    validation_row::ValidationEvaluationRow,
};
use crate::domain::{
    comparison_cohorts::ComparisonModelCohort,
    comparison_trigger::{
        ComparisonOutcomeEvent, ComparisonOutcomeEventState, ComparisonTriggerPolicy,
    },
    research_request::ResearchTrack,
    state_inputs::conflict,
    validation_probability::{
        ValidationProbabilityAccumulator, ValidationProbabilityMetrics, ValidationProbabilityRow,
    },
    validation_ranking::validation_ranking_direction,
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;

pub(super) const VERSION: &str = "m4-validation-probability-population-v1";
pub(super) const SCRATCH: usize = 128 * 1024;
pub(super) type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
type Purpose = ValidationEvaluationPurpose;
type Pair = (ValidationComponent, ValidationComponent);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationProbabilityCoverage {
    /// All original rows, including excluded and unknown-label rows.
    pub probabilities: usize,
    pub missing_probabilities: usize,
    /// Original event-eligible rows only; these are the numeric accumulator's input population.
    pub eligible_probabilities: usize,
    pub eligible_missing_probabilities: usize,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationProbabilityPairedCoverage {
    pub original_events: usize,
    pub both_probabilities: usize,
    pub candidate_missing: usize,
    pub baseline_missing: usize,
    pub both_missing: usize,
}
#[derive(Debug, Serialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum ValidationPairedProbabilityMetrics {
    Common {
        coverage: ValidationProbabilityPairedCoverage,
        candidate: Box<ValidationProbabilityMetrics>,
        baseline: Box<ValidationProbabilityMetrics>,
    },
    DetectorNotApplicable,
}
#[derive(Debug, Serialize)]
pub struct ValidationPurposeProbability {
    pub counts: ValidationPairCounts,
    pub candidate_coverage: ValidationProbabilityCoverage,
    pub baseline_coverage: ValidationProbabilityCoverage,
    pub candidate_original: ValidationProbabilityMetrics,
    pub baseline_original: ValidationProbabilityMetrics,
    pub paired: ValidationPairedProbabilityMetrics,
}

#[derive(Debug, Serialize)]
pub struct ValidationProbabilitySideEvaluation {
    pub original_cohort: ComparisonModelCohort,
    pub original_event: ComparisonOutcomeEvent,
    pub original_event_eligible: bool,
    /// None means the original rules exclude this row, not an invented unknown label.
    pub evaluation: Option<ValidationProbabilityRow>,
}
#[derive(Debug, Serialize)]
pub struct ValidationProbabilityEvaluationRow {
    pub ordinal: usize,
    pub sample_id: String,
    pub original_row_hash: String,
    pub purpose: Purpose,
    pub candidate: ValidationProbabilitySideEvaluation,
    pub baseline: ValidationProbabilitySideEvaluation,
    pub common_scored: bool,
}

#[derive(Clone)]
struct PurposeState {
    counts: ValidationPairCounts,
    candidate_coverage: ValidationProbabilityCoverage,
    baseline_coverage: ValidationProbabilityCoverage,
    candidate: ValidationProbabilityAccumulator,
    baseline: ValidationProbabilityAccumulator,
    paired: Option<(
        ValidationProbabilityPairedCoverage,
        ValidationProbabilityAccumulator,
        ValidationProbabilityAccumulator,
    )>,
}
impl PurposeState {
    fn new(acc: &ValidationProbabilityAccumulator, common: bool) -> Self {
        Self {
            counts: ValidationPairCounts::default(),
            candidate_coverage: ValidationProbabilityCoverage::default(),
            baseline_coverage: ValidationProbabilityCoverage::default(),
            candidate: acc.clone(),
            baseline: acc.clone(),
            paired: common.then(|| {
                (
                    ValidationProbabilityPairedCoverage::default(),
                    acc.clone(),
                    acc.clone(),
                )
            }),
        }
    }
    fn observe(
        &mut self,
        pair: &ValidationPairObservation<'_>,
        mapped: [&ValidationCalibratedRow<'_>; 2],
        check: Check<'_>,
    ) -> Result<ValidationProbabilityEvaluationRow> {
        self.counts.observe(pair);
        let candidate = observe_side(
            &mut self.candidate,
            &mut self.candidate_coverage,
            pair.candidate(),
            mapped[0],
            check,
        )?;
        let baseline = observe_side(
            &mut self.baseline,
            &mut self.baseline_coverage,
            pair.baseline(),
            mapped[1],
            check,
        )?;
        let mut common_scored = false;
        if pair.common_event_eligible() {
            let (coverage, a, b) = self
                .paired
                .as_mut()
                .ok_or_else(|| conflict("validation_probability_pair_scope"))?;
            coverage.original_events += 1;
            match (mapped[0].probability(), mapped[1].probability()) {
                (Some(pa), Some(pb)) => {
                    let ya = positive(pair.candidate())?;
                    let yb = positive(pair.baseline())?;
                    if ya != yb {
                        return Err(conflict("validation_probability_pair_event").into());
                    }
                    let ordinal = pair.candidate().original().original().ordinal;
                    a.observe(ordinal, Some(pa), Some(ya), check)?;
                    b.observe(ordinal, Some(pb), Some(yb), check)?;
                    coverage.both_probabilities += 1;
                    common_scored = true;
                }
                (None, Some(_)) => coverage.candidate_missing += 1,
                (Some(_), None) => coverage.baseline_missing += 1,
                (None, None) => coverage.both_missing += 1,
            }
        }
        let original = pair.candidate().original();
        Ok(ValidationProbabilityEvaluationRow {
            ordinal: original.original().ordinal,
            sample_id: original.original().sample_id.clone(),
            original_row_hash: original.content_hash().into(),
            purpose: pair.purpose(),
            candidate,
            baseline,
            common_scored,
        })
    }
    fn finish(&self) -> Result<ValidationPurposeProbability> {
        let candidate = self.candidate.finish();
        let baseline = self.baseline.finish();
        for (counts, coverage, numeric) in [
            (&self.counts.candidate, &self.candidate_coverage, &candidate),
            (&self.counts.baseline, &self.baseline_coverage, &baseline),
        ] {
            verify_side(counts, coverage, numeric)?;
        }
        let paired = match &self.paired {
            None => ValidationPairedProbabilityMetrics::DetectorNotApplicable,
            Some((coverage, a, b)) => {
                let a = a.finish();
                let b = b.finish();
                if coverage.original_events != self.counts.common_paired_events
                    || coverage.both_probabilities
                        + coverage.candidate_missing
                        + coverage.baseline_missing
                        + coverage.both_missing
                        != coverage.original_events
                    || [&a, &b].iter().any(|m| {
                        m.counts.registered_samples != coverage.both_probabilities
                            || m.counts.eligible_samples != coverage.both_probabilities
                    })
                {
                    return Err(conflict("validation_probability_pair_denominator").into());
                }
                ValidationPairedProbabilityMetrics::Common {
                    coverage: coverage.clone(),
                    candidate: Box::new(a),
                    baseline: Box::new(b),
                }
            }
        };
        Ok(ValidationPurposeProbability {
            counts: self.counts.clone(),
            candidate_coverage: self.candidate_coverage.clone(),
            baseline_coverage: self.baseline_coverage.clone(),
            candidate_original: candidate,
            baseline_original: baseline,
            paired,
        })
    }
}
fn positive(row: &ValidationComponentObservation<'_>) -> Result<bool> {
    match row.component().model().outcome().state {
        ComparisonOutcomeEventState::Positive => Ok(true),
        ComparisonOutcomeEventState::Negative => Ok(false),
        _ => Err(conflict("validation_probability_original_event").into()),
    }
}
pub(super) fn verify_side(
    counts: &ValidationSideCounts,
    coverage: &ValidationProbabilityCoverage,
    numeric: &ValidationProbabilityMetrics,
) -> Result<()> {
    if coverage.probabilities + coverage.missing_probabilities != counts.registered
        || coverage.eligible_probabilities + coverage.eligible_missing_probabilities
            != counts.eligible_events
        || numeric.counts.registered_samples != counts.eligible_events
        || numeric.counts.eligible_samples != coverage.eligible_probabilities
        || numeric.counts.missing_probabilities != coverage.eligible_missing_probabilities
    {
        return Err(conflict("validation_probability_side_denominator").into());
    }
    Ok(())
}
pub(super) fn observe_side(
    acc: &mut ValidationProbabilityAccumulator,
    coverage: &mut ValidationProbabilityCoverage,
    row: &ValidationComponentObservation<'_>,
    mapped: &ValidationCalibratedRow<'_>,
    check: Check<'_>,
) -> Result<ValidationProbabilitySideEvaluation> {
    let probability = mapped.probability();
    coverage.probabilities += usize::from(probability.is_some());
    coverage.missing_probabilities += usize::from(probability.is_none());
    let eligible = row.event_eligible();
    let evaluation = if eligible {
        coverage.eligible_probabilities += usize::from(probability.is_some());
        coverage.eligible_missing_probabilities += usize::from(probability.is_none());
        Some(acc.observe(
            row.original().original().ordinal,
            probability,
            Some(positive(row)?),
            check,
        )?)
    } else {
        None
    };
    Ok(ValidationProbabilitySideEvaluation {
        original_cohort: row.component().model().cohort().clone(),
        original_event: row.component().model().outcome().clone(),
        original_event_eligible: eligible,
        evaluation,
    })
}

/// Only small fixed counters/accumulators are cloned for an atomic page; no historical rows.
#[derive(Clone)]
pub(super) struct ProbabilityState {
    policy: ComparisonTriggerPolicy,
    track: ResearchTrack,
    pair: Pair,
    expected: usize,
    pub accepted: usize,
    pub pages: usize,
    pub chain: String,
    last_sample: Option<String>,
    model_set: Option<String>,
    purposes: BTreeMap<Purpose, PurposeState>,
    reliability: TestReliabilityState,
    rules: ValidationRules,
}
impl ProbabilityState {
    pub fn new(
        source: &str,
        policy: ComparisonTriggerPolicy,
        track: ResearchTrack,
        pair: Pair,
        expected: usize,
        rules: &ValidationRules,
        check: Check<'_>,
    ) -> Result<Self> {
        rules.validate()?;
        if expected > rules.maximum_samples || pair.0 == pair.1 {
            return Err(conflict("validation_probability_population").into());
        }
        let acc = ValidationProbabilityAccumulator::new(
            validation_ranking_direction(&policy).is_some(),
            rules,
            check,
        )?;
        let purposes = Purpose::ALL
            .into_iter()
            .map(|p| (p, PurposeState::new(&acc, track == ResearchTrack::Common)))
            .collect();
        Ok(Self {
            reliability: TestReliabilityState::new(
                validation_ranking_direction(&policy).is_some(),
                rules,
            )?,
            policy,
            track,
            pair,
            expected,
            accepted: 0,
            pages: 0,
            chain: initial_evaluation_chain(source)?,
            last_sample: None,
            model_set: None,
            purposes,
            rules: rules.clone(),
        })
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        budget(
            self.rules.maximum_frozen_bytes,
            &[
                SCRATCH,
                // Fixed ten bins on each side and four non-Test counters, including staged clones.
                std::mem::size_of::<TestReliabilityState>() + 4096,
                2 * size(&self.policy, self.rules.maximum_frozen_bytes)?,
            ],
        )
    }
    pub fn prepare(
        &self,
        rows: &[ValidationEvaluationRow],
        mapped: [&[ValidationCalibratedRow<'_>]; 2],
        page_hash: &str,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<(Self, Vec<ValidationProbabilityEvaluationRow>)> {
        check()?;
        if rows.is_empty()
            || rows.len() != (self.expected - self.accepted).min(self.rules.batch_size)
            || mapped.iter().any(|m| m.len() != rows.len())
        {
            return Err(conflict("validation_probability_original_page").into());
        }
        let maximum = self.rules.maximum_frozen_bytes;
        let held = budget(
            maximum,
            &[
                reserved,
                2 * self.retained_bytes()?,
                size(&rows, maximum)?,
                size(&mapped, maximum)?,
                rows.len() * std::mem::size_of::<ValidationProbabilityEvaluationRow>(),
            ],
        )?;
        let mut staged = self.clone();
        let mut outputs = Vec::with_capacity(rows.len());
        let mut bytes = 4096;
        for (index, row) in rows.iter().enumerate() {
            check()?;
            let original = row.original();
            let model = model_set_hash(row)?;
            if original.ordinal != self.accepted + index
                || staged
                    .last_sample
                    .as_deref()
                    .is_some_and(|last| last >= original.sample_id.as_str())
                || row.selection().track != self.track
                || row.policy() != &self.policy
                || staged.model_set.as_ref().is_some_and(|m| m != &model)
                || [
                    (mapped[0][index].component(), self.pair.0),
                    (mapped[1][index].component(), self.pair.1),
                ]
                .iter()
                .any(|(a, b)| a != b)
                || mapped
                    .iter()
                    .any(|m| m[index].original().content_hash() != row.content_hash())
            {
                return Err(conflict("validation_probability_original_binding").into());
            }
            let temporary = size(row, maximum)?;
            budget(maximum, &[held, bytes, temporary, temporary, SCRATCH])?;
            let pair = ValidationPairObservation::new(row, self.pair.0, self.pair.1)?;
            let result = staged
                .purposes
                .get_mut(&pair.purpose())
                .expect("all purposes")
                .observe(&pair, [&mapped[0][index], &mapped[1][index]], check)?;
            staged.reliability.observe(
                &result,
                [
                    mapped[0][index].probability(),
                    mapped[1][index].probability(),
                ],
                check,
            )?;
            bytes = budget(maximum, &[bytes, size(&result, maximum)?, 1])?;
            budget(maximum, &[held, bytes, bytes, SCRATCH])?;
            outputs.push(result);
            staged.last_sample = Some(original.sample_id.clone());
            staged.model_set = Some(model);
        }
        staged.accepted += rows.len();
        staged.pages += 1;
        staged.chain = extend_evaluation_chain(&self.chain, page_hash)?;
        check()?;
        Ok((staged, outputs))
    }
    pub fn finish(
        &self,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<BTreeMap<Purpose, ValidationPurposeProbability>> {
        check()?;
        if self.accepted != self.expected {
            return Err(conflict("validation_probability_incomplete_population").into());
        }
        budget(
            self.rules.maximum_frozen_bytes,
            &[reserved, self.retained_bytes()?, SCRATCH, SCRATCH],
        )?;
        let result = self
            .purposes
            .iter()
            .map(|(p, s)| {
                check()?;
                Ok((*p, s.finish()?))
            })
            .collect::<Result<BTreeMap<_, _>>>()?;
        if result.values().map(|p| p.counts.registered).sum::<usize>() != self.expected {
            return Err(conflict("validation_probability_complete_denominator").into());
        }
        check()?;
        Ok(result)
    }
    pub fn test_reliability(
        &self,
        purposes: &BTreeMap<Purpose, ValidationPurposeProbability>,
    ) -> Result<ValidationTestReliability> {
        self.reliability.finish(purposes)
    }
    #[cfg(test)]
    pub fn fingerprint(&self) -> Result<String> {
        let purposes = self
            .purposes
            .iter()
            .map(|(p, s)| Ok((*p, s.finish()?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        Ok(crate::domain::policy::content_hash(&(
            VERSION,
            self.accepted,
            self.pages,
            &self.chain,
            &self.last_sample,
            &self.model_set,
            &purposes,
            &self.reliability.finish(&purposes)?,
        ))?)
    }
}

#[cfg(test)]
#[path = "validation_probability_tests.rs"]
pub(crate) mod tests;
