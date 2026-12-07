//! Original scalar contributions weighted by whole groups; mathematical data, not source authority.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::{conflict, encoded_size},
    state_numeric::{divide, number, product, store, sum},
    validation_bootstrap::{ValidationBootstrapDraw, ValidationBootstrapGroups},
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;

const VERSION: &str = "m4-validation-weighted-additive-v1";
const SCRATCH: usize = 128 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationAdditiveKind {
    AbsoluteError,
    SquaredError,
    Bias,
    Brier,
    LogLoss,
}

/// Numeric metric scope only; actual target and original sample eligibility remain separate.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct ValidationAdditiveSpec {
    pub kind: ValidationAdditiveKind,
    pub applicable: bool,
    pub paired: bool,
}
/// Already computed original Q12 contribution. Actual callers must bind original source/calibration.
#[derive(Clone, Copy, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ValidationAdditiveValue<'a> {
    Finite { value: &'a str },
    PositiveInfinity,
    NumericalFailure { error: &'a DomainError },
    NotApplicable,
}
#[derive(Serialize)]
pub struct ValidationAdditiveRow<'a> {
    pub ordinal: usize,
    /// Canonical whole-group position in the immutable bootstrap frame.
    pub group_index: usize,
    pub candidate: ValidationAdditiveValue<'a>,
    pub baseline: Option<ValidationAdditiveValue<'a>>,
}
#[derive(Clone, Debug, Serialize)]
pub struct ValidationAdditiveFailure {
    pub group_index: Option<usize>,
    pub ordinal: Option<usize>,
    pub error: DomainError,
}
#[derive(Default)]
struct BuildingScalar {
    finite: usize,
    infinite: usize,
    failed: usize,
    not_applicable: usize,
    sum: Decimal,
    first_infinite: Option<usize>,
    first_failure: Option<ValidationAdditiveFailure>,
    aggregate_failure: Option<ValidationAdditiveFailure>,
}
#[derive(Debug, Serialize)]
struct GroupScalar {
    finite: usize,
    infinite: usize,
    failed: usize,
    not_applicable: usize,
    finite_sum: Option<String>,
    first_infinite: Option<usize>,
    first_failure: Option<ValidationAdditiveFailure>,
    aggregate_failure: Option<ValidationAdditiveFailure>,
}
impl BuildingScalar {
    fn freeze(self) -> GroupScalar {
        GroupScalar {
            finite: self.finite,
            infinite: self.infinite,
            failed: self.failed,
            not_applicable: self.not_applicable,
            finite_sum: self
                .aggregate_failure
                .is_none()
                .then(|| self.sum.normalize().to_string()),
            first_infinite: self.first_infinite,
            first_failure: self.first_failure,
            aggregate_failure: self.aggregate_failure,
        }
    }
}
#[derive(Debug, Serialize)]
struct Group {
    selected_rows: usize,
    candidate: GroupScalar,
    baseline: Option<GroupScalar>,
}
#[derive(Debug, Serialize)]
pub struct ValidationPreparedAdditive {
    version: &'static str,
    groups_hash: String,
    kind: ValidationAdditiveKind,
    applicable: bool,
    paired: bool,
    input_hash: String,
    groups: Vec<Group>,
    // Full original row order; this total is not an additional bootstrap group.
    original: Group,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationPreparedAdditive {
    pub(super) fn kind(&self) -> ValidationAdditiveKind {
        self.kind
    }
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
}
fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "weighted original statistics exceed the registered shared budget",
    )
}
fn budget(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, p| {
        n.checked_add(*p)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_weighted_bytes"))
    })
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
            .ok_or_else(|| capacity("validation_weighted_visits"))?;
        Ok(())
    }
}
fn numeric(error: DomainError) -> DomainError {
    DomainError::new(
        "numerical_failure",
        "validation_weighted_arithmetic",
        &error.reason,
    )
}
fn witness(
    group_index: usize,
    ordinal: Option<usize>,
    error: DomainError,
) -> ValidationAdditiveFailure {
    ValidationAdditiveFailure {
        group_index: Some(group_index),
        ordinal,
        error,
    }
}
fn observe(
    state: &mut BuildingScalar,
    row: &ValidationAdditiveRow<'_>,
    value: ValidationAdditiveValue<'_>,
    kind: ValidationAdditiveKind,
    applicable: bool,
) -> Result<()> {
    use ValidationAdditiveValue::*;
    if !applicable {
        if !matches!(value, NotApplicable) {
            return Err(conflict("validation_weighted_applicability"));
        }
        state.not_applicable += 1;
        return Ok(());
    }
    match value {
        NotApplicable => return Err(conflict("validation_weighted_applicability")),
        PositiveInfinity => {
            if kind != ValidationAdditiveKind::LogLoss {
                return Err(conflict("validation_weighted_infinity"));
            }
            state.infinite += 1;
            state.first_infinite.get_or_insert(row.ordinal);
        }
        NumericalFailure { error } => {
            if error.code != "numerical_failure" {
                return Err(conflict("validation_weighted_numeric_failure"));
            }
            state.failed += 1;
            state
                .first_failure
                .get_or_insert_with(|| witness(row.group_index, Some(row.ordinal), error.clone()));
        }
        Finite { value } => {
            let value = number(value)?.normalize();
            if value.scale() > 12
                || (kind != ValidationAdditiveKind::Bias && value < Decimal::ZERO)
                || (kind == ValidationAdditiveKind::Brier && value > Decimal::ONE)
            {
                return Err(conflict("validation_weighted_scalar"));
            }
            state.finite += 1;
            if state.aggregate_failure.is_none() {
                match sum([state.sum, value]) {
                    Ok(total) => state.sum = total,
                    Err(error) => {
                        state.aggregate_failure =
                            Some(witness(row.group_index, Some(row.ordinal), numeric(error)))
                    }
                }
            }
        }
    }
    Ok(())
}

/// Verifies every original eligible representative and freezes compact complete group sums.
/// Public mathematical input cannot replace actual complete-page/source qualification.
pub fn prepare_validation_additive<E: From<DomainError>>(
    frame: &ValidationBootstrapGroups,
    spec: ValidationAdditiveSpec,
    rows: &[ValidationAdditiveRow<'_>],
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationPreparedAdditive, E> {
    check()?;
    let ValidationAdditiveSpec {
        kind,
        applicable,
        paired,
    } = spec;
    let rules = ValidationRules::baseline();
    if rows.len() != frame.selected_rows() || previous_visits < frame.reference_visits() {
        return Err(conflict("validation_weighted_complete_rows").into());
    }
    if previous_visits > rules.maximum_visits {
        return Err(capacity("validation_weighted_visits").into());
    }
    let input_bytes = encoded_size(&rows, rules.maximum_frozen_bytes)?;
    let workspace = frame
        .groups()
        .len()
        .checked_mul(4096)
        .ok_or_else(|| capacity("validation_weighted_groups"))?;
    let held = budget(&[
        reserved,
        frame.retained_bytes(),
        input_bytes,
        input_bytes,
        input_bytes,
        input_bytes,
        input_bytes,
        workspace,
        SCRATCH,
    ])?;
    let mut visits = Visits {
        used: previous_visits,
        check,
    };
    let mut building: Vec<_> = frame
        .groups()
        .iter()
        .map(|_| {
            (
                0usize,
                BuildingScalar::default(),
                paired.then(BuildingScalar::default),
            )
        })
        .collect();
    let mut last = None;
    let mut original_candidate = BuildingScalar::default();
    let mut original_baseline = paired.then(BuildingScalar::default);
    let mut input_hash = content_hash(&(VERSION, frame.content_hash(), kind, applicable, paired))?;
    for row in rows {
        visits.tick()?;
        if row.ordinal >= rules.maximum_total_samples
            || last.is_some_and(|p| p >= row.ordinal)
            || row.baseline.is_some() != paired
        {
            return Err(conflict("validation_weighted_row_identity").into());
        }
        let group = building
            .get_mut(row.group_index)
            .ok_or_else(|| conflict("validation_weighted_group_index"))?;
        if group.0 >= frame.groups()[row.group_index].selected_rows {
            return Err(conflict("validation_weighted_group_count").into());
        }
        observe(&mut group.1, row, row.candidate, kind, applicable)?;
        if let (Some(acc), Some(value)) = (&mut group.2, row.baseline) {
            observe(acc, row, value, kind, applicable)?;
        }
        visits.tick()?;
        observe(
            &mut original_candidate,
            row,
            row.candidate,
            kind,
            applicable,
        )?;
        if let (Some(acc), Some(value)) = (&mut original_baseline, row.baseline) {
            observe(acc, row, value, kind, applicable)?;
        }
        group.0 += 1;
        input_hash = content_hash(&(VERSION, &input_hash, row))?;
        last = Some(row.ordinal);
    }
    let mut groups = Vec::with_capacity(building.len());
    for (index, (count, candidate, baseline)) in building.into_iter().enumerate() {
        visits.tick()?;
        if count != frame.groups()[index].selected_rows {
            return Err(conflict("validation_weighted_group_count").into());
        }
        groups.push(Group {
            selected_rows: count,
            candidate: candidate.freeze(),
            baseline: baseline.map(BuildingScalar::freeze),
        });
    }
    let mut result = ValidationPreparedAdditive {
        version: VERSION,
        groups_hash: frame.content_hash().into(),
        kind,
        applicable,
        paired,
        input_hash,
        groups,
        original: Group {
            selected_rows: rows.len(),
            candidate: original_candidate.freeze(),
            baseline: original_baseline.map(BuildingScalar::freeze),
        },
        content_hash: String::new(),
        retained: 0,
        reference_visits: visits.used,
    };
    let bytes = encoded_size(&result, rules.maximum_frozen_bytes)?;
    budget(&[held, bytes, bytes, bytes])?;
    visits.tick()?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.reference_visits = visits.used;
    result.retained = budget(&[
        encoded_size(&result, rules.maximum_frozen_bytes)?,
        workspace,
        SCRATCH,
    ])?;
    check()?;
    Ok(result)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationAdditiveStatus {
    Scored,
    NoEligibleSamples,
    NotApplicable,
    PositiveInfinity,
    NumericalFailure,
}
#[derive(Debug, Serialize)]
pub struct ValidationWeightedAdditiveMetric {
    pub status: ValidationAdditiveStatus,
    pub eligible_rows: u64,
    pub finite_rows: u64,
    pub infinite_rows: u64,
    pub failed_rows: u64,
    pub not_applicable_rows: u64,
    pub sum: Option<String>,
    pub mean: Option<String>,
    pub first_infinite_ordinal: Option<usize>,
    pub first_row_failure: Option<ValidationAdditiveFailure>,
    pub aggregate_failure: Option<ValidationAdditiveFailure>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationAdditiveDifferenceStatus {
    Scored,
    NoEligibleSamples,
    NotApplicable,
    NonFinite,
    NumericalFailure,
}
#[derive(Debug, Serialize)]
pub struct ValidationWeightedAdditiveDifference {
    pub status: ValidationAdditiveDifferenceStatus,
    pub eligible_rows: u64,
    /// Exact difference of original weighted sums, before the shared row-denominator division.
    pub sum: Option<String>,
    pub mean: Option<String>,
    pub error: Option<DomainError>,
}
#[derive(Debug, Serialize)]
pub struct ValidationWeightedAdditiveResult {
    version: &'static str,
    input_hash: String,
    kind: ValidationAdditiveKind,
    /// None identifies the original all-one point, not a newly invented bootstrap replicate.
    replicate_id: Option<String>,
    draw_hash: Option<String>,
    pub candidate: ValidationWeightedAdditiveMetric,
    pub baseline: Option<ValidationWeightedAdditiveMetric>,
    pub paired_improvement: Option<ValidationWeightedAdditiveDifference>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationWeightedAdditiveResult {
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
#[derive(Default)]
struct WeightedScalar {
    eligible: u64,
    finite: u64,
    infinite: u64,
    failed: u64,
    not_applicable: u64,
    sum: Decimal,
    first_infinite: Option<usize>,
    first_failure: Option<ValidationAdditiveFailure>,
    aggregate_failure: Option<ValidationAdditiveFailure>,
}
fn add_count(target: &mut u64, count: usize, weight: u32) -> Result<()> {
    *target = target
        .checked_add(
            (count as u64)
                .checked_mul(u64::from(weight))
                .ok_or_else(|| capacity("validation_weighted_count"))?,
        )
        .ok_or_else(|| capacity("validation_weighted_count"))?;
    Ok(())
}
fn first_failure(
    target: &mut Option<ValidationAdditiveFailure>,
    incoming: &Option<ValidationAdditiveFailure>,
) {
    if let Some(value) = incoming
        && target
            .as_ref()
            .is_none_or(|old| (value.ordinal, value.group_index) < (old.ordinal, old.group_index))
    {
        *target = Some(value.clone());
    }
}
impl WeightedScalar {
    fn add(
        &mut self,
        group: Option<usize>,
        rows: usize,
        scalar: &GroupScalar,
        weight: u32,
    ) -> Result<()> {
        if weight == 0 {
            return Ok(());
        }
        add_count(&mut self.eligible, rows, weight)?;
        add_count(&mut self.finite, scalar.finite, weight)?;
        add_count(&mut self.infinite, scalar.infinite, weight)?;
        add_count(&mut self.failed, scalar.failed, weight)?;
        add_count(&mut self.not_applicable, scalar.not_applicable, weight)?;
        if let Some(ordinal) = scalar.first_infinite {
            self.first_infinite = Some(self.first_infinite.map_or(ordinal, |old| old.min(ordinal)));
        }
        first_failure(&mut self.first_failure, &scalar.first_failure);
        first_failure(&mut self.aggregate_failure, &scalar.aggregate_failure);
        if self.aggregate_failure.is_none() {
            let original = number(
                scalar
                    .finite_sum
                    .as_deref()
                    .ok_or_else(|| conflict("validation_weighted_complete_sum"))?,
            )?;
            match product(original, Decimal::from(weight)).and_then(|v| sum([self.sum, v])) {
                Ok(total) => self.sum = total,
                Err(error) => {
                    self.aggregate_failure = Some(ValidationAdditiveFailure {
                        group_index: group,
                        ordinal: None,
                        error: numeric(error),
                    })
                }
            }
        }
        Ok(())
    }
    fn finish(self, applicable: bool) -> Result<ValidationWeightedAdditiveMetric> {
        if self.finite + self.infinite + self.failed + self.not_applicable != self.eligible {
            return Err(conflict("validation_weighted_denominator"));
        }
        use ValidationAdditiveStatus::*;
        let mut out = ValidationWeightedAdditiveMetric {
            status: if !applicable {
                NotApplicable
            } else if self.eligible == 0 {
                NoEligibleSamples
            } else if self.failed > 0 || self.aggregate_failure.is_some() {
                NumericalFailure
            } else if self.infinite > 0 {
                PositiveInfinity
            } else {
                Scored
            },
            eligible_rows: self.eligible,
            finite_rows: self.finite,
            infinite_rows: self.infinite,
            failed_rows: self.failed,
            not_applicable_rows: self.not_applicable,
            sum: None,
            mean: None,
            first_infinite_ordinal: self.first_infinite,
            first_row_failure: self.first_failure,
            aggregate_failure: self.aggregate_failure,
        };
        if out.status == Scored {
            match divide(self.sum, Decimal::from(self.eligible)) {
                Ok(value) => {
                    out.sum = Some(self.sum.normalize().to_string());
                    out.mean = Some(store(value));
                }
                Err(error) => {
                    out.status = NumericalFailure;
                    out.aggregate_failure = Some(ValidationAdditiveFailure {
                        group_index: None,
                        ordinal: None,
                        error: numeric(error),
                    });
                }
            }
        }
        Ok(out)
    }
}
fn improvement(
    candidate: &ValidationWeightedAdditiveMetric,
    baseline: &ValidationWeightedAdditiveMetric,
) -> Result<ValidationWeightedAdditiveDifference> {
    use ValidationAdditiveDifferenceStatus as D;
    use ValidationAdditiveStatus as S;
    if candidate.eligible_rows != baseline.eligible_rows {
        return Err(conflict("validation_weighted_pair_denominator"));
    }
    let mut out = ValidationWeightedAdditiveDifference {
        status: match (candidate.status, baseline.status) {
            (S::NotApplicable, _) | (_, S::NotApplicable) => D::NotApplicable,
            (S::NoEligibleSamples, _) | (_, S::NoEligibleSamples) => D::NoEligibleSamples,
            (S::NumericalFailure, _) | (_, S::NumericalFailure) => D::NumericalFailure,
            (S::PositiveInfinity, _) | (_, S::PositiveInfinity) => D::NonFinite,
            _ => D::Scored,
        },
        eligible_rows: candidate.eligible_rows,
        sum: None,
        mean: None,
        error: None,
    };
    if out.status == D::Scored {
        let a = number(
            candidate
                .sum
                .as_deref()
                .ok_or_else(|| conflict("validation_weighted_candidate_sum"))?,
        )?;
        let b = number(
            baseline
                .sum
                .as_deref()
                .ok_or_else(|| conflict("validation_weighted_baseline_sum"))?,
        )?;
        match sum([b, -a]).and_then(|total| {
            divide(total, Decimal::from(out.eligible_rows)).map(|mean| (total, mean))
        }) {
            Ok((total, mean)) => {
                out.sum = Some(total.normalize().to_string());
                out.mean = Some(store(mean));
            }
            Err(error) => {
                out.status = D::NumericalFailure;
                out.error = Some(numeric(error));
            }
        }
    }
    Ok(out)
}

/// Complete point or one actual draw. Never expands repeated original rows.
pub fn calculate_validation_additive<E: From<DomainError>>(
    input: &ValidationPreparedAdditive,
    draw: Option<&ValidationBootstrapDraw>,
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationWeightedAdditiveResult, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if previous_visits < input.reference_visits
        || draw.is_some_and(|d| previous_visits < d.cumulative_visits())
    {
        return Err(conflict("validation_weighted_visit_prefix").into());
    }
    if previous_visits > rules.maximum_visits {
        return Err(capacity("validation_weighted_visits").into());
    }
    if draw.is_some_and(|d| {
        d.groups_hash() != input.groups_hash || d.weights().len() != input.groups.len()
    }) {
        return Err(conflict("validation_weighted_draw_frame").into());
    }
    let held = budget(&[
        reserved,
        input.retained_bytes(),
        draw.map_or(0, |d| d.retained_bytes()),
        SCRATCH,
    ])?;
    let mut visits = Visits {
        used: previous_visits,
        check,
    };
    let mut candidate = WeightedScalar::default();
    let mut baseline = input.paired.then(WeightedScalar::default);
    let mut all_one = true;
    if let Some(draw) = draw {
        for weight in draw.weights() {
            visits.tick()?;
            all_one &= *weight == 1;
        }
    }
    if all_one {
        // Preserve the original prefix arithmetic, including signed cancellation and overflow.
        visits.tick()?;
        candidate.add(
            None,
            input.original.selected_rows,
            &input.original.candidate,
            1,
        )?;
        if let (Some(acc), Some(scalar)) = (&mut baseline, &input.original.baseline) {
            visits.tick()?;
            acc.add(None, input.original.selected_rows, scalar, 1)?;
        }
    } else {
        let draw = draw.expect("non-unit weights require an actual draw");
        for (i, group) in input.groups.iter().enumerate() {
            visits.tick()?;
            let weight = draw.weights()[i];
            candidate.add(Some(i), group.selected_rows, &group.candidate, weight)?;
            if let (Some(acc), Some(scalar)) = (&mut baseline, &group.baseline) {
                visits.tick()?;
                acc.add(Some(i), group.selected_rows, scalar, weight)?;
            }
        }
    }
    if draw.is_some_and(|d| d.weighted_rows() != candidate.eligible) {
        return Err(conflict("validation_weighted_draw_denominator").into());
    }
    let candidate = candidate.finish(input.applicable)?;
    let baseline = baseline.map(|s| s.finish(input.applicable)).transpose()?;
    let paired_improvement = baseline
        .as_ref()
        .map(|b| improvement(&candidate, b))
        .transpose()?;
    let mut out = ValidationWeightedAdditiveResult {
        version: VERSION,
        input_hash: input.content_hash.clone(),
        kind: input.kind,
        replicate_id: draw.map(|d| d.replicate_id().into()),
        draw_hash: draw.map(|d| d.content_hash().into()),
        candidate,
        baseline,
        paired_improvement,
        content_hash: String::new(),
        retained: 0,
        reference_visits: 0,
    };
    let bytes = encoded_size(&out, rules.maximum_frozen_bytes)?;
    budget(&[held, bytes, bytes, bytes])?;
    visits.tick()?;
    out.content_hash = content_hash(&(VERSION, &out))?;
    out.retained = budget(&[encoded_size(&out, rules.maximum_frozen_bytes)?, SCRATCH])?;
    out.reference_visits = visits.used;
    check()?;
    Ok(out)
}

#[cfg(test)]
#[path = "validation_weighted_additive_tests.rs"]
mod tests;
