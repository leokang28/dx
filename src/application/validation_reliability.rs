//! Test-only companion of the original complete probability scan, with independent full support.
use super::{
    error::Result,
    validation_cohorts::{ValidationEvaluationPurpose as Purpose, ValidationSideCounts},
    validation_probability::{
        Check, ValidationProbabilityCoverage, ValidationProbabilityEvaluationRow,
        ValidationProbabilitySideEvaluation, ValidationPurposeProbability,
    },
};
use crate::domain::{
    comparison_trigger::ComparisonOutcomeEventState,
    state_inputs::conflict,
    validation_probability::ValidationProbabilityMetrics,
    validation_reliability::{ValidationReliabilityAccumulator, ValidationReliabilityMetrics},
    validation_rules::ValidationRules,
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
pub struct ValidationTestReliability {
    /// All non-Test original rows, never pooled into Test metrics.
    pub excluded_purposes: BTreeMap<Purpose, usize>,
    pub candidate: ValidationReliabilityMetrics,
    pub baseline: ValidationReliabilityMetrics,
}

#[derive(Clone)]
pub(super) struct TestReliabilityState {
    excluded: BTreeMap<Purpose, usize>,
    candidate: ValidationReliabilityAccumulator,
    baseline: ValidationReliabilityAccumulator,
}
impl TestReliabilityState {
    pub fn new(event_defined: bool, rules: &ValidationRules) -> Result<Self> {
        let candidate = ValidationReliabilityAccumulator::new(event_defined, rules)?;
        Ok(Self {
            excluded: Purpose::ALL
                .into_iter()
                .filter(|p| *p != Purpose::TestEvaluation)
                .map(|p| (p, 0))
                .collect(),
            baseline: candidate.clone(),
            candidate,
        })
    }
    /// Called inside the existing staged page; both sides commit together at the original boundary.
    pub fn observe(
        &mut self,
        row: &ValidationProbabilityEvaluationRow,
        probabilities: [Option<&str>; 2],
        check: Check<'_>,
    ) -> Result<()> {
        if row.purpose != Purpose::TestEvaluation {
            *self
                .excluded
                .get_mut(&row.purpose)
                .expect("non-Test purpose") += 1;
            return Ok(());
        }
        for (acc, side, probability) in [
            (&mut self.candidate, &row.candidate, probabilities[0]),
            (&mut self.baseline, &row.baseline, probabilities[1]),
        ] {
            observe_side(acc, side, row.ordinal, probability, check)?;
        }
        Ok(())
    }
    pub fn finish(
        &self,
        purposes: &BTreeMap<Purpose, ValidationPurposeProbability>,
    ) -> Result<ValidationTestReliability> {
        let result = ValidationTestReliability {
            excluded_purposes: self.excluded.clone(),
            candidate: self.candidate.finish()?,
            baseline: self.baseline.finish()?,
        };
        let test = purposes
            .get(&Purpose::TestEvaluation)
            .ok_or_else(|| conflict("validation_reliability_test_purpose"))?;
        if self
            .excluded
            .iter()
            .any(|(p, n)| purposes.get(p).is_none_or(|v| v.counts.registered != *n))
        {
            return Err(conflict("validation_reliability_excluded_purposes").into());
        }
        for (reliability, coverage, numeric, original) in [
            (
                &result.candidate,
                &test.candidate_coverage,
                &test.candidate_original,
                &test.counts.candidate,
            ),
            (
                &result.baseline,
                &test.baseline_coverage,
                &test.baseline_original,
                &test.counts.baseline,
            ),
        ] {
            verify_side(
                test.counts.registered,
                reliability,
                coverage,
                numeric,
                original,
            )?;
        }
        Ok(result)
    }
}

pub(super) fn observe_side(
    acc: &mut ValidationReliabilityAccumulator,
    side: &ValidationProbabilitySideEvaluation,
    ordinal: usize,
    probability: Option<&str>,
    check: Check<'_>,
) -> Result<()> {
    let positive = match side.original_event.state {
        ComparisonOutcomeEventState::Positive => Some(true),
        ComparisonOutcomeEventState::Negative => Some(false),
        _ => None,
    };
    if side.original_event_eligible != side.evaluation.is_some()
        || side
            .evaluation
            .as_ref()
            .is_some_and(|e| e.probability.as_deref() != probability || e.positive != positive)
    {
        return Err(conflict("validation_reliability_scoring_input").into());
    }
    acc.observe(
        ordinal,
        probability,
        positive,
        side.original_event_eligible,
        check,
    )?;
    Ok(())
}

pub(super) fn verify_side(
    registered: usize,
    reliability: &ValidationReliabilityMetrics,
    coverage: &ValidationProbabilityCoverage,
    numeric: &ValidationProbabilityMetrics,
    original: &ValidationSideCounts,
) -> Result<()> {
    let c = &reliability.counts;
    if c.registered != registered
        || c.eligible_samples != numeric.counts.eligible_samples
        || reliability.bins.iter().map(|b| b.positive).sum::<usize>()
            != numeric.counts.eligible_positive
        || c.eligible_events != original.eligible_events
        || reliability.event_defined != numeric.event_defined
        || (reliability.event_defined
            && (c.probabilities != coverage.probabilities
                || c.missing_probabilities != coverage.missing_probabilities
                || c.eligible_missing_probabilities != coverage.eligible_missing_probabilities))
    {
        return Err(conflict("validation_reliability_test_denominator").into());
    }
    Ok(())
}
