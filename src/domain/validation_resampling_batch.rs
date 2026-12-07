//! Fixed complete mathematical batches. Actual persisted input and ownership remain separate.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::conflict,
    validation_bootstrap::{
        ValidationBootstrapDraw, ValidationBootstrapGroups, draw_bootstrap_replicate,
    },
    validation_rules::ValidationRules,
    validation_weighted_additive::{
        ValidationPreparedAdditive, ValidationWeightedAdditiveResult, calculate_validation_additive,
    },
    validation_weighted_ranking::{
        ValidationPreparedWeightedRanking, ValidationWeightedRankingResult,
        calculate_validation_weighted_ranking,
    },
    validation_weighted_reliability::{
        ValidationPreparedWeightedReliability, ValidationWeightedReliabilityResult,
        calculate_validation_weighted_reliability,
    },
};
use serde::Serialize;

const VERSION: &str = "m4-validation-resampling-batch-v1";
const SCRATCH: usize = 128 * 1024;
const ENTRY_METADATA: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationResamplingKind {
    Additive,
    Ranking,
    Reliability,
}
/// One complete metric cohort. Additive input already contains both sides when paired.
#[derive(Clone, Copy)]
pub enum ValidationResamplingInput<'a> {
    Additive(&'a ValidationPreparedAdditive),
    Ranking(&'a ValidationPreparedWeightedRanking),
    Reliability(&'a ValidationPreparedWeightedReliability),
}
impl ValidationResamplingInput<'_> {
    pub(super) fn kind(self) -> ValidationResamplingKind {
        match self {
            Self::Additive(_) => ValidationResamplingKind::Additive,
            Self::Ranking(_) => ValidationResamplingKind::Ranking,
            Self::Reliability(_) => ValidationResamplingKind::Reliability,
        }
    }
    pub(super) fn groups_hash(&self) -> &str {
        match self {
            Self::Additive(v) => v.groups_hash(),
            Self::Ranking(v) => v.groups_hash(),
            Self::Reliability(v) => v.groups_hash(),
        }
    }
    pub(super) fn content_hash(&self) -> &str {
        match self {
            Self::Additive(v) => v.content_hash(),
            Self::Ranking(v) => v.content_hash(),
            Self::Reliability(v) => v.content_hash(),
        }
    }
    pub(super) fn retained_bytes(self) -> usize {
        match self {
            Self::Additive(v) => v.retained_bytes(),
            Self::Ranking(v) => v.retained_bytes(),
            Self::Reliability(v) => v.retained_bytes(),
        }
    }
    pub(super) fn reference_visits(self) -> usize {
        match self {
            Self::Additive(v) => v.reference_visits(),
            Self::Ranking(v) => v.reference_visits(),
            Self::Reliability(v) => v.reference_visits(),
        }
    }
    pub(super) fn calculate<E: From<DomainError>>(
        self,
        draw: Option<&ValidationBootstrapDraw>,
        previous_visits: usize,
        reserved: usize,
        check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
    ) -> std::result::Result<ValidationResamplingStatistic, E> {
        Ok(match self {
            Self::Additive(v) => ValidationResamplingStatistic::Additive(Box::new(
                calculate_validation_additive(v, draw, previous_visits, reserved, check)?,
            )),
            Self::Ranking(v) => ValidationResamplingStatistic::Ranking(Box::new(
                calculate_validation_weighted_ranking(v, draw, previous_visits, reserved, check)?,
            )),
            Self::Reliability(v) => ValidationResamplingStatistic::Reliability(Box::new(
                calculate_validation_weighted_reliability(
                    v,
                    draw,
                    previous_visits,
                    reserved,
                    check,
                )?,
            )),
        })
    }
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", content = "statistics", rename_all = "snake_case")]
pub enum ValidationResamplingStatistic {
    Additive(Box<ValidationWeightedAdditiveResult>),
    Ranking(Box<ValidationWeightedRankingResult>),
    Reliability(Box<ValidationWeightedReliabilityResult>),
}
impl ValidationResamplingStatistic {
    pub(super) fn content_hash(&self) -> &str {
        match self {
            Self::Additive(v) => v.content_hash(),
            Self::Ranking(v) => v.content_hash(),
            Self::Reliability(v) => v.content_hash(),
        }
    }
    pub(super) fn retained_bytes(&self) -> usize {
        match self {
            Self::Additive(v) => v.retained_bytes(),
            Self::Ranking(v) => v.retained_bytes(),
            Self::Reliability(v) => v.retained_bytes(),
        }
    }
    pub(super) fn reference_visits(&self) -> usize {
        match self {
            Self::Additive(v) => v.reference_visits(),
            Self::Ranking(v) => v.reference_visits(),
            Self::Reliability(v) => v.reference_visits(),
        }
    }
}
#[derive(Debug, Serialize)]
pub struct ValidationResamplingEntry {
    replicate: usize,
    replicate_id: String,
    draw_hash: String,
    weighted_rows: u64,
    statistic: ValidationResamplingStatistic,
    content_hash: String,
}
impl ValidationResamplingEntry {
    pub fn replicate(&self) -> usize {
        self.replicate
    }
    pub fn replicate_id(&self) -> &str {
        &self.replicate_id
    }
    pub fn draw_hash(&self) -> &str {
        &self.draw_hash
    }
    pub fn weighted_rows(&self) -> u64 {
        self.weighted_rows
    }
    pub fn statistic(&self) -> &ValidationResamplingStatistic {
        &self.statistic
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}
/// Only a complete batch can be returned. Statistical failures stay inside its original entries.
#[derive(Debug, Serialize)]
pub struct ValidationResamplingBatch {
    version: &'static str,
    scope_hash: String,
    groups_hash: String,
    input_hash: String,
    kind: ValidationResamplingKind,
    seed: String,
    batch_index: usize,
    first_replicate: usize,
    next_replicate: usize,
    entries_hash: String,
    entries: Vec<ValidationResamplingEntry>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationResamplingBatch {
    pub(super) fn scope_hash(&self) -> &str {
        &self.scope_hash
    }
    pub(super) fn context_matches(
        &self,
        groups_hash: &str,
        input_hash: &str,
        kind: ValidationResamplingKind,
        seed: &str,
    ) -> bool {
        self.groups_hash == groups_hash
            && self.input_hash == input_hash
            && self.kind == kind
            && self.seed == seed
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
    pub fn batch_index(&self) -> usize {
        self.batch_index
    }
    pub fn first_replicate(&self) -> usize {
        self.first_replicate
    }
    pub fn next_replicate(&self) -> usize {
        self.next_replicate
    }
    pub fn entries(&self) -> &[ValidationResamplingEntry] {
        &self.entries
    }
}
fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete resampling batch exceeds its shared registered budget",
    )
}
fn bytes(parts: &[usize]) -> Result<usize> {
    let limit = ValidationRules::baseline().maximum_frozen_bytes;
    parts.iter().try_fold(0usize, |n, p| {
        n.checked_add(*p)
            .filter(|n| *n <= limit)
            .ok_or_else(|| capacity("validation_resampling_batch_bytes"))
    })
}
fn tick<E: From<DomainError>>(
    used: &mut usize,
    maximum: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<(), E> {
    check()?;
    *used = used
        .checked_add(1)
        .filter(|n| *n <= maximum)
        .ok_or_else(|| capacity("validation_resampling_batch_visits"))?;
    Ok(())
}

pub fn prepare_validation_resampling_batch<E: From<DomainError>>(
    groups: &ValidationBootstrapGroups,
    input: ValidationResamplingInput<'_>,
    seed: u64,
    batch_index: usize,
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationResamplingBatch, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if batch_index >= rules.bootstrap_replicates / rules.bootstrap_batch_size {
        return Err(conflict("validation_resampling_batch_index").into());
    }
    if input.groups_hash() != groups.content_hash() {
        return Err(conflict("validation_resampling_batch_frame").into());
    }
    if previous_visits < input.reference_visits() || previous_visits < groups.reference_visits() {
        return Err(conflict("validation_resampling_batch_visit_prefix").into());
    }
    if previous_visits > rules.maximum_visits {
        return Err(capacity("validation_resampling_batch_visits").into());
    }
    let vector_bytes =
        rules.bootstrap_batch_size * std::mem::size_of::<ValidationResamplingEntry>();
    let shared = bytes(&[reserved, SCRATCH, vector_bytes])?;
    bytes(&[shared, input.retained_bytes(), groups.retained_bytes()])?;
    let first_replicate = batch_index * rules.bootstrap_batch_size;
    let next_replicate = first_replicate + rules.bootstrap_batch_size;
    let mut visits = previous_visits;
    tick(&mut visits, rules.maximum_visits, check)?;
    let mut entries_hash = content_hash(&(VERSION, "entries", rules.bootstrap_batch_size))?;
    let mut entries = Vec::with_capacity(rules.bootstrap_batch_size);
    let mut retained_entries = 0;
    for replicate in first_replicate..next_replicate {
        // The draw owns the only weight vector and drops at this iteration's end.
        let draw = draw_bootstrap_replicate(
            groups,
            seed,
            replicate,
            visits,
            bytes(&[shared, input.retained_bytes(), retained_entries])?,
            check,
        )?;
        let statistic = input.calculate(
            Some(&draw),
            draw.cumulative_visits(),
            bytes(&[shared, groups.retained_bytes(), retained_entries])?,
            check,
        )?;
        visits = statistic.reference_visits();
        let next_retained = bytes(&[retained_entries, statistic.retained_bytes(), ENTRY_METADATA])?;
        bytes(&[
            shared,
            input.retained_bytes(),
            groups.retained_bytes(),
            draw.retained_bytes(),
            next_retained,
        ])?;
        tick(&mut visits, rules.maximum_visits, check)?;
        let entry_hash = content_hash(&(
            VERSION,
            replicate,
            draw.replicate_id(),
            draw.content_hash(),
            draw.weighted_rows(),
            statistic.content_hash(),
        ))?;
        entries_hash = content_hash(&(VERSION, &entries_hash, replicate, &entry_hash))?;
        entries.push(ValidationResamplingEntry {
            replicate,
            replicate_id: draw.replicate_id().into(),
            draw_hash: draw.content_hash().into(),
            weighted_rows: draw.weighted_rows(),
            statistic,
            content_hash: entry_hash,
        });
        retained_entries = next_retained;
    }
    tick(&mut visits, rules.maximum_visits, check)?;
    let seed = format!("{seed:016x}");
    let content_hash = content_hash(&(
        VERSION,
        groups.scope_hash(),
        groups.content_hash(),
        input.content_hash(),
        input.kind(),
        &seed,
        batch_index,
        first_replicate,
        next_replicate,
        &entries_hash,
        entries.len(),
    ))?;
    let retained = bytes(&[SCRATCH, vector_bytes, retained_entries])?;
    bytes(&[
        reserved,
        input.retained_bytes(),
        groups.retained_bytes(),
        retained,
    ])?;
    check()?;
    Ok(ValidationResamplingBatch {
        version: VERSION,
        scope_hash: groups.scope_hash().into(),
        groups_hash: groups.content_hash().into(),
        input_hash: input.content_hash().into(),
        kind: input.kind(),
        seed,
        batch_index,
        first_replicate,
        next_replicate,
        entries_hash,
        entries,
        content_hash,
        retained,
        reference_visits: visits,
    })
}

#[cfg(test)]
#[path = "validation_resampling_batch_tests.rs"]
mod tests;
