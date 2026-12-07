//! One-shot original diagnostics. An intake error consumes the private state, never a partial result.
use crate::application::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_cohorts::{
        ValidationComponentObservation, ValidationEvaluationPurpose as Purpose,
        ValidationSideCounts, model_set_hash,
    },
    validation_evaluation_pages::{
        ValidationEvaluationScan, extend_evaluation_chain, initial_evaluation_chain,
    },
    validation_registered_sources::RegistrationSourceCheck as Check,
    validation_row::ValidationEvaluationRow,
};
use crate::domain::{
    comparison_trigger::{ComparisonOutcomeEventState, ComparisonTriggerPolicy},
    policy::content_hash,
    research_request::ResearchTrack,
    state_inputs::conflict,
    validation_continuous::{ValidationContinuousAccumulator, ValidationContinuousMetrics},
    validation_ranking::{
        ValidationRankingObservation, ValidationRankingResult, calculate_validation_ranking,
    },
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;
const VERSION: &str = "m4-validation-original-raw-diagnostics-v1";
const SCRATCH: usize = 128 * 1024;

#[derive(Debug, Serialize)]
pub struct ValidationRawPurposeDiagnostics {
    pub counts: ValidationSideCounts,
    pub continuous: ValidationContinuousMetrics,
    pub ranking: ValidationRankingResult,
}
/// Complete original source diagnostics; not independent Test or probability qualification.
/// ```compile_fail
/// let _: dx::application::validation_raw_diagnostics::ValidationRawDiagnosticsPopulation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationRawDiagnosticsPopulation {
    version: &'static str,
    component: ValidationComponent,
    track: ResearchTrack,
    policy_hash: String,
    scan: ValidationEvaluationScan,
    purposes: BTreeMap<Purpose, ValidationRawPurposeDiagnostics>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
}
impl ValidationRawDiagnosticsPopulation {
    pub fn component(&self) -> ValidationComponent {
        self.component
    }
    pub fn track(&self) -> ResearchTrack {
        self.track
    }
    pub fn scan(&self) -> &ValidationEvaluationScan {
        &self.scan
    }
    pub fn purposes(&self) -> &BTreeMap<Purpose, ValidationRawPurposeDiagnostics> {
        &self.purposes
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}
struct PurposeState {
    counts: ValidationSideCounts,
    continuous: ValidationContinuousAccumulator,
}
struct Event {
    ordinal: usize,
    purpose: Purpose,
    score: String,
    positive: bool,
}
pub(super) struct RawState {
    source_hash: String,
    policy: ComparisonTriggerPolicy,
    track: ResearchTrack,
    component: ValidationComponent,
    expected: usize,
    accepted: usize,
    chain: String,
    last_sample: Option<String>,
    model_set: Option<String>,
    purposes: BTreeMap<Purpose, PurposeState>,
    chunks: Vec<Vec<Event>>,
    retained: usize,
    rules: ValidationRules,
}
impl RawState {
    pub(super) fn new(
        source_hash: &str,
        policy: ComparisonTriggerPolicy,
        track: ResearchTrack,
        component: ValidationComponent,
        expected: usize,
        rules: &ValidationRules,
    ) -> Result<Self> {
        rules.validate()?;
        if expected > rules.maximum_samples {
            return Err(crate::application::history_inputs::capacity("validation_raw_rows").into());
        }
        let pages = expected.div_ceil(rules.batch_size);
        let retained = budget(
            rules.maximum_frozen_bytes,
            &[
                SCRATCH,
                2 * size(&policy, rules.maximum_frozen_bytes)?,
                pages * std::mem::size_of::<Vec<Event>>(),
                source_hash.len(),
            ],
        )?;
        let purposes = Purpose::ALL
            .into_iter()
            .map(|p| {
                Ok((
                    p,
                    PurposeState {
                        counts: ValidationSideCounts::default(),
                        continuous: ValidationContinuousAccumulator::new(policy.target(), rules)?,
                    },
                ))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            source_hash: source_hash.into(),
            chain: initial_evaluation_chain(source_hash)?,
            policy,
            track,
            component,
            expected,
            accepted: 0,
            last_sample: None,
            model_set: None,
            purposes,
            chunks: Vec::with_capacity(pages),
            retained,
            rules: rules.clone(),
        })
    }
    pub(super) fn retained_bytes(&self) -> usize {
        self.retained
    }
    /// Consumes the state so any failure discards all partially accumulated numeric work.
    pub(super) fn accept(
        mut self,
        rows: &[ValidationEvaluationRow],
        page_hash: &str,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        let n = (self.expected - self.accepted).min(self.rules.batch_size);
        if rows.is_empty() || rows.len() != n || rows[0].original().ordinal != self.accepted {
            return Err(conflict("validation_raw_original_page").into());
        }
        let maximum = self.rules.maximum_frozen_bytes;
        let held = budget(
            maximum,
            &[reserved, self.retained, size(&rows, maximum)?, SCRATCH],
        )?;
        let mut bytes = rows.len() * std::mem::size_of::<Event>();
        budget(maximum, &[held, bytes])?;
        let mut chunk = Vec::with_capacity(rows.len());
        for row in rows {
            check()?;
            let model = model_set_hash(row)?;
            if row.original().ordinal != self.accepted
                || self
                    .last_sample
                    .as_deref()
                    .is_some_and(|s| s >= row.original().sample_id.as_str())
                || row.policy().content_hash() != self.policy.content_hash()
                || row.selection().track != self.track
                || self.model_set.as_deref().is_some_and(|s| s != model)
            {
                return Err(conflict("validation_raw_original_row").into());
            }
            let observation = ValidationComponentObservation::new(row, self.component);
            let purpose = observation.purpose();
            let state = self
                .purposes
                .get_mut(&purpose)
                .expect("all original purposes initialized");
            state.counts.observe(&observation);
            if observation.response_eligible() {
                state.continuous.observe(
                    row.original().ordinal,
                    observation
                        .component()
                        .score()
                        .score
                        .as_deref()
                        .ok_or_else(|| conflict("validation_raw_response_score"))?,
                    observation
                        .response()
                        .ok_or_else(|| conflict("validation_raw_response"))?,
                )?;
            }
            if observation.event_eligible() {
                let score = observation
                    .component()
                    .score()
                    .score
                    .as_deref()
                    .ok_or_else(|| conflict("validation_raw_event_score"))?;
                let positive = match observation.component().model().outcome().state {
                    ComparisonOutcomeEventState::Positive => true,
                    ComparisonOutcomeEventState::Negative => false,
                    _ => return Err(conflict("validation_raw_event").into()),
                };
                bytes = budget(maximum, &[bytes, score.len()])?;
                budget(maximum, &[held, bytes])?;
                chunk.push(Event {
                    ordinal: row.original().ordinal,
                    purpose,
                    score: score.into(),
                    positive,
                });
            }
            self.last_sample = Some(row.original().sample_id.clone());
            self.model_set = Some(model);
            self.accepted += 1;
        }
        self.retained = budget(maximum, &[self.retained, bytes])?;
        self.chain = extend_evaluation_chain(&self.chain, page_hash)?;
        self.chunks.push(chunk);
        check()?;
        Ok(self)
    }
    pub(super) fn finish(
        self,
        scan: &ValidationEvaluationScan,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationRawDiagnosticsPopulation> {
        check()?;
        if scan.source_hash() != self.source_hash
            || scan.original_counts().registered != self.expected
            || scan.pages() != self.chunks.len()
            || scan.page_chain_hash() != self.chain
            || scan.model_rows() != self.expected * 7
            || scan.components() != self.expected * 8
        {
            return Err(conflict("validation_raw_complete_scan").into());
        }
        let (purposes, retained) = self.finish_purposes(reserved, check)?;
        let maximum = self.rules.maximum_frozen_bytes;
        let mut result = ValidationRawDiagnosticsPopulation {
            version: VERSION,
            component: self.component,
            track: self.track,
            policy_hash: self.policy.content_hash().into(),
            scan: scan.clone(),
            purposes,
            content_hash: String::new(),
            retained,
        };
        let encoded = size(&result, maximum)?;
        budget(
            maximum,
            &[reserved, self.retained, retained, encoded, encoded, SCRATCH],
        )?;
        result.content_hash = content_hash(&(VERSION, &result))?;
        check()?;
        Ok(result)
    }
    fn finish_purposes(
        &self,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<(BTreeMap<Purpose, ValidationRawPurposeDiagnostics>, usize)> {
        check()?;
        if self.accepted != self.expected {
            return Err(conflict("validation_raw_incomplete_population").into());
        }
        let maximum = self.rules.maximum_frozen_bytes;
        let base = budget(maximum, &[reserved, self.retained, SCRATCH])?;
        let mut output = SCRATCH;
        let mut result = BTreeMap::new();
        for purpose in Purpose::ALL {
            check()?;
            let state = &self.purposes[&purpose];
            let continuous = state.continuous.finish();
            if continuous.eligible_samples() != state.counts.eligible_responses {
                return Err(conflict("validation_raw_continuous_count").into());
            }
            let held = budget(maximum, &[base, output, 2 * size(&continuous, maximum)?])?;
            budget(
                maximum,
                &[
                    held,
                    state.counts.eligible_events
                        * std::mem::size_of::<ValidationRankingObservation<'_>>(),
                ],
            )?;
            let mut rows = Vec::with_capacity(state.counts.eligible_events);
            for row in self.chunks.iter().flatten() {
                check()?;
                if row.purpose == purpose {
                    if rows.len() == state.counts.eligible_events {
                        return Err(conflict("validation_raw_ranking_count").into());
                    }
                    rows.push(ValidationRankingObservation {
                        ordinal: row.ordinal,
                        score: &row.score,
                        positive: row.positive,
                    });
                }
            }
            if rows.len() != state.counts.eligible_events {
                return Err(conflict("validation_raw_ranking_count").into());
            }
            let ranking =
                calculate_validation_ranking(&self.policy, &rows, &self.rules, held, check)?;
            output = budget(
                maximum,
                &[
                    output,
                    16 * 1024,
                    ranking.curve().len() * 2048,
                    2 * size(&ranking, maximum)?,
                    2 * size(&continuous, maximum)?,
                ],
            )?;
            budget(maximum, &[base, output])?;
            result.insert(
                purpose,
                ValidationRawPurposeDiagnostics {
                    counts: state.counts.clone(),
                    continuous,
                    ranking,
                },
            );
        }
        check()?;
        Ok((result, output))
    }
}

#[cfg(test)]
#[path = "validation_raw_state_tests.rs"]
mod tests;
