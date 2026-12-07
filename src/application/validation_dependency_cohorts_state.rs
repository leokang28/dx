//! Private eligibility state. Public source authority is enforced by the actual-page adapter.
use super::*;
use crate::{
    application::{
        validation_cohorts::{ValidationEvaluationPurpose as Purpose, ValidationPairObservation},
        validation_evaluation_pages::{extend_evaluation_chain, initial_evaluation_chain},
        validation_probability::{
            ValidationProbabilityEvaluationRow, ValidationProbabilitySideEvaluation,
        },
        validation_row::ValidationEvaluationRow,
    },
    domain::{
        comparison_trigger::ComparisonOutcomeEventState,
        validation_dependency_projection::{
            ValidationDependencyFacts, ValidationDependencyObservation,
        },
        validation_probability::ValidationProbabilityRowStatus,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationDependencyCohort {
    CandidateResponse,
    BaselineResponse,
    CommonResponse,
    CandidateEvent,
    BaselineEvent,
    CommonEvent,
    CandidateProbability,
    BaselineProbability,
    CommonProbability,
}
impl ValidationDependencyCohort {
    pub const ALL: [Self; 9] = [
        Self::CandidateResponse,
        Self::BaselineResponse,
        Self::CommonResponse,
        Self::CandidateEvent,
        Self::BaselineEvent,
        Self::CommonEvent,
        Self::CandidateProbability,
        Self::BaselineProbability,
        Self::CommonProbability,
    ];
    pub fn common(self) -> bool {
        matches!(
            self,
            Self::CommonResponse | Self::CommonEvent | Self::CommonProbability
        )
    }
    pub(super) fn selected(self, mask: u16) -> bool {
        mask & (1 << self as u8) != 0
    }
}

fn probability_eligible(
    original: &super::super::validation_cohorts::ValidationComponentObservation<'_>,
    scored: &ValidationProbabilitySideEvaluation,
) -> Result<bool> {
    let eligible = original.event_eligible();
    if scored.original_event_eligible != eligible
        || scored.original_cohort != *original.component().model().cohort()
        || scored.original_event != *original.component().model().outcome()
        || scored.evaluation.is_some() != eligible
    {
        return Err(conflict("validation_dependency_metric_eligibility").into());
    }
    let Some(evaluation) = &scored.evaluation else {
        return Ok(false);
    };
    let positive = match scored.original_event.state {
        ComparisonOutcomeEventState::Positive => true,
        ComparisonOutcomeEventState::Negative => false,
        _ => return Err(conflict("validation_dependency_metric_event").into()),
    };
    let present = evaluation.probability.is_some();
    if evaluation.ordinal != original.original().original().ordinal
        || evaluation.positive != Some(positive)
        || evaluation.status
            != if present {
                ValidationProbabilityRowStatus::Evaluated
            } else {
                ValidationProbabilityRowStatus::MissingProbability
            }
    {
        return Err(conflict("validation_dependency_metric_probability").into());
    }
    // The loss may be infinite or fail numerically; neither changes original eligibility.
    Ok(present)
}

pub(super) fn classify(
    original: &ValidationEvaluationRow,
    scored: &ValidationProbabilityEvaluationRow,
    pair: Pair,
) -> Result<(Purpose, u16)> {
    let p = ValidationPairObservation::new(original, pair.0, pair.1)?;
    if scored.ordinal != original.original().ordinal
        || scored.sample_id != original.original().sample_id
        || scored.original_row_hash != original.content_hash()
        || scored.purpose != p.purpose()
    {
        return Err(conflict("validation_dependency_metric_row").into());
    }
    let a = probability_eligible(p.candidate(), &scored.candidate)?;
    let b = probability_eligible(p.baseline(), &scored.baseline)?;
    let common = p.common_event_eligible() && a && b;
    if common != scored.common_scored {
        return Err(conflict("validation_dependency_metric_common").into());
    }
    let selected = [
        p.candidate().response_eligible(),
        p.baseline().response_eligible(),
        p.common_response_eligible(),
        p.candidate().event_eligible(),
        p.baseline().event_eligible(),
        p.common_event_eligible(),
        a,
        b,
        common,
    ];
    Ok((
        p.purpose(),
        selected
            .into_iter()
            .enumerate()
            .fold(0, |mask, (i, yes)| mask | (u16::from(yes) << i)),
    ))
}

fn verify_row(
    expected: &ValidationDependencyObservation,
    group_id: &str,
    row: &ValidationEvaluationRow,
) -> Result<()> {
    let original = row.original();
    if expected.ordinal != original.ordinal
        || expected.sample_id != original.sample_id
        || expected.sample_hash != original.original_sample_hash
        || expected.snapshot_id != original.snapshot_id
        || expected.isolation != original.isolation
        || expected.dependency_eligible != original.dependency.partition_eligible
        || expected.cross_partition_overlaps != original.dependency.cross_partition_overlaps
        || group_id != original.dependency.combined_group_id
    {
        return Err(conflict("validation_dependency_metric_original").into());
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(super) struct PurposeCounts {
    pub registered: usize,
    pub selected: [usize; 9],
}
#[derive(Clone, Debug, Serialize)]
pub(super) struct SourceState {
    pub source_hash: String,
    pub expected_rows: usize,
    pub pages: usize,
    pub masks: Vec<u16>,
    pub original_chain: String,
    pub probability_chain: String,
    pub mapping_hashes: Option<[String; 2]>,
    pub purposes: BTreeMap<Purpose, PurposeCounts>,
    pub population_hash: Option<String>,
    pub event_defined: Option<bool>,
}
impl SourceState {
    pub fn new(source_hash: &str, rows: usize, pair: Pair) -> Result<Self> {
        Ok(Self {
            source_hash: source_hash.to_owned(),
            expected_rows: rows,
            pages: 0,
            masks: Vec::with_capacity(rows),
            original_chain: initial_evaluation_chain(source_hash)?,
            probability_chain: content_hash(&(VERSION, source_hash, pair))?,
            mapping_hashes: None,
            purposes: Purpose::ALL
                .into_iter()
                .map(|p| (p, PurposeCounts::default()))
                .collect(),
            population_hash: None,
            event_defined: None,
        })
    }
    pub fn prepare(
        &self,
        facts: &ValidationDependencyFacts,
        page: Page<'_>,
        pair: Pair,
        tick: &mut impl FnMut() -> Result<()>,
    ) -> Result<Pending> {
        tick()?;
        let n = page.rows.len();
        if self.population_hash.is_some()
            || page.source_hash != self.source_hash
            || page.ordinal != self.pages
            || n == 0
            || n > 128
            || n != page.scored.len()
            || self
                .masks
                .len()
                .checked_add(n)
                .is_none_or(|n| n > self.expected_rows)
            || facts.rows.len() != self.expected_rows
            || self
                .mapping_hashes
                .as_ref()
                .is_some_and(|m| m != &page.mapping_hashes)
        {
            return Err(conflict("validation_dependency_metric_page").into());
        }
        let mut masks = Vec::with_capacity(n);
        let mut purposes = self.purposes.clone();
        for (offset, (row, scored)) in page.rows.iter().zip(page.scored).enumerate() {
            tick()?;
            let expected = &facts.rows[self.masks.len() + offset];
            let group = facts
                .groups
                .get(expected.combined_group)
                .ok_or_else(|| conflict("validation_dependency_metric_group"))?;
            verify_row(expected, &group.original_group_id, row)?;
            let (purpose, mask) = classify(row, scored, pair)?;
            let counts = purposes.get_mut(&purpose).expect("fixed purposes");
            counts.registered += 1;
            for (i, c) in ValidationDependencyCohort::ALL.into_iter().enumerate() {
                counts.selected[i] += usize::from(c.selected(mask));
            }
            masks.push(mask);
        }
        let pending = Pending {
            masks,
            purposes,
            original_chain: extend_evaluation_chain(&self.original_chain, page.original_hash)?,
            probability_chain: content_hash(&(
                VERSION,
                &self.probability_chain,
                page.probability_hash,
            ))?,
            mapping_hashes: page.mapping_hashes,
        };
        tick()?;
        Ok(pending)
    }
    pub fn validate_counts(
        &self,
        purposes: &BTreeMap<
            Purpose,
            super::super::validation_probability::ValidationPurposeProbability,
        >,
        tick: &mut impl FnMut() -> Result<()>,
    ) -> Result<bool> {
        if purposes.len() != Purpose::ALL.len() || self.purposes.len() != Purpose::ALL.len() {
            return Err(conflict("validation_dependency_metric_purposes").into());
        }
        let mut event_defined = None;
        for (purpose, counts) in &self.purposes {
            tick()?;
            let p = purposes
                .get(purpose)
                .ok_or_else(|| conflict("validation_dependency_metric_purposes"))?;
            let common_probability = match &p.paired {
                ValidationPairedProbabilityMetrics::Common { coverage, .. } => {
                    coverage.both_probabilities
                }
                ValidationPairedProbabilityMetrics::DetectorNotApplicable => 0,
            };
            let expected = [
                p.counts.candidate.eligible_responses,
                p.counts.baseline.eligible_responses,
                p.counts.common_paired_responses,
                p.counts.candidate.eligible_events,
                p.counts.baseline.eligible_events,
                p.counts.common_paired_events,
                p.candidate_coverage.eligible_probabilities,
                p.baseline_coverage.eligible_probabilities,
                common_probability,
            ];
            if counts.registered != p.counts.registered
                || counts.selected != expected
                || p.candidate_original.event_defined != p.baseline_original.event_defined
                || event_defined.is_some_and(|e| e != p.candidate_original.event_defined)
            {
                return Err(conflict("validation_dependency_metric_complete_counts").into());
            }
            event_defined = Some(p.candidate_original.event_defined);
        }
        event_defined
            .ok_or_else(|| conflict("validation_dependency_metric_event_definition").into())
    }
    pub fn commit(&mut self, pending: Pending) {
        self.masks.extend(pending.masks);
        self.purposes = pending.purposes;
        self.original_chain = pending.original_chain;
        self.probability_chain = pending.probability_chain;
        self.mapping_hashes = Some(pending.mapping_hashes);
        self.pages += 1;
    }
}

pub(super) struct Page<'a> {
    pub source_hash: &'a str,
    pub ordinal: usize,
    pub original_hash: &'a str,
    pub probability_hash: &'a str,
    pub mapping_hashes: [String; 2],
    pub rows: &'a [ValidationEvaluationRow],
    pub scored: &'a [ValidationProbabilityEvaluationRow],
}
pub(super) struct Pending {
    masks: Vec<u16>,
    purposes: BTreeMap<Purpose, PurposeCounts>,
    original_chain: String,
    probability_chain: String,
    mapping_hashes: [String; 2],
}

pub(super) fn summarize(
    facts: &[&ValidationDependencyFacts],
    graph: &crate::domain::validation_dependency_graph::ValidationDependencyGraph,
    scopes: &crate::domain::validation_dependency_scopes::ValidationDependencyScopes,
    sources: &[SourceState],
    common: bool,
    tick: &mut impl FnMut() -> Result<()>,
) -> Result<(
    ValidationDependencyCohortCounts,
    Vec<ValidationDependencyCohortCounts>,
)> {
    use crate::domain::validation_dependency_scopes::{ValidationDependencyRowReference, counts};
    tick()?;
    if facts.len() != sources.len()
        || scopes.main_representatives.len() != sources.len()
        || scopes.source_test_representatives.len() != sources.len()
    {
        return Err(conflict("validation_dependency_metric_scope_sources").into());
    }
    let mut main_physical = [0usize; 9];
    let mut main_groups: [BTreeMap<usize, usize>; 9] = std::array::from_fn(|_| BTreeMap::new());
    let mut source_counts = Vec::with_capacity(sources.len());
    for (source_index, (facts, source)) in facts.iter().zip(sources).enumerate() {
        tick()?;
        let mapping = graph
            .source_groups
            .get(&source.source_hash)
            .filter(|m| m.len() == facts.groups.len())
            .ok_or_else(|| conflict("validation_dependency_metric_scope_groups"))?;
        if facts.rows.len() != source.masks.len()
            || facts.rows.len() != scopes.main_representatives[source_index].len()
            || facts.rows.len() != scopes.source_test_representatives[source_index].len()
        {
            return Err(conflict("validation_dependency_metric_scope_rows").into());
        }
        let mut physical = [0usize; 9];
        let mut groups: [BTreeMap<usize, usize>; 9] = std::array::from_fn(|_| BTreeMap::new());
        for (ordinal, (row, mask)) in facts.rows.iter().zip(&source.masks).enumerate() {
            tick()?;
            if row.ordinal != ordinal || mask & !511 != 0 {
                return Err(conflict("validation_dependency_metric_scope_mask").into());
            }
            let group = *mapping
                .get(row.combined_group)
                .filter(|g| **g < graph.groups.len())
                .ok_or_else(|| conflict("validation_dependency_metric_scope_group"))?;
            let local = scopes.source_test_representatives[source_index][ordinal];
            let main = scopes.main_representatives[source_index][ordinal];
            for (i, cohort) in ValidationDependencyCohort::ALL.into_iter().enumerate() {
                tick()?;
                if !cohort.selected(*mask) {
                    continue;
                }
                if cohort.common() && !common {
                    return Err(conflict("validation_dependency_metric_detector_common").into());
                }
                if let Some(first) = local {
                    physical[i] += 1;
                    if first == ordinal {
                        *groups[i].entry(group).or_default() += 1;
                    }
                }
                if let Some(first) = main {
                    main_physical[i] += 1;
                    if first
                        == (ValidationDependencyRowReference {
                            source_index,
                            ordinal,
                        })
                    {
                        *main_groups[i].entry(group).or_default() += 1;
                    }
                }
            }
        }
        let mut output = BTreeMap::new();
        for (i, (cohort, groups)) in ValidationDependencyCohort::ALL
            .into_iter()
            .zip(groups)
            .enumerate()
        {
            tick()?;
            if !cohort.common() || common {
                output.insert(cohort, counts(physical[i], groups, tick)?);
            }
        }
        source_counts.push(output);
    }
    let mut main_counts = BTreeMap::new();
    for (i, (cohort, groups)) in ValidationDependencyCohort::ALL
        .into_iter()
        .zip(main_groups)
        .enumerate()
    {
        tick()?;
        if !cohort.common() || common {
            main_counts.insert(cohort, counts(main_physical[i], groups, tick)?);
        }
    }
    tick()?;
    Ok((main_counts, source_counts))
}
