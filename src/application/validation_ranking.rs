//! Complete-source ranking: retain compact scores, never average page-level AP.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_cohorts::{
        ValidationComponentObservation, ValidationEvaluationPurpose, ValidationPairCounts,
        ValidationPairObservation, summarize_validation_pair_batch,
    },
    validation_evaluation_pages::{
        ValidationEvaluationPage, ValidationEvaluationScan, extend_evaluation_chain,
        initial_evaluation_chain,
    },
    validation_evaluation_source::ValidationEvaluationSource,
    validation_row::ValidationEvaluationRow,
};
use crate::domain::{
    comparison_trigger::{ComparisonOutcomeEventState, ComparisonTriggerPolicy},
    policy::content_hash,
    research_request::ResearchTrack,
    state_inputs::conflict,
    validation_ranking::{
        ValidationRankingObservation, ValidationRankingResult, calculate_validation_ranking,
    },
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-ranking-population-v1";
type Purpose = ValidationEvaluationPurpose;
type Pair = (ValidationComponent, ValidationComponent);
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Debug, Serialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum ValidationPairedRanking {
    Common {
        candidate: Box<ValidationRankingResult>,
        baseline: Box<ValidationRankingResult>,
    },
    DetectorNotApplicable,
}
#[derive(Debug, Serialize)]
pub struct ValidationPurposeRanking {
    pub counts: ValidationPairCounts,
    pub candidate_original: ValidationRankingResult,
    pub baseline_original: ValidationRankingResult,
    pub paired: ValidationPairedRanking,
}

/// Requires an actual complete source scan; this does not grant OOS or release eligibility.
/// ```compile_fail
/// let _: dx::application::validation_ranking::ValidationRankingPopulation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationRankingPopulation {
    version: String,
    scan: ValidationEvaluationScan,
    track: ResearchTrack,
    candidate: ValidationComponent,
    baseline: ValidationComponent,
    purposes: BTreeMap<Purpose, ValidationPurposeRanking>,
    content_hash: String,
}
impl ValidationRankingPopulation {
    pub fn scan(&self) -> &ValidationEvaluationScan {
        &self.scan
    }
    pub fn purposes(&self) -> &BTreeMap<Purpose, ValidationPurposeRanking> {
        &self.purposes
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

pub struct ValidationRankingCollector<'s, 'a> {
    source: &'s ValidationEvaluationSource<'a>,
    state: RankingState,
}
impl<'s, 'a> ValidationRankingCollector<'s, 'a> {
    pub fn new(source: &'s ValidationEvaluationSource<'a>, pair: Pair) -> Result<Self> {
        let view = source.view();
        let policy = ComparisonTriggerPolicy::new(
            &view.original.configuration.target,
            &view.configuration.score_threshold,
            view.configuration.outcome_event.as_ref(),
            &view.configuration.rules,
        )?;
        let state = RankingState::new(
            source.content_hash(),
            policy,
            view.original.configuration.track,
            pair,
            view.original.counts.registered,
            &source.rules,
        )?;
        budget(
            source.rules.maximum_frozen_bytes,
            &[source.reserved, source.retained, state.retained],
        )?;
        Ok(Self { source, state })
    }
    /// Reserve this alongside the source and current original page in upstream readers.
    pub fn retained_bytes(&self) -> usize {
        self.state.retained
    }
    pub fn accepted_pages(&self) -> usize {
        self.state.chunks.len()
    }
    fn reserved(&self, extra: usize) -> Result<usize> {
        budget(
            self.source.rules.maximum_frozen_bytes,
            &[self.source.reserved, self.source.retained, extra],
        )
    }
    pub fn accept(
        &mut self,
        page: &ValidationEvaluationPage,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        if page.source_hash() != self.source.content_hash()
            || page.ordinal() != self.accepted_pages()
        {
            return Err(conflict("validation_ranking_source_page").into());
        }
        let reserved = budget(
            self.source.rules.maximum_frozen_bytes,
            &[
                self.reserved(extra_reserved)?,
                size(page, self.source.rules.maximum_frozen_bytes)?,
            ],
        )?;
        self.state
            .accept(page.rows(), page.content_hash(), reserved, check)
    }
    pub fn finish(
        &self,
        scan: &ValidationEvaluationScan,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationRankingPopulation> {
        check()?;
        let total = self.source.view().original.counts.registered;
        if scan.source_hash() != self.source.content_hash()
            || scan.original_counts() != &self.source.view().original.counts
            || scan.pages() != self.source.view().plan.input_pages().len()
            || scan.pages() != self.accepted_pages()
            || scan.page_chain_hash() != self.state.chain
            || scan.model_rows() != total * 7
            || scan.components() != total * 8
        {
            return Err(conflict("validation_ranking_complete_scan").into());
        }
        let reserved = self.reserved(extra_reserved)?;
        let (purposes, output_bytes) = self.state.finish(reserved, check)?;
        // Output accounting also covers the canonical hash and the small scan copy.
        budget(
            self.source.rules.maximum_frozen_bytes,
            &[reserved, self.state.retained, output_bytes, 64 * 1024],
        )?;
        let mut result = ValidationRankingPopulation {
            version: VERSION.into(),
            scan: scan.clone(),
            track: self.state.track,
            candidate: self.state.pair.0,
            baseline: self.state.pair.1,
            purposes,
            content_hash: String::new(),
        };
        result.content_hash = content_hash(&(VERSION, &result))?;
        check()?;
        Ok(result)
    }
}

struct CompactObservation {
    ordinal: usize,
    purpose: Purpose,
    candidate: Option<String>,
    baseline: Option<String>,
    positive: bool,
}
struct RankingState {
    policy: ComparisonTriggerPolicy,
    track: ResearchTrack,
    pair: Pair,
    expected: usize,
    accepted: usize,
    last_sample: Option<String>,
    model_set: Option<String>,
    chain: String,
    counts: BTreeMap<Purpose, ValidationPairCounts>,
    // Fixed outer capacity: commit one small chunk without copying the previous population.
    chunks: Vec<Vec<CompactObservation>>,
    retained: usize,
    rules: ValidationRules,
}
impl RankingState {
    fn new(
        source_hash: &str,
        policy: ComparisonTriggerPolicy,
        track: ResearchTrack,
        pair: Pair,
        expected: usize,
        rules: &ValidationRules,
    ) -> Result<Self> {
        rules.validate()?;
        if pair.0 == pair.1 || expected > rules.maximum_samples {
            return Err(conflict("validation_ranking_population").into());
        }
        let pages = expected.div_ceil(rules.batch_size);
        let retained = budget(
            rules.maximum_frozen_bytes,
            &[
                128 * 1024,
                2 * size(&policy, rules.maximum_frozen_bytes)?,
                pages * std::mem::size_of::<Vec<CompactObservation>>(),
            ],
        )?;
        Ok(Self {
            policy,
            track,
            pair,
            expected,
            accepted: 0,
            last_sample: None,
            model_set: None,
            chain: initial_evaluation_chain(source_hash)?,
            counts: Purpose::ALL
                .into_iter()
                .map(|p| (p, ValidationPairCounts::default()))
                .collect(),
            chunks: Vec::with_capacity(pages),
            retained,
            rules: rules.clone(),
        })
    }
    fn accept(
        &mut self,
        rows: &[ValidationEvaluationRow],
        page_hash: &str,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        let maximum = self.rules.maximum_frozen_bytes;
        let expected = (self.expected - self.accepted).min(self.rules.batch_size);
        if rows.is_empty()
            || rows.len() != expected
            || rows[0].original().ordinal != self.accepted
            || self
                .last_sample
                .as_ref()
                .is_some_and(|s| s >= &rows[0].original().sample_id)
            || rows[0].policy().content_hash() != self.policy.content_hash()
        {
            return Err(conflict("validation_ranking_original_page").into());
        }
        // Small staged counters/chunk only. Failure leaves every previous page untouched.
        let held = budget(maximum, &[reserved, self.retained, 128 * 1024])?;
        let batch =
            summarize_validation_pair_batch(rows, self.track, self.pair, &self.rules, held, check)?;
        if self
            .model_set
            .as_deref()
            .is_some_and(|m| Some(m) != batch.model_set_hash())
        {
            return Err(conflict("validation_ranking_model_set").into());
        }
        let mut counts = self.counts.clone();
        let mut chunk = Vec::with_capacity(rows.len());
        let mut bytes = rows.len() * std::mem::size_of::<CompactObservation>();
        for row in rows {
            check()?;
            let pair = ValidationPairObservation::new(row, self.pair.0, self.pair.1)?;
            counts
                .get_mut(&pair.purpose())
                .expect("all purposes initialized")
                .observe(&pair);
            let a = event(pair.candidate())?;
            let b = event(pair.baseline())?;
            if let (Some((_, a)), Some((_, b))) = (a, b)
                && a != b
            {
                return Err(conflict("validation_ranking_event_binding").into());
            }
            let Some((_, positive)) = a.or(b) else {
                continue;
            };
            // Account for owned strings before copying; full source rows remain borrowed.
            bytes = budget(
                maximum,
                &[
                    bytes,
                    a.map_or(0, |v| v.0.len()),
                    b.map_or(0, |v| v.0.len()),
                ],
            )?;
            budget(maximum, &[held, bytes])?;
            chunk.push(CompactObservation {
                ordinal: row.original().ordinal,
                purpose: pair.purpose(),
                candidate: a.map(|v| v.0.to_owned()),
                baseline: b.map(|v| v.0.to_owned()),
                positive,
            });
        }
        let retained = budget(maximum, &[self.retained, bytes])?;
        let chain = extend_evaluation_chain(&self.chain, page_hash)?;
        let model_set = batch.model_set_hash().map(str::to_owned);
        let last_sample = rows.last().map(|r| r.original().sample_id.clone());
        check()?;
        self.counts = counts;
        self.chunks.push(chunk);
        self.accepted += rows.len();
        self.last_sample = last_sample;
        self.model_set = model_set;
        self.chain = chain;
        self.retained = retained;
        Ok(())
    }
    fn finish(
        &self,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<(BTreeMap<Purpose, ValidationPurposeRanking>, usize)> {
        check()?;
        if self.accepted != self.expected {
            return Err(conflict("validation_ranking_incomplete_population").into());
        }
        let maximum = self.rules.maximum_frozen_bytes;
        let mut held = budget(maximum, &[reserved, self.retained, 64 * 1024])?;
        let initial = held;
        let mut purposes = BTreeMap::new();
        for purpose in Purpose::ALL {
            let counts = &self.counts[&purpose];
            let mut calculate = |candidate: bool,
                                 paired: bool,
                                 eligible: usize|
             -> Result<ValidationRankingResult> {
                budget(
                    maximum,
                    &[
                        held,
                        eligible * std::mem::size_of::<ValidationRankingObservation<'_>>(),
                    ],
                )?;
                let mut observations = Vec::with_capacity(eligible);
                for (index, row) in self.chunks.iter().flatten().enumerate() {
                    if index % self.rules.batch_size == 0 {
                        check()?;
                    }
                    if row.purpose != purpose
                        || (paired && (row.candidate.is_none() || row.baseline.is_none()))
                    {
                        continue;
                    }
                    if let Some(score) = if candidate {
                        row.candidate.as_deref()
                    } else {
                        row.baseline.as_deref()
                    } {
                        if observations.len() == eligible {
                            return Err(conflict("validation_ranking_eligible_count").into());
                        }
                        observations.push(ValidationRankingObservation {
                            ordinal: row.ordinal,
                            score,
                            positive: row.positive,
                        });
                    }
                }
                if observations.len() != eligible {
                    return Err(conflict("validation_ranking_eligible_count").into());
                }
                let result = calculate_validation_ranking(
                    &self.policy,
                    &observations,
                    &self.rules,
                    held,
                    check,
                )?;
                // Includes native curves, policy/JSON/hash workspaces, and previous outputs.
                held = budget(
                    maximum,
                    &[
                        held,
                        16 * 1024,
                        result.curve().len() * 2048,
                        2 * size(&result, maximum)?,
                    ],
                )?;
                Ok(result)
            };
            let candidate_original = calculate(true, false, counts.candidate.eligible_events)?;
            let baseline_original = calculate(false, false, counts.baseline.eligible_events)?;
            let paired = if self.track == ResearchTrack::Common {
                ValidationPairedRanking::Common {
                    candidate: Box::new(calculate(true, true, counts.common_paired_events)?),
                    baseline: Box::new(calculate(false, true, counts.common_paired_events)?),
                }
            } else {
                ValidationPairedRanking::DetectorNotApplicable
            };
            purposes.insert(
                purpose,
                ValidationPurposeRanking {
                    counts: counts.clone(),
                    candidate_original,
                    baseline_original,
                    paired,
                },
            );
        }
        check()?;
        Ok((purposes, held - initial + 64 * 1024))
    }
}
fn event<'a>(row: &'a ValidationComponentObservation<'_>) -> Result<Option<(&'a str, bool)>> {
    if !row.event_eligible() {
        return Ok(None);
    }
    let score = row
        .component()
        .score()
        .score
        .as_deref()
        .ok_or_else(|| conflict("validation_ranking_event_score"))?;
    let positive = match row.component().model().outcome().state {
        ComparisonOutcomeEventState::Positive => true,
        ComparisonOutcomeEventState::Negative => false,
        _ => return Err(conflict("validation_ranking_original_event").into()),
    };
    Ok(Some((score, positive)))
}

#[cfg(test)]
#[path = "validation_ranking_tests.rs"]
mod tests;
