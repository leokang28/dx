//! Single-component probability counters; shared scoring and Test rules match the paired path.
use super::*;
use crate::application::{
    validation_cohorts::{ValidationComponentObservation, ValidationSideCounts, model_set_hash},
    validation_evaluation_pages::{extend_evaluation_chain, initial_evaluation_chain},
    validation_mapping::ValidationCalibratedRow,
    validation_probability::{observe_side, verify_side},
    validation_reliability,
    validation_row::ValidationEvaluationRow,
};
use crate::domain::{
    comparison_trigger::ComparisonTriggerPolicy,
    validation_probability::{ValidationProbabilityAccumulator, ValidationProbabilityMetrics},
    validation_ranking::validation_ranking_direction,
    validation_reliability::{ValidationReliabilityAccumulator, ValidationReliabilityMetrics},
    validation_rules::ValidationRules,
};
type Purpose = ValidationEvaluationPurpose;

#[derive(Debug, Serialize)]
pub struct ValidationComponentPurposeProbability {
    pub counts: ValidationSideCounts,
    pub coverage: ValidationProbabilityCoverage,
    pub metrics: ValidationProbabilityMetrics,
}
#[derive(Debug, Serialize)]
pub struct ValidationComponentTestReliability {
    pub excluded_purposes: BTreeMap<Purpose, usize>,
    pub metrics: ValidationReliabilityMetrics,
}
#[derive(Debug, Serialize)]
pub struct ValidationComponentProbabilityRow {
    pub ordinal: usize,
    pub sample_id: String,
    pub original_row_hash: String,
    pub purpose: Purpose,
    pub evaluation: ValidationProbabilitySideEvaluation,
}
#[derive(Clone)]
struct PurposeState {
    counts: ValidationSideCounts,
    coverage: ValidationProbabilityCoverage,
    numeric: ValidationProbabilityAccumulator,
}
impl PurposeState {
    fn finish(&self) -> Result<ValidationComponentPurposeProbability> {
        let metrics = self.numeric.finish();
        verify_side(&self.counts, &self.coverage, &metrics)?;
        Ok(ValidationComponentPurposeProbability {
            counts: self.counts.clone(),
            coverage: self.coverage.clone(),
            metrics,
        })
    }
}

/// Only fixed counters are staged; previous original pages are never retained.
#[derive(Clone)]
pub(super) struct ComponentState {
    policy: ComparisonTriggerPolicy,
    track: ResearchTrack,
    component: ValidationComponent,
    expected: usize,
    pub accepted: usize,
    pub pages: usize,
    pub chain: String,
    last_sample: Option<String>,
    model_set: Option<String>,
    purposes: BTreeMap<Purpose, PurposeState>,
    reliability: ValidationReliabilityAccumulator,
    rules: ValidationRules,
}
impl ComponentState {
    pub fn new(
        source: &str,
        policy: ComparisonTriggerPolicy,
        track: ResearchTrack,
        component: ValidationComponent,
        expected: usize,
        rules: &ValidationRules,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        rules.validate()?;
        if expected > rules.maximum_samples {
            return Err(conflict("validation_component_probability_population").into());
        }
        let event_defined = validation_ranking_direction(&policy).is_some();
        let numeric = ValidationProbabilityAccumulator::new(event_defined, rules, check)?;
        Ok(Self {
            policy,
            track,
            component,
            expected,
            accepted: 0,
            pages: 0,
            chain: initial_evaluation_chain(source)?,
            last_sample: None,
            model_set: None,
            purposes: Purpose::ALL
                .into_iter()
                .map(|p| {
                    (
                        p,
                        PurposeState {
                            counts: ValidationSideCounts::default(),
                            coverage: ValidationProbabilityCoverage::default(),
                            numeric: numeric.clone(),
                        },
                    )
                })
                .collect(),
            reliability: ValidationReliabilityAccumulator::new(event_defined, rules)?,
            rules: rules.clone(),
        })
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        budget(
            self.rules.maximum_frozen_bytes,
            &[
                SCRATCH,
                std::mem::size_of::<ValidationReliabilityAccumulator>() + 4096,
                2 * size(&self.policy, self.rules.maximum_frozen_bytes)?,
            ],
        )
    }
    pub fn prepare(
        &self,
        rows: &[ValidationEvaluationRow],
        mapped: &[ValidationCalibratedRow<'_>],
        page_hash: &str,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<(Self, Vec<ValidationComponentProbabilityRow>)> {
        check()?;
        if rows.is_empty()
            || rows.len() != (self.expected - self.accepted).min(self.rules.batch_size)
            || mapped.len() != rows.len()
        {
            return Err(conflict("validation_component_probability_original_page").into());
        }
        let maximum = self.rules.maximum_frozen_bytes;
        let held = budget(
            maximum,
            &[
                reserved,
                2 * self.retained_bytes()?,
                size(&rows, maximum)?,
                size(&mapped, maximum)?,
                rows.len() * std::mem::size_of::<ValidationComponentProbabilityRow>(),
            ],
        )?;
        let mut staged = self.clone();
        let mut output = Vec::with_capacity(rows.len());
        let mut bytes = 4096;
        for (index, (row, mapped)) in rows.iter().zip(mapped).enumerate() {
            check()?;
            let original = row.original();
            let model = model_set_hash(row)?;
            if original.ordinal != self.accepted + index
                || staged
                    .last_sample
                    .as_deref()
                    .is_some_and(|s| s >= original.sample_id.as_str())
                || row.selection().track != self.track
                || row.policy() != &self.policy
                || staged.model_set.as_ref().is_some_and(|m| m != &model)
                || mapped.component() != self.component
                || mapped.original().content_hash() != row.content_hash()
            {
                return Err(conflict("validation_component_probability_original_binding").into());
            }
            let temporary = size(row, maximum)?;
            budget(maximum, &[held, bytes, temporary, temporary, SCRATCH])?;
            let observation = ValidationComponentObservation::new(row, self.component);
            let purpose = observation.purpose();
            let state = staged
                .purposes
                .get_mut(&purpose)
                .expect("all original purposes");
            state.counts.observe(&observation);
            let evaluation = observe_side(
                &mut state.numeric,
                &mut state.coverage,
                &observation,
                mapped,
                check,
            )?;
            if purpose == Purpose::TestEvaluation {
                validation_reliability::observe_side(
                    &mut staged.reliability,
                    &evaluation,
                    original.ordinal,
                    mapped.probability(),
                    check,
                )?;
            }
            let result = ValidationComponentProbabilityRow {
                ordinal: original.ordinal,
                sample_id: original.sample_id.clone(),
                original_row_hash: row.content_hash().into(),
                purpose,
                evaluation,
            };
            bytes = budget(maximum, &[bytes, size(&result, maximum)?, 1])?;
            budget(maximum, &[held, bytes, bytes, SCRATCH])?;
            output.push(result);
            staged.last_sample = Some(original.sample_id.clone());
            staged.model_set = Some(model);
        }
        staged.accepted += rows.len();
        staged.pages += 1;
        staged.chain = extend_evaluation_chain(&self.chain, page_hash)?;
        check()?;
        Ok((staged, output))
    }
    pub fn finish(
        &self,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<(
        BTreeMap<Purpose, ValidationComponentPurposeProbability>,
        ValidationComponentTestReliability,
    )> {
        check()?;
        if self.accepted != self.expected {
            return Err(conflict("validation_component_probability_incomplete_population").into());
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
            return Err(conflict("validation_component_probability_complete_denominator").into());
        }
        let reliability = self.reliability.finish()?;
        let test = &result[&Purpose::TestEvaluation];
        validation_reliability::verify_side(
            test.counts.registered,
            &reliability,
            &test.coverage,
            &test.metrics,
            &test.counts,
        )?;
        let reliability = ValidationComponentTestReliability {
            excluded_purposes: result
                .iter()
                .filter(|(p, _)| **p != Purpose::TestEvaluation)
                .map(|(p, s)| (*p, s.counts.registered))
                .collect(),
            metrics: reliability,
        };
        check()?;
        Ok((result, reliability))
    }
    #[cfg(test)]
    fn fingerprint(&self) -> String {
        let purposes = self
            .purposes
            .iter()
            .map(|(p, s)| (*p, s.finish().unwrap()))
            .collect::<BTreeMap<_, _>>();
        content_hash(&(
            self.accepted,
            self.pages,
            &self.chain,
            &self.last_sample,
            &self.model_set,
            &purposes,
            self.reliability.finish().unwrap(),
        ))
        .unwrap()
    }
}

#[cfg(test)]
#[path = "validation_component_probability_tests.rs"]
mod tests;
