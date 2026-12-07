//! Sparse whole-group reliability statistics over complete original eligible representatives.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::{conflict, encoded_size},
    state_numeric::divide,
    validation_bootstrap::{ValidationBootstrapDraw, ValidationBootstrapGroups},
    validation_reliability::{ValidationReliabilityStatus, probability_units},
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;

const VERSION: &str = "m4-validation-weighted-reliability-v1";
const UNIT: u128 = 1_000_000_000_000;
const SCRATCH: usize = 128 * 1024;

/// Mathematical eligible rows only; original source/calibrator qualification is separate.
pub struct ValidationWeightedReliabilityRow<'a> {
    pub ordinal: usize,
    pub group_index: usize,
    pub probability: &'a str,
    pub positive: bool,
}
#[derive(Serialize)]
struct Parsed {
    ordinal: usize,
    group_index: usize,
    units: u64,
    positive: bool,
}
impl Parsed {
    fn bin(&self) -> usize {
        (u128::from(self.units) / (UNIT / 10)).min(9) as usize
    }
}
#[derive(Debug, Serialize)]
struct GroupBin {
    group_index: usize,
    bin: usize,
    count: u64,
    positive: u64,
    // Original rows only: N*10^12 < 2^58, within u64 before group weights.
    sum_units: u64,
}
#[derive(Debug, Serialize)]
pub struct ValidationPreparedWeightedReliability {
    version: &'static str,
    groups_hash: String,
    group_count: usize,
    event_defined: bool,
    original_samples: usize,
    rows_hash: String,
    bins_hash: String,
    bins: Vec<GroupBin>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationPreparedWeightedReliability {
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
        self.original_samples
    }
    pub fn occupied_group_bins(&self) -> usize {
        self.bins.len()
    }
}
fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "weighted reliability exceeds its shared registered budget",
    )
}
fn budget(parts: &[usize]) -> Result<usize> {
    let limit = ValidationRules::baseline().maximum_frozen_bytes;
    parts.iter().try_fold(0usize, |n, p| {
        n.checked_add(*p)
            .filter(|n| *n <= limit)
            .ok_or_else(|| capacity("validation_weighted_reliability_bytes"))
    })
}
fn allocation(n: usize, size: usize) -> Result<usize> {
    n.checked_mul(size)
        .ok_or_else(|| capacity("validation_weighted_reliability_bytes"))
}
struct Visits<'a, E> {
    used: usize,
    maximum: usize,
    check: &'a (dyn Fn() -> std::result::Result<(), E> + Sync),
}
impl<E: From<DomainError>> Visits<'_, E> {
    fn tick(&mut self) -> std::result::Result<(), E> {
        (self.check)()?;
        self.used = self
            .used
            .checked_add(1)
            .filter(|n| *n <= self.maximum)
            .ok_or_else(|| capacity("validation_weighted_reliability_visits"))?;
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

pub fn prepare_validation_weighted_reliability<E: From<DomainError>>(
    frame: &ValidationBootstrapGroups,
    event_defined: bool,
    rows: &[ValidationWeightedReliabilityRow<'_>],
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationPreparedWeightedReliability, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if rows.len() != frame.selected_rows()
        || previous_visits < frame.reference_visits()
        || (!event_defined && !rows.is_empty())
    {
        return Err(conflict("validation_weighted_reliability_complete_rows").into());
    }
    if previous_visits > rules.maximum_visits {
        return Err(capacity("validation_weighted_reliability_visits").into());
    }
    let input_bytes = rows.iter().try_fold(std::mem::size_of_val(rows), |n, r| {
        n.checked_add(r.probability.len())
            .ok_or_else(|| capacity("validation_weighted_reliability_bytes"))
    })?;
    let held = budget(&[
        reserved,
        frame.retained_bytes(),
        input_bytes,
        allocation(rows.len(), std::mem::size_of::<Parsed>())?,
        allocation(frame.groups().len(), std::mem::size_of::<usize>())?,
        SCRATCH,
        SCRATCH,
    ])?;
    let mut visits = Visits {
        used: previous_visits,
        maximum: rules.maximum_visits,
        check,
    };
    let mut counts = vec![0usize; frame.groups().len()];
    let mut parsed = Vec::with_capacity(rows.len());
    let mut last = None;
    for row in rows {
        visits.tick()?;
        if row.ordinal >= rules.maximum_total_samples || last.is_some_and(|v| v >= row.ordinal) {
            return Err(conflict("validation_weighted_reliability_order").into());
        }
        let count = counts
            .get_mut(row.group_index)
            .ok_or_else(|| conflict("validation_weighted_reliability_group"))?;
        if *count >= frame.groups()[row.group_index].selected_rows {
            return Err(conflict("validation_weighted_reliability_group_rows").into());
        }
        let units = probability_units(row.probability)?;
        parsed.push(Parsed {
            ordinal: row.ordinal,
            group_index: row.group_index,
            units,
            positive: row.positive,
        });
        *count += 1;
        last = Some(row.ordinal);
    }
    for (actual, group) in counts.iter().zip(frame.groups()) {
        visits.tick()?;
        if *actual != group.selected_rows {
            return Err(conflict("validation_weighted_reliability_group_rows").into());
        }
    }
    drop(counts);
    let rows_hash = chain("original_rows", &parsed, &mut visits)?;
    check()?;
    parsed.sort_unstable_by_key(|r| (r.group_index, r.bin()));
    check()?;
    let mut occupied = 0;
    for (i, row) in parsed.iter().enumerate() {
        visits.tick()?;
        occupied += usize::from(
            i == 0
                || (parsed[i - 1].group_index, parsed[i - 1].bin()) != (row.group_index, row.bin()),
        );
    }
    budget(&[held, allocation(occupied, std::mem::size_of::<GroupBin>())?])?;
    let mut bins: Vec<GroupBin> = Vec::with_capacity(occupied);
    for row in parsed {
        visits.tick()?;
        let index = row.bin();
        if bins
            .last()
            .is_none_or(|b| b.group_index != row.group_index || b.bin != index)
        {
            bins.push(GroupBin {
                group_index: row.group_index,
                bin: index,
                count: 0,
                positive: 0,
                sum_units: 0,
            });
        }
        let bin = bins.last_mut().expect("nonempty group bin");
        bin.count += 1;
        bin.positive += u64::from(row.positive);
        bin.sum_units = bin
            .sum_units
            .checked_add(row.units)
            .ok_or_else(|| capacity("validation_weighted_reliability_units"))?;
    }
    let bins_hash = chain("group_bins", &bins, &mut visits)?;
    let content_hash = content_hash(&(
        VERSION,
        frame.content_hash(),
        event_defined,
        rows.len(),
        &rows_hash,
        &bins_hash,
    ))?;
    let retained = budget(&[
        allocation(bins.capacity(), std::mem::size_of::<GroupBin>())?,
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
    Ok(ValidationPreparedWeightedReliability {
        version: VERSION,
        groups_hash: frame.content_hash().into(),
        group_count: frame.groups().len(),
        event_defined,
        original_samples: rows.len(),
        rows_hash,
        bins_hash,
        bins,
        content_hash,
        retained,
        reference_visits: visits.used,
    })
}

#[derive(Default, Clone, Copy)]
struct WideBin {
    count: u64,
    positive: u64,
    sum_units: u128,
}
impl WideBin {
    fn add(&mut self, bin: &GroupBin, weight: u64, maximum: u64) -> Result<()> {
        let count = bin
            .count
            .checked_mul(weight)
            .and_then(|n| self.count.checked_add(n))
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity("validation_weighted_reliability_count"))?;
        let positive = bin
            .positive
            .checked_mul(weight)
            .and_then(|n| self.positive.checked_add(n))
            .filter(|n| *n <= count)
            .ok_or_else(|| capacity("validation_weighted_reliability_count"))?;
        let sum_units = u128::from(bin.sum_units)
            .checked_mul(u128::from(weight))
            .and_then(|n| self.sum_units.checked_add(n))
            .filter(|n| *n <= u128::from(count) * UNIT)
            .ok_or_else(|| capacity("validation_weighted_reliability_units"))?;
        *self = Self {
            count,
            positive,
            sum_units,
        };
        Ok(())
    }
}
#[derive(Debug, Serialize)]
pub struct ValidationWeightedReliabilityBin {
    pub lower: String,
    pub upper: String,
    pub upper_inclusive: bool,
    pub eligible_samples: u64,
    pub positive: u64,
    pub eligible_probability_sum: String,
    pub mean_probability: Option<String>,
    pub event_rate: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct ValidationWeightedReliabilityResult {
    version: &'static str,
    input_hash: String,
    replicate_id: Option<String>,
    draw_hash: Option<String>,
    pub event_defined: bool,
    pub status: ValidationReliabilityStatus,
    pub original_samples: usize,
    pub eligible_samples: u64,
    pub positive_samples: u64,
    pub negative_samples: u64,
    pub bins: [ValidationWeightedReliabilityBin; 10],
    pub absolute_deviation_sum: String,
    pub ece: Option<String>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationWeightedReliabilityResult {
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
// Only bounded accumulated units (<2^76) or counts (<=2^36) reach these conversions.
fn exact(units: u128) -> String {
    Decimal::from_i128_with_scale(units as i128, 12)
        .normalize()
        .to_string()
}
fn ratio(n: u128, d: u128) -> Result<Option<String>> {
    if d == 0 {
        return Ok(None);
    }
    Ok(Some(
        divide(
            Decimal::from_i128_with_scale(n as i128, 0),
            Decimal::from_i128_with_scale(d as i128, 0),
        )?
        .normalize()
        .to_string(),
    ))
}

pub fn calculate_validation_weighted_reliability<E: From<DomainError>>(
    input: &ValidationPreparedWeightedReliability,
    draw: Option<&ValidationBootstrapDraw>,
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationWeightedReliabilityResult, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if previous_visits < input.reference_visits
        || draw.is_some_and(|d| previous_visits < d.cumulative_visits())
    {
        return Err(conflict("validation_weighted_reliability_visit_prefix").into());
    }
    if previous_visits > rules.maximum_visits {
        return Err(capacity("validation_weighted_reliability_visits").into());
    }
    if draw.is_some_and(|d| {
        d.groups_hash() != input.groups_hash || d.weights().len() != input.group_count
    }) {
        return Err(conflict("validation_weighted_reliability_draw").into());
    }
    let held = budget(&[
        reserved,
        input.retained,
        draw.map_or(0, |d| d.retained_bytes()),
        SCRATCH,
    ])?;
    let mut visits = Visits {
        used: previous_visits,
        maximum: rules.maximum_visits,
        check,
    };
    let maximum = (rules.maximum_total_samples as u64).pow(2);
    let mut wide = [WideBin::default(); 10];
    for bin in &input.bins {
        visits.tick()?;
        wide[bin.bin].add(
            bin,
            draw.map_or(1, |d| u64::from(d.weights()[bin.group_index])),
            maximum,
        )?;
    }
    let (mut count, mut positive, mut deviation) = (0u64, 0u64, 0u128);
    let mut bins = Vec::with_capacity(10);
    for (i, bin) in wide.into_iter().enumerate() {
        visits.tick()?;
        count = count
            .checked_add(bin.count)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity("validation_weighted_reliability_count"))?;
        positive = positive
            .checked_add(bin.positive)
            .filter(|n| *n <= count)
            .ok_or_else(|| capacity("validation_weighted_reliability_count"))?;
        deviation = deviation
            .checked_add(bin.sum_units.abs_diff(u128::from(bin.positive) * UNIT))
            .filter(|n| *n <= u128::from(count) * UNIT)
            .ok_or_else(|| capacity("validation_weighted_reliability_units"))?;
        bins.push(ValidationWeightedReliabilityBin {
            lower: exact(i as u128 * (UNIT / 10)),
            upper: exact((i + 1) as u128 * (UNIT / 10)),
            upper_inclusive: i == 9,
            eligible_samples: bin.count,
            positive: bin.positive,
            eligible_probability_sum: exact(bin.sum_units),
            mean_probability: ratio(bin.sum_units, u128::from(bin.count) * UNIT)?,
            event_rate: ratio(u128::from(bin.positive), u128::from(bin.count))?,
        });
    }
    if draw.is_some_and(|d| d.weighted_rows() != count)
        || (draw.is_none() && count != input.original_samples as u64)
    {
        return Err(conflict("validation_weighted_reliability_denominator").into());
    }
    let mut result = ValidationWeightedReliabilityResult {
        version: VERSION,
        input_hash: input.content_hash.clone(),
        replicate_id: draw.map(|d| d.replicate_id().into()),
        draw_hash: draw.map(|d| d.content_hash().into()),
        event_defined: input.event_defined,
        status: if !input.event_defined {
            ValidationReliabilityStatus::NotApplicable
        } else if count == 0 {
            ValidationReliabilityStatus::NoSamples
        } else {
            ValidationReliabilityStatus::Scored
        },
        original_samples: input.original_samples,
        eligible_samples: count,
        positive_samples: positive,
        negative_samples: count - positive,
        bins: bins.try_into().expect("fixed ten bins"),
        absolute_deviation_sum: exact(deviation),
        ece: ratio(deviation, u128::from(count) * UNIT)?,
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
#[path = "validation_weighted_reliability_tests.rs"]
mod tests;
