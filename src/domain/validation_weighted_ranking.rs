//! Complete original score order reused for whole-group AP; actual source authority is separate.
use super::{
    comparison_trigger::ComparisonTriggerPolicy,
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::{conflict, encoded_size},
    state_numeric::number,
    validation_bootstrap::{ValidationBootstrapDraw, ValidationBootstrapGroups},
    validation_ranking::{
        ValidationAveragePrecision, ValidationRankingClasses, ValidationRankingDirection,
        ValidationRankingStatus, exact::ApSum, validation_ranking_direction,
    },
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;

const VERSION: &str = "m4-validation-weighted-ranking-v1";
const SCRATCH: usize = 128 * 1024;

/// Every original eligible representative, not a sample selected by the bootstrap draw.
pub struct ValidationWeightedRankingRow<'a> {
    pub ordinal: usize,
    pub group_index: usize,
    pub score: &'a str,
    pub positive: bool,
}
struct Parsed {
    ordinal: usize,
    group_index: usize,
    score: Decimal,
    positive: bool,
}
#[derive(Debug, Serialize)]
struct Sample {
    ordinal: usize,
    group_index: usize,
    positive: bool,
}
#[derive(Debug, Serialize)]
struct Tie {
    score: String,
    start: usize,
    end: usize,
}

#[derive(Debug, Serialize)]
pub struct ValidationPreparedWeightedRanking {
    version: &'static str,
    groups_hash: String,
    group_count: usize,
    original_policy: ComparisonTriggerPolicy,
    direction: Option<ValidationRankingDirection>,
    samples: Vec<Sample>,
    ties: Vec<Tie>,
    rows_hash: String,
    ties_hash: String,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationPreparedWeightedRanking {
    pub(super) fn groups_hash(&self) -> &str {
        &self.groups_hash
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
    pub fn original_samples(&self) -> usize {
        self.samples.len()
    }
    pub fn original_score_groups(&self) -> usize {
        self.ties.len()
    }
    pub fn direction(&self) -> Option<ValidationRankingDirection> {
        self.direction
    }
}

fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete weighted ranking exceeds its shared registered budget",
    )
}
fn budget(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, p| {
        n.checked_add(*p)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_weighted_ranking_bytes"))
    })
}
fn allocation(n: usize, size: usize) -> Result<usize> {
    n.checked_mul(size)
        .ok_or_else(|| capacity("validation_weighted_ranking_bytes"))
}
struct Visits<'a, E> {
    used: usize,
    check: &'a (dyn Fn() -> std::result::Result<(), E> + Sync),
}
impl<E: From<DomainError>> Visits<'_, E> {
    fn tick(&mut self) -> std::result::Result<(), E> {
        (self.check)()?;
        self.used = self
            .used
            .checked_add(1)
            .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
            .ok_or_else(|| capacity("validation_weighted_ranking_visits"))?;
        Ok(())
    }
}
fn chain<E: From<DomainError>, T: Serialize>(
    stage: &str,
    items: &[T],
    visits: &mut Visits<'_, E>,
) -> std::result::Result<String, E> {
    let mut root = content_hash(&(VERSION, stage, items.len()))?;
    for (i, chunk) in items
        .chunks(ValidationRules::baseline().batch_size)
        .enumerate()
    {
        visits.tick()?;
        root = content_hash(&(VERSION, stage, &root, i, chunk))?;
    }
    Ok(root)
}

/// Sort once, preserving every original digit and the original event direction.
/// A complete mathematical frame does not grant original-page or Test qualification.
pub fn prepare_validation_weighted_ranking<E: From<DomainError>>(
    frame: &ValidationBootstrapGroups,
    policy: &ComparisonTriggerPolicy,
    rows: &[ValidationWeightedRankingRow<'_>],
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationPreparedWeightedRanking, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if rows.len() != frame.selected_rows() || previous_visits < frame.reference_visits() {
        return Err(conflict("validation_weighted_ranking_complete_rows").into());
    }
    if previous_visits > rules.maximum_visits {
        return Err(capacity("validation_weighted_ranking_visits").into());
    }
    let direction = validation_ranking_direction(policy);
    if direction.is_none() && !rows.is_empty() {
        return Err(conflict("validation_weighted_ranking_event").into());
    }
    let input_bytes = rows.iter().try_fold(std::mem::size_of_val(rows), |n, r| {
        n.checked_add(r.score.len())
            .ok_or_else(|| capacity("validation_weighted_ranking_bytes"))
    })?;
    let policy_bytes = encoded_size(policy, rules.maximum_frozen_bytes)?;
    let count = rows.len();
    // Native sorting/output allocations coexist. Canonical Decimal strings need at most64 bytes.
    // Hashes below use128-row chunks, never a JSON tree of the full score population.
    let held = budget(&[
        reserved,
        frame.retained_bytes(),
        input_bytes,
        policy_bytes,
        policy_bytes,
        policy_bytes,
        allocation(count, std::mem::size_of::<Parsed>())?,
        allocation(frame.groups().len(), std::mem::size_of::<usize>())?,
        rules.maximum_total_samples / 8,
        SCRATCH,
        SCRATCH,
    ])?;
    let mut visits = Visits {
        used: previous_visits,
        check,
    };
    let mut seen = vec![0u64; rules.maximum_total_samples / 64];
    let mut counts = vec![0usize; frame.groups().len()];
    let mut parsed = Vec::with_capacity(count);
    for row in rows {
        visits.tick()?;
        if row.ordinal >= rules.maximum_total_samples {
            return Err(conflict("validation_weighted_ranking_ordinal").into());
        }
        let bit = 1u64 << (row.ordinal % 64);
        if seen[row.ordinal / 64] & bit != 0 {
            return Err(conflict("validation_weighted_ranking_duplicate").into());
        }
        let selected = counts
            .get_mut(row.group_index)
            .ok_or_else(|| conflict("validation_weighted_ranking_group"))?;
        if *selected >= frame.groups()[row.group_index].selected_rows {
            return Err(conflict("validation_weighted_ranking_group_rows").into());
        }
        let score = number(row.score)?.normalize();
        seen[row.ordinal / 64] |= bit;
        *selected += 1;
        parsed.push(Parsed {
            ordinal: row.ordinal,
            group_index: row.group_index,
            score,
            positive: row.positive,
        });
    }
    for (actual, group) in counts.iter().zip(frame.groups()) {
        visits.tick()?;
        if *actual != group.selected_rows {
            return Err(conflict("validation_weighted_ranking_group_rows").into());
        }
    }
    drop(seen);
    drop(counts);
    check()?;
    parsed.sort_unstable_by(|a, b| {
        let scores = match direction {
            Some(ValidationRankingDirection::LowerPositive) => a.score.cmp(&b.score),
            _ => b.score.cmp(&a.score),
        };
        scores.then_with(|| a.ordinal.cmp(&b.ordinal))
    });
    check()?;
    let mut tie_count = 0;
    for (i, row) in parsed.iter().enumerate() {
        visits.tick()?;
        tie_count += usize::from(i == 0 || parsed[i - 1].score != row.score);
    }
    budget(&[
        held,
        allocation(count, std::mem::size_of::<Sample>())?,
        allocation(tie_count, std::mem::size_of::<Tie>() + 64)?,
    ])?;
    let mut samples = Vec::with_capacity(count);
    let mut ties: Vec<Tie> = Vec::with_capacity(tie_count);
    let mut previous = None;
    for row in parsed {
        visits.tick()?;
        if previous != Some(row.score) {
            ties.push(Tie {
                score: row.score.normalize().to_string(),
                start: samples.len(),
                end: samples.len(),
            });
            previous = Some(row.score);
        }
        samples.push(Sample {
            ordinal: row.ordinal,
            group_index: row.group_index,
            positive: row.positive,
        });
        ties.last_mut().expect("nonempty score group").end = samples.len();
    }
    let rows_hash = chain("rows", &samples, &mut visits)?;
    let ties_hash = chain("ties", &ties, &mut visits)?;
    let content_hash = content_hash(&(
        VERSION,
        frame.content_hash(),
        frame.groups().len(),
        policy,
        direction,
        &rows_hash,
        &ties_hash,
        samples.len(),
        ties.len(),
    ))?;
    let string_bytes = ties.iter().try_fold(0usize, |n, t| {
        n.checked_add(t.score.capacity())
            .ok_or_else(|| capacity("validation_weighted_ranking_bytes"))
    })?;
    let retained = budget(&[
        allocation(samples.capacity(), std::mem::size_of::<Sample>())?,
        allocation(ties.capacity(), std::mem::size_of::<Tie>())?,
        string_bytes,
        policy_bytes,
        SCRATCH,
    ])?;
    budget(&[
        reserved,
        frame.retained_bytes(),
        input_bytes,
        retained,
        SCRATCH,
    ])?;
    visits.tick()?;
    Ok(ValidationPreparedWeightedRanking {
        version: VERSION,
        groups_hash: frame.content_hash().into(),
        group_count: frame.groups().len(),
        original_policy: policy.clone(),
        direction,
        samples,
        ties,
        rows_hash,
        ties_hash,
        content_hash,
        retained,
        reference_visits: visits.used,
    })
}

#[derive(Debug, Serialize)]
pub struct ValidationWeightedRankingResult {
    version: &'static str,
    input_hash: String,
    replicate_id: Option<String>,
    draw_hash: Option<String>,
    pub direction: Option<ValidationRankingDirection>,
    pub status: ValidationRankingStatus,
    pub classes: ValidationRankingClasses,
    pub original_samples: usize,
    pub eligible_samples: u64,
    pub positive_samples: u64,
    pub negative_samples: u64,
    pub active_score_groups: usize,
    pub average_precision: Option<ValidationAveragePrecision>,
    pub numerical_error: Option<DomainError>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationWeightedRankingResult {
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
}
fn add_count(total: &mut u64, weight: u64) -> Result<()> {
    let maximum = (ValidationRules::baseline().maximum_total_samples as u64).pow(2);
    *total = total
        .checked_add(weight)
        .filter(|n| *n <= maximum)
        .ok_or_else(|| capacity("validation_weighted_ranking_count"))?;
    Ok(())
}

/// Original all-one point or one immutable draw. Keeps a compact result, not an expanded PR curve.
pub fn calculate_validation_weighted_ranking<E: From<DomainError>>(
    input: &ValidationPreparedWeightedRanking,
    draw: Option<&ValidationBootstrapDraw>,
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationWeightedRankingResult, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if previous_visits < input.reference_visits
        || draw.is_some_and(|d| previous_visits < d.cumulative_visits())
    {
        return Err(conflict("validation_weighted_ranking_visit_prefix").into());
    }
    if previous_visits > rules.maximum_visits {
        return Err(capacity("validation_weighted_ranking_visits").into());
    }
    if draw.is_some_and(|d| {
        d.groups_hash() != input.groups_hash || d.weights().len() != input.group_count
    }) {
        return Err(conflict("validation_weighted_ranking_draw").into());
    }
    let held = budget(&[
        reserved,
        input.retained,
        draw.map_or(0, |d| d.retained_bytes()),
        SCRATCH,
    ])?;
    let mut visits = Visits {
        used: previous_visits,
        check,
    };
    let weight = |r: &Sample| draw.map_or(1u64, |d| u64::from(d.weights()[r.group_index]));
    let (mut total, mut positives) = (0, 0);
    for row in &input.samples {
        visits.tick()?;
        let w = weight(row);
        add_count(&mut total, w)?;
        if row.positive {
            add_count(&mut positives, w)?;
        }
    }
    if draw.is_some_and(|d| d.weighted_rows() != total) {
        return Err(conflict("validation_weighted_ranking_denominator").into());
    }
    let mut ap = ApSum::new();
    let (mut seen, mut tp, mut active_score_groups) = (0, 0, 0);
    let mut numerical_error = None;
    for tie in &input.ties {
        visits.tick()?;
        let (mut block_total, mut block_positive) = (0, 0);
        for row in &input.samples[tie.start..tie.end] {
            visits.tick()?;
            let w = weight(row);
            add_count(&mut block_total, w)?;
            if row.positive {
                add_count(&mut block_positive, w)?;
            }
        }
        if block_total == 0 {
            continue;
        }
        active_score_groups += 1;
        add_count(&mut seen, block_total)?;
        add_count(&mut tp, block_positive)?;
        if positives > 0 && numerical_error.is_none() {
            // Counts <=N*G<=2^36, so both products <=2^72 fit u128 exactly.
            if let Err(error) = ap.add_weighted(
                u128::from(block_positive) * u128::from(tp),
                u128::from(positives) * u128::from(seen),
            ) {
                numerical_error = Some(error);
            }
        }
    }
    if seen != total || tp != positives {
        return Err(conflict("validation_weighted_ranking_complete_ties").into());
    }
    let average_precision = if positives > 0 && numerical_error.is_none() {
        match ap.finish() {
            Ok(value) => Some(value),
            Err(error) => {
                numerical_error = Some(error);
                None
            }
        }
    } else {
        None
    };
    use ValidationRankingStatus::*;
    let status = if input.direction.is_none() {
        NotApplicable
    } else if total == 0 {
        NoEligibleSamples
    } else if positives == 0 {
        NoPositiveSamples
    } else if numerical_error.is_some()
        || average_precision
            .as_ref()
            .is_some_and(|v| v.error.is_some())
    {
        NumericalFailure
    } else {
        Scored
    };
    let mut result = ValidationWeightedRankingResult {
        version: VERSION,
        input_hash: input.content_hash.clone(),
        replicate_id: draw.map(|d| d.replicate_id().into()),
        draw_hash: draw.map(|d| d.content_hash().into()),
        direction: input.direction,
        status,
        classes: match (positives, total - positives) {
            (0, 0) => ValidationRankingClasses::Empty,
            (0, _) => ValidationRankingClasses::NegativeOnly,
            (_, 0) => ValidationRankingClasses::PositiveOnly,
            _ => ValidationRankingClasses::Both,
        },
        original_samples: input.samples.len(),
        eligible_samples: total,
        positive_samples: positives,
        negative_samples: total - positives,
        active_score_groups,
        average_precision,
        numerical_error,
        content_hash: String::new(),
        retained: 0,
        reference_visits: 0,
    };
    let encoded = encoded_size(&result, rules.maximum_frozen_bytes)?;
    budget(&[held, encoded, encoded, encoded])?;
    visits.tick()?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = budget(&[encoded_size(&result, rules.maximum_frozen_bytes)?, SCRATCH])?;
    result.reference_visits = visits.used;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_weighted_ranking_tests.rs"]
mod tests;
