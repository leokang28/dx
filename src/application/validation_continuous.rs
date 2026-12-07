//! Original-scope continuous metrics for one bounded batch; no OOS or release qualification.
use super::{
    comparison_summary_preparation::budget,
    error::Result,
    validation_cohorts::{
        ValidationComponentObservation, ValidationEvaluationPurpose, ValidationPairBatch,
        ValidationPairObservation, summarize_validation_pair_batch,
    },
    validation_row::ValidationEvaluationRow,
};
use crate::domain::{
    policy::content_hash,
    research_request::{ResearchTarget, ResearchTrack},
    state_inputs::conflict,
    validation_continuous::{ValidationContinuousAccumulator, ValidationContinuousMetrics},
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum ValidationPairedContinuousMetrics {
    Common {
        candidate: Box<ValidationContinuousMetrics>,
        baseline: Box<ValidationContinuousMetrics>,
    },
    DetectorNotApplicable,
}

#[derive(Debug, Serialize)]
pub struct ValidationPurposeContinuousMetrics {
    pub candidate_original: ValidationContinuousMetrics,
    pub baseline_original: ValidationContinuousMetrics,
    pub paired: ValidationPairedContinuousMetrics,
}

/// Complete counts for this batch accompany every partial metric. Full-source binding is separate.
#[derive(Debug, Serialize)]
pub struct ValidationContinuousBatch {
    version: String,
    cohorts: ValidationPairBatch,
    purposes: BTreeMap<ValidationEvaluationPurpose, ValidationPurposeContinuousMetrics>,
    content_hash: String,
}
impl ValidationContinuousBatch {
    pub fn cohorts(&self) -> &ValidationPairBatch {
        &self.cohorts
    }
    pub fn purposes(
        &self,
    ) -> &BTreeMap<ValidationEvaluationPurpose, ValidationPurposeContinuousMetrics> {
        &self.purposes
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

struct PurposeAccumulators {
    candidate: ValidationContinuousAccumulator,
    baseline: ValidationContinuousAccumulator,
    paired: Option<(
        ValidationContinuousAccumulator,
        ValidationContinuousAccumulator,
    )>,
}
impl PurposeAccumulators {
    fn new(target: &ResearchTarget, rules: &ValidationRules, common: bool) -> Result<Self> {
        let new = || ValidationContinuousAccumulator::new(target, rules);
        Ok(Self {
            candidate: new()?,
            baseline: new()?,
            paired: if common { Some((new()?, new()?)) } else { None },
        })
    }
    fn observe(&mut self, pair: &ValidationPairObservation<'_>) -> Result<()> {
        if pair.candidate().response_eligible() {
            observe(&mut self.candidate, pair.candidate())?;
        }
        if pair.baseline().response_eligible() {
            observe(&mut self.baseline, pair.baseline())?;
        }
        if pair.common_response_eligible() {
            let (candidate, baseline) = self
                .paired
                .as_mut()
                .ok_or_else(|| conflict("validation_continuous_pair_scope"))?;
            observe(candidate, pair.candidate())?;
            observe(baseline, pair.baseline())?;
        }
        Ok(())
    }
    fn finish(self) -> ValidationPurposeContinuousMetrics {
        ValidationPurposeContinuousMetrics {
            candidate_original: self.candidate.finish(),
            baseline_original: self.baseline.finish(),
            paired: match self.paired {
                Some((candidate, baseline)) => ValidationPairedContinuousMetrics::Common {
                    candidate: Box::new(candidate.finish()),
                    baseline: Box::new(baseline.finish()),
                },
                None => ValidationPairedContinuousMetrics::DetectorNotApplicable,
            },
        }
    }
}
fn observe(
    accumulator: &mut ValidationContinuousAccumulator,
    observation: &ValidationComponentObservation<'_>,
) -> Result<()> {
    accumulator.observe(
        observation.original().original().ordinal,
        observation
            .component()
            .score()
            .score
            .as_deref()
            .ok_or_else(|| conflict("validation_continuous_score"))?,
        observation
            .response()
            .ok_or_else(|| conflict("validation_continuous_response"))?,
    )?;
    Ok(())
}

pub fn calculate_validation_continuous_batch(
    rows: &[ValidationEvaluationRow],
    target: &ResearchTarget,
    track: ResearchTrack,
    pair: (ValidationComponent, ValidationComponent),
    rules: &ValidationRules,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ValidationContinuousBatch> {
    check()?;
    rules.validate()?;
    let target = target.normalized()?;
    // Bounded scalar accumulators and serialized results for five purposes and four populations.
    let reserved = budget(rules.maximum_frozen_bytes, &[reserved, 128 * 1024])?;
    let cohorts = summarize_validation_pair_batch(rows, track, pair, rules, reserved, check)?;
    let mut purposes: BTreeMap<_, _> = ValidationEvaluationPurpose::ALL
        .into_iter()
        .map(|p| {
            PurposeAccumulators::new(&target, rules, track == ResearchTrack::Common)
                .map(|acc| (p, acc))
        })
        .collect::<Result<_>>()?;
    for row in rows {
        check()?;
        if row.policy().target().normalized()? != target {
            return Err(conflict("validation_continuous_target").into());
        }
        let observation = ValidationPairObservation::new(row, pair.0, pair.1)?;
        purposes
            .get_mut(&observation.purpose())
            .expect("all purposes initialized")
            .observe(&observation)?;
    }
    let mut result = ValidationContinuousBatch {
        version: "m4-validation-continuous-batch-v1".into(),
        cohorts,
        purposes: purposes
            .into_iter()
            .map(|(p, acc)| (p, acc.finish()))
            .collect(),
        content_hash: String::new(),
    };
    result.content_hash = content_hash(&(&result.version, &result))?;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_continuous_tests.rs"]
mod tests;
