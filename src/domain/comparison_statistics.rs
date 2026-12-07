//! Fixed complete batches of exact Train/Tune moments. No fitting or durable publication here.
use super::{
    comparison_cohorts::{ComparisonCohortInput, select_comparison_sample},
    comparison_features::{ComparisonSourceReference, feature_conflict},
    comparison_models::ComparisonModelSchema,
    comparison_rules::ComparisonRules,
    comparison_scaling::{ComparisonScaleStatus, ComparisonScaler, ComparisonScalingInput},
    episode_contract::digest,
    error::{DomainError, Result},
    policy::content_hash,
    research_dependencies::{ResearchDependencyKind, ResearchDependencySample},
    research_labels::ResearchLabelValue,
    research_partitions::ResearchStage,
    research_request::{ResearchComparison, ResearchResponse, ResearchTarget},
    state_inputs::{bounded_encoding, encoded_size},
    state_numeric::{number, product, store, sum},
};
use rust_decimal::Decimal;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const COMPARISON_STATISTICS_VERSION: &str = "m4-baseline-sufficient-statistics-v1";

/// The application binds these to the actual complete original pages and frozen feature ledger.
#[derive(Clone, Copy)]
pub struct ComparisonStatisticsContext<'a> {
    pub schema: &'a ComparisonModelSchema,
    pub scaler: &'a ComparisonScaler,
    pub target: &'a ResearchTarget,
    pub expected_samples: usize,
    pub rules: &'a ComparisonRules,
}
impl ComparisonStatisticsContext<'_> {
    fn validate(&self) -> Result<String> {
        self.rules.validate()?;
        self.target.validate()?;
        self.scaler.validate_schema(self.schema)?;
        if self.expected_samples > self.rules.maximum_samples
            || self.scaler.training_samples() > self.expected_samples
        {
            return Err(capacity());
        }
        content_hash(&(
            COMPARISON_STATISTICS_VERSION,
            self.schema.content_hash(),
            self.scaler.content_hash(),
            self.target,
            self.expected_samples,
            self.rules.content_hash()?,
        ))
    }
    fn batches(&self) -> usize {
        self.expected_samples
            .div_ceil(self.rules.statistics_batch_size)
    }
    fn count(&self, batch: usize) -> Result<usize> {
        if batch >= self.batches() {
            return Err(conflict());
        }
        Ok(
            (self.expected_samples - batch * self.rules.statistics_batch_size)
                .min(self.rules.statistics_batch_size),
        )
    }
    fn blank(&self) -> Accumulator {
        Accumulator::new(
            self.scaler.columns().len(),
            matches!(self.target.response, ResearchResponse::Binary { .. }),
        )
    }
}

pub struct ComparisonStatisticsInput<'a> {
    pub sample: ComparisonScalingInput<'a>,
    pub dependency: &'a ResearchDependencySample,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonMoments {
    pub eligible_samples: usize,
    pub sample_count: usize,
    pub positive_samples: Option<usize>,
    pub combined_groups: BTreeSet<String>,
    pub sum_x: Vec<String>,
    pub sum_y: String,
    pub sum_xx: Vec<Vec<String>>,
    pub sum_xy: Vec<String>,
    pub sum_yy: String,
}

impl ComparisonMoments {
    pub(super) fn validate_dimensions(&self, dimensions: usize, registered: usize) -> Result<()> {
        Accumulator::new(dimensions, self.positive_samples.is_some())
            .merge(self, registered)
            .map(|_| ())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonStatisticsBatch {
    context_hash: String,
    batch: usize,
    sample_ids: Vec<String>,
    input_hash: String,
    training: ComparisonMoments,
    tuning: ComparisonMoments,
    content_hash: String,
}
impl ComparisonStatisticsBatch {
    pub fn training(&self) -> &ComparisonMoments {
        &self.training
    }
    pub fn tuning(&self) -> &ComparisonMoments {
        &self.tuning
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    fn fingerprint(&self) -> Result<String> {
        content_hash(&(
            COMPARISON_STATISTICS_VERSION,
            &self.context_hash,
            self.batch,
            &self.sample_ids,
            &self.input_hash,
            &self.training,
            &self.tuning,
        ))
    }
}

/// Complete builder output; serialized evidence cannot authorize fitting by itself.
///
/// ```compile_fail
/// fn change(s: &mut dx::domain::comparison_statistics::ComparisonStatistics) {
///     s.training.sample_count = 32;
/// }
/// ```
/// ```compile_fail
/// let _: dx::domain::comparison_statistics::ComparisonStatistics =
///     serde_json::from_str("{}").unwrap();
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonStatistics {
    context_hash: String,
    registered_samples: usize,
    batch_hashes: Vec<String>,
    training: ComparisonMoments,
    tuning: ComparisonMoments,
    content_hash: String,
}
impl ComparisonStatistics {
    pub fn context_hash(&self) -> &str {
        &self.context_hash
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn batch_hashes(&self) -> &[String] {
        &self.batch_hashes
    }
    pub fn training(&self) -> &ComparisonMoments {
        &self.training
    }
    pub fn tuning(&self) -> &ComparisonMoments {
        &self.tuning
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn validate_context(&self, context: ComparisonStatisticsContext<'_>) -> Result<()> {
        if self.context_hash != context.validate()?
            || self.registered_samples != context.expected_samples
        {
            return Err(conflict());
        }
        Ok(())
    }

    /// Rebind original immutable rows without recomputing the quadratic moments.
    pub(crate) fn validate_batch_input(
        &self,
        context: ComparisonStatisticsContext<'_>,
        index: usize,
        batch: &ComparisonStatisticsBatch,
        rows: &[ComparisonStatisticsInput<'_>],
    ) -> Result<()> {
        self.validate_batch_binding(context, index, batch)?;
        let (ids, input_hash) = batch_input(context, index, rows, &self.context_hash)?;
        if ids != batch.sample_ids || input_hash != batch.input_hash {
            return Err(conflict());
        }
        Ok(())
    }

    fn validate_batch_binding(
        &self,
        context: ComparisonStatisticsContext<'_>,
        index: usize,
        batch: &ComparisonStatisticsBatch,
    ) -> Result<()> {
        self.validate_context(context)?;
        if batch.batch != index
            || batch.context_hash != self.context_hash
            || self.batch_hashes.get(index) != Some(&batch.content_hash)
            || batch.fingerprint()? != batch.content_hash
        {
            return Err(conflict());
        }
        Ok(())
    }
}

/// Original input-chain verification without recalculating quadratic moments.
/// A caller only replaces its prefix after the returned next state is accepted.
pub(crate) struct ComparisonStatisticsInputProgress<'a> {
    context: ComparisonStatisticsContext<'a>,
    batch: usize,
    sample_ids: Vec<String>,
    input_hash: String,
    input_bytes: usize,
}
impl<'a> ComparisonStatisticsInputProgress<'a> {
    pub(crate) fn new(
        statistics: &ComparisonStatistics,
        context: ComparisonStatisticsContext<'a>,
        index: usize,
        batch: &ComparisonStatisticsBatch,
    ) -> Result<Self> {
        statistics.validate_batch_binding(context, index, batch)?;
        context.count(index)?;
        Ok(Self {
            context,
            batch: index,
            sample_ids: vec![],
            input_hash: content_hash(&(
                COMPARISON_STATISTICS_VERSION,
                statistics.context_hash(),
                index,
            ))?,
            input_bytes: 2,
        })
    }
    pub(crate) fn extend(
        &self,
        batch: &ComparisonStatisticsBatch,
        rows: &[ComparisonStatisticsInput<'_>],
    ) -> Result<Self> {
        if rows.len() > self.context.rules.batch_size {
            return Err(capacity());
        }
        if rows.is_empty() || self.sample_ids.len() + rows.len() > self.context.count(self.batch)? {
            return Err(conflict());
        }
        let (sample_ids, input_hash, input_bytes) = input_chunk(
            self.context,
            self.batch,
            rows,
            &self.sample_ids,
            self.input_hash.clone(),
            self.input_bytes,
        )?;
        if self.batch != batch.batch
            || batch.sample_ids.get(..sample_ids.len()) != Some(sample_ids.as_slice())
        {
            return Err(conflict());
        }
        Ok(Self {
            context: self.context,
            batch: self.batch,
            sample_ids,
            input_hash,
            input_bytes,
        })
    }
    pub(crate) fn finish(&self, batch: &ComparisonStatisticsBatch) -> Result<()> {
        if self.batch != batch.batch
            || self.sample_ids.len() != self.context.count(self.batch)?
            || self.sample_ids != batch.sample_ids
            || self.input_hash != batch.input_hash
        {
            return Err(conflict());
        }
        Ok(())
    }
    pub(crate) fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        encoded_size(
            &(
                &self.sample_ids,
                &self.input_hash,
                self.input_bytes,
                self.batch,
            ),
            maximum,
        )
    }
}

fn conflict() -> DomainError {
    feature_conflict("comparison_statistics_context")
}
fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_statistics_rows",
        "registered statistics budget exceeded",
    )
}
fn numeric<T>(value: Result<T>) -> Result<T> {
    value.map_err(|e| {
        DomainError::new(
            "numerical_failure",
            "comparison_statistics_arithmetic",
            &e.reason,
        )
    })
}
fn add(a: Decimal, b: Decimal) -> Result<Decimal> {
    numeric(sum([a, b]))
}
fn multiply(a: Decimal, b: Decimal) -> Result<Decimal> {
    // The exact product must exist before the one registered quantization point.
    numeric(number(&store(numeric(product(a, b))?)))
}
fn canonical(value: Decimal) -> String {
    value.normalize().to_string()
}
fn copy_row<'a>(row: &ComparisonCohortInput<'a>) -> ComparisonCohortInput<'a> {
    ComparisonCohortInput {
        context: row.context,
        cells: row.cells,
        isolation: row.isolation,
        label: row.label,
    }
}
pub(super) fn response(
    value: &ResearchLabelValue,
    target: &ResearchTarget,
) -> Result<(Decimal, bool)> {
    match (&target.response, value) {
        (ResearchResponse::Continuous {}, ResearchLabelValue::Continuous { value }) => {
            Ok((number(value)?, false))
        }
        (
            ResearchResponse::Binary {
                comparison,
                threshold,
            },
            ResearchLabelValue::Binary {
                measurement,
                positive,
            },
        ) => {
            let value = number(measurement)?;
            let threshold = number(threshold)?;
            let expected = match comparison {
                ResearchComparison::Gt => value > threshold,
                ResearchComparison::Ge => value >= threshold,
                ResearchComparison::Lt => value < threshold,
                ResearchComparison::Le => value <= threshold,
            };
            if expected != *positive {
                return Err(conflict());
            }
            Ok((Decimal::from(u8::from(*positive)), *positive))
        }
        _ => Err(conflict()),
    }
}

#[derive(Clone)]
struct Accumulator {
    eligible: usize,
    count: usize,
    positive: Option<usize>,
    groups: BTreeSet<String>,
    x: Vec<Decimal>,
    y: Decimal,
    xx: Vec<Vec<Decimal>>,
    xy: Vec<Decimal>,
    yy: Decimal,
}
impl Accumulator {
    fn new(p: usize, binary: bool) -> Self {
        Self {
            eligible: 0,
            count: 0,
            positive: binary.then_some(0),
            groups: BTreeSet::new(),
            x: vec![Decimal::ZERO; p],
            y: Decimal::ZERO,
            xx: vec![vec![Decimal::ZERO; p]; p],
            xy: vec![Decimal::ZERO; p],
            yy: Decimal::ZERO,
        }
    }
    fn observe(&mut self, x: &[String], y: Decimal, positive: bool, group: &str) -> Result<()> {
        if x.len() != self.x.len() {
            return Err(conflict());
        }
        let x = x.iter().map(|v| number(v)).collect::<Result<Vec<_>>>()?;
        self.y = add(self.y, y)?;
        self.yy = add(self.yy, multiply(y, y)?)?;
        for (i, &left) in x.iter().enumerate() {
            self.x[i] = add(self.x[i], left)?;
            self.xy[i] = add(self.xy[i], multiply(left, y)?)?;
            for (j, &right) in x.iter().enumerate().skip(i) {
                self.xx[i][j] = add(self.xx[i][j], multiply(left, right)?)?;
                self.xx[j][i] = self.xx[i][j];
            }
        }
        self.count += 1;
        if let Some(count) = &mut self.positive {
            *count += usize::from(positive);
        }
        self.groups.insert(group.into());
        Ok(())
    }
    fn snapshot(&self) -> ComparisonMoments {
        ComparisonMoments {
            eligible_samples: self.eligible,
            sample_count: self.count,
            positive_samples: self.positive,
            combined_groups: self.groups.clone(),
            sum_x: self.x.iter().copied().map(canonical).collect(),
            sum_y: canonical(self.y),
            sum_xx: self
                .xx
                .iter()
                .map(|row| row.iter().copied().map(canonical).collect())
                .collect(),
            sum_xy: self.xy.iter().copied().map(canonical).collect(),
            sum_yy: canonical(self.yy),
        }
    }
    fn merge(&self, value: &ComparisonMoments, registered: usize) -> Result<Self> {
        let p = self.x.len();
        if value.sample_count > value.eligible_samples
            || value.eligible_samples > registered
            || value.positive_samples.is_some() != self.positive.is_some()
            || value
                .positive_samples
                .is_some_and(|n| n > value.sample_count)
            || value.combined_groups.len() > value.sample_count
            || (value.sample_count == 0) != value.combined_groups.is_empty()
            || value.combined_groups.iter().any(|id| !digest(id))
            || value.sum_x.len() != p
            || value.sum_xy.len() != p
            || value.sum_xx.len() != p
            || value.sum_xx.iter().any(|r| r.len() != p)
        {
            return Err(conflict());
        }
        let all_values = value
            .sum_x
            .iter()
            .chain(&value.sum_xy)
            .chain(value.sum_xx.iter().flatten())
            .chain([&value.sum_y, &value.sum_yy]);
        for raw in all_values {
            let n = number(raw)?;
            if canonical(n) != *raw || value.sample_count == 0 && !n.is_zero() {
                return Err(conflict());
            }
        }
        if number(&value.sum_yy)? < Decimal::ZERO
            || (0..p).any(|i| number(&value.sum_xx[i][i]).is_ok_and(|v| v < Decimal::ZERO))
        {
            return Err(conflict());
        }
        let mut result = self.clone();
        result.eligible += value.eligible_samples;
        result.count += value.sample_count;
        if let (Some(a), Some(b)) = (&mut result.positive, value.positive_samples) {
            *a += b;
        }
        result.groups.extend(value.combined_groups.iter().cloned());
        result.y = add(result.y, number(&value.sum_y)?)?;
        result.yy = add(result.yy, number(&value.sum_yy)?)?;
        for i in 0..p {
            result.x[i] = add(result.x[i], number(&value.sum_x[i])?)?;
            result.xy[i] = add(result.xy[i], number(&value.sum_xy[i])?)?;
            for j in 0..p {
                if value.sum_xx[i][j] != value.sum_xx[j][i] {
                    return Err(conflict());
                }
                result.xx[i][j] = add(result.xx[i][j], number(&value.sum_xx[i][j])?)?;
            }
        }
        Ok(result)
    }
}

pub fn calculate_statistics_batch(
    context: ComparisonStatisticsContext<'_>,
    batch: usize,
    rows: &[ComparisonStatisticsInput<'_>],
    sources: &BTreeMap<String, ComparisonSourceReference>,
) -> Result<ComparisonStatisticsBatch> {
    let context_hash = context.validate()?;
    let (sample_ids, input_hash) = batch_input(context, batch, rows, &context_hash)?;
    let mut training = context.blank();
    let mut tuning = context.blank();
    observe_rows(context, rows, sources, &mut training, &mut tuning)?;
    let mut result = ComparisonStatisticsBatch {
        context_hash,
        batch,
        sample_ids,
        input_hash,
        training: training.snapshot(),
        tuning: tuning.snapshot(),
        content_hash: String::new(),
    };
    result.content_hash = result.fingerprint()?;
    bounded_encoding(&result, context.rules.maximum_batch_bytes)?;
    Ok(result)
}

fn observe_rows(
    context: ComparisonStatisticsContext<'_>,
    rows: &[ComparisonStatisticsInput<'_>],
    sources: &BTreeMap<String, ComparisonSourceReference>,
    training: &mut Accumulator,
    tuning: &mut Accumulator,
) -> Result<()> {
    for input in rows {
        let row = &input.sample.row;
        let selection = select_comparison_sample(
            context.schema,
            context.scaler.track(),
            copy_row(row),
            sources,
            context.rules,
        )?;
        let moments = match row.isolation.stage {
            Some(ResearchStage::Train) => &mut *training,
            Some(ResearchStage::Tune) => &mut *tuning,
            _ => continue,
        };
        if !selection.models[&context.scaler.baseline()].label_use_eligible {
            continue;
        }
        moments.eligible += 1;
        if context.scaler.status() != ComparisonScaleStatus::Ready {
            continue;
        }
        let (y, positive) = response(
            row.label
                .and_then(|l| l.value.as_ref())
                .ok_or_else(conflict)?,
            context.target,
        )?;
        let transformed =
            context
                .scaler
                .transform(context.schema, copy_row(row), sources, context.rules)?;
        moments.observe(
            transformed.values.as_ref().ok_or_else(conflict)?,
            y,
            positive,
            &input.dependency.combined_group_id,
        )?;
    }
    Ok(())
}

/// One original fixed statistics unit, accepting only bounded sequential pages.
/// A failed page does not mutate the accepted prefix; partial units cannot finish.
pub struct ComparisonStatisticsBatchBuilder<'a> {
    context: ComparisonStatisticsContext<'a>,
    context_hash: String,
    batch: usize,
    sample_ids: Vec<String>,
    input_hash: String,
    input_bytes: usize,
    training: Accumulator,
    tuning: Accumulator,
}
impl<'a> ComparisonStatisticsBatchBuilder<'a> {
    pub fn new(context: ComparisonStatisticsContext<'a>, batch: usize) -> Result<Self> {
        let context_hash = context.validate()?;
        context.count(batch)?;
        Ok(Self {
            input_hash: content_hash(&(COMPARISON_STATISTICS_VERSION, &context_hash, batch))?,
            context_hash,
            context,
            batch,
            sample_ids: vec![],
            input_bytes: 2,
            training: context.blank(),
            tuning: context.blank(),
        })
    }
    pub fn accept(
        &mut self,
        rows: &[ComparisonStatisticsInput<'_>],
        sources: &BTreeMap<String, ComparisonSourceReference>,
    ) -> Result<()> {
        if rows.len() > self.context.rules.batch_size {
            return Err(capacity());
        }
        if rows.is_empty() || self.sample_ids.len() + rows.len() > self.context.count(self.batch)? {
            return Err(conflict());
        }
        let (sample_ids, input_hash, input_bytes) = input_chunk(
            self.context,
            self.batch,
            rows,
            &self.sample_ids,
            self.input_hash.clone(),
            self.input_bytes,
        )?;
        let mut training = self.training.clone();
        let mut tuning = self.tuning.clone();
        observe_rows(self.context, rows, sources, &mut training, &mut tuning)?;
        self.sample_ids = sample_ids;
        self.input_hash = input_hash;
        self.input_bytes = input_bytes;
        self.training = training;
        self.tuning = tuning;
        Ok(())
    }
    pub(crate) fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        let metadata = encoded_size(
            &(
                &self.context_hash,
                self.batch,
                &self.sample_ids,
                &self.input_hash,
                self.input_bytes,
                self.training.eligible,
                self.training.count,
                self.training.positive,
                &self.training.groups,
                self.tuning.eligible,
                self.tuning.count,
                self.tuning.positive,
                &self.tuning.groups,
            ),
            maximum,
        )?;
        // Decimal itself is fixed-size, while the serialized matrix holds signed
        // decimal strings. 64 bytes per cell also covers array delimiters/keys.
        let p = self.context.scaler.columns().len();
        metadata
            .checked_add(2 * (p * p + 2 * p + 2) * 64)
            .filter(|n| *n <= maximum)
            .ok_or_else(capacity)
    }
    pub fn finish(self) -> Result<ComparisonStatisticsBatch> {
        if self.sample_ids.len() != self.context.count(self.batch)? {
            return Err(conflict());
        }
        let mut result = ComparisonStatisticsBatch {
            context_hash: self.context_hash,
            batch: self.batch,
            sample_ids: self.sample_ids,
            input_hash: self.input_hash,
            training: self.training.snapshot(),
            tuning: self.tuning.snapshot(),
            content_hash: String::new(),
        };
        result.content_hash = result.fingerprint()?;
        bounded_encoding(&result, self.context.rules.maximum_batch_bytes)?;
        Ok(result)
    }
}

fn batch_input(
    context: ComparisonStatisticsContext<'_>,
    batch: usize,
    rows: &[ComparisonStatisticsInput<'_>],
    context_hash: &str,
) -> Result<(Vec<String>, String)> {
    if rows.len() > context.rules.statistics_batch_size {
        return Err(capacity());
    }
    if rows.len() != context.count(batch)? {
        return Err(conflict());
    }
    let (ids, hash, _) = input_chunk(
        context,
        batch,
        rows,
        &[],
        content_hash(&(COMPARISON_STATISTICS_VERSION, &context_hash, batch))?,
        2,
    )?;
    Ok((ids, hash))
}

fn input_chunk(
    context: ComparisonStatisticsContext<'_>,
    batch: usize,
    rows: &[ComparisonStatisticsInput<'_>],
    previous_ids: &[String],
    mut input_hash: String,
    previous_bytes: usize,
) -> Result<(Vec<String>, String, usize)> {
    let encoded: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.sample.ordinal,
                r.sample.row.context,
                r.sample.row.cells,
                r.sample.row.isolation,
                r.sample.row.label,
                r.dependency,
            )
        })
        .collect();
    let chunk_bytes = encoded_size(&encoded, context.rules.maximum_batch_bytes)?;
    let input_bytes = previous_bytes
        .checked_add(chunk_bytes - 2)
        .and_then(|n| n.checked_add(usize::from(!previous_ids.is_empty() && !rows.is_empty())))
        .filter(|n| *n <= context.rules.maximum_batch_bytes)
        .ok_or_else(capacity)?;
    let mut ids: BTreeSet<_> = previous_ids.iter().cloned().collect();
    let mut sample_ids = previous_ids.to_vec();
    for (i, input) in rows.iter().enumerate() {
        let row = &input.sample.row;
        let id = &row.isolation.interval.sample_id;
        if input.sample.ordinal
            != batch * context.rules.statistics_batch_size + previous_ids.len() + i
            || ids.contains(id)
            || input.dependency.input.sample_id != *id
            || input.dependency.partition_eligible != row.isolation.partition_eligible
            || !digest(&input.dependency.input.snapshot_id)
            || !digest(&input.dependency.combined_group_id)
            || input.dependency.groups.len() != 3
            || [
                ResearchDependencyKind::Lineage,
                ResearchDependencyKind::Security,
                ResearchDependencyKind::TimeBlock,
            ]
            .iter()
            .any(|k| !input.dependency.groups.get(k).is_some_and(|v| digest(v)))
            || row
                .label
                .is_some_and(|label| label.target != *context.target)
        {
            return Err(conflict());
        }
        bounded_encoding(&encoded[i], context.rules.maximum_sample_bytes)?;
        ids.insert(id.clone());
        sample_ids.push(id.clone());
        input_hash = content_hash(&(
            COMPARISON_STATISTICS_VERSION,
            &input_hash,
            content_hash(&encoded[i])?,
        ))?;
    }
    Ok((sample_ids, input_hash, input_bytes))
}

pub struct ComparisonStatisticsBuilder<'a> {
    context: ComparisonStatisticsContext<'a>,
    context_hash: String,
    seen: BTreeSet<String>,
    batch_hashes: Vec<String>,
    training: Accumulator,
    tuning: Accumulator,
}
impl<'a> ComparisonStatisticsBuilder<'a> {
    /// Owned aggregate state; callers separately retain the original context.
    pub(crate) fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        let metadata = encoded_size(
            &(
                &self.context_hash,
                &self.seen,
                &self.batch_hashes,
                self.training.eligible,
                self.training.count,
                self.training.positive,
                &self.training.groups,
                self.tuning.eligible,
                self.tuning.count,
                self.tuning.positive,
                &self.tuning.groups,
            ),
            maximum,
        )?;
        let dimensions = self.context.scaler.columns().len();
        metadata
            .checked_add(2 * (dimensions * dimensions + 2 * dimensions + 2) * 64)
            .filter(|n| *n <= maximum)
            .ok_or_else(capacity)
    }

    pub fn new(context: ComparisonStatisticsContext<'a>) -> Result<Self> {
        Ok(Self {
            context_hash: context.validate()?,
            seen: BTreeSet::new(),
            batch_hashes: vec![],
            training: context.blank(),
            tuning: context.blank(),
            context,
        })
    }
    pub fn accept(&mut self, batch: &ComparisonStatisticsBatch) -> Result<()> {
        if batch.context_hash != self.context_hash
            || batch.batch != self.batch_hashes.len()
            || batch.sample_ids.len() != self.context.count(batch.batch)?
            || !digest(&batch.input_hash)
        {
            return Err(conflict());
        }
        bounded_encoding(batch, self.context.rules.maximum_batch_bytes)?;
        if batch.fingerprint()? != batch.content_hash {
            return Err(conflict());
        }
        let unique: BTreeSet<_> = batch.sample_ids.iter().collect();
        if unique.len() != batch.sample_ids.len()
            || unique
                .iter()
                .any(|id| !digest(id) || self.seen.contains(*id))
        {
            return Err(conflict());
        }
        for moments in [&batch.training, &batch.tuning] {
            let expected = if self.context.scaler.status() == ComparisonScaleStatus::Ready {
                moments.eligible_samples
            } else {
                0
            };
            if moments.sample_count != expected {
                return Err(conflict());
            }
        }
        let training = self
            .training
            .merge(&batch.training, batch.sample_ids.len())?;
        let tuning = self.tuning.merge(&batch.tuning, batch.sample_ids.len())?;
        if batch.training.eligible_samples + batch.tuning.eligible_samples > batch.sample_ids.len()
        {
            return Err(conflict());
        }
        self.training = training;
        self.tuning = tuning;
        self.seen.extend(batch.sample_ids.iter().cloned());
        self.batch_hashes.push(batch.content_hash.clone());
        Ok(())
    }
    pub fn finish(self) -> Result<ComparisonStatistics> {
        if self.batch_hashes.len() != self.context.batches()
            || self.seen.len() != self.context.expected_samples
            || self.training.eligible != self.context.scaler.training_samples()
        {
            return Err(conflict());
        }
        let mut result = ComparisonStatistics {
            context_hash: self.context_hash,
            registered_samples: self.seen.len(),
            batch_hashes: self.batch_hashes,
            training: self.training.snapshot(),
            tuning: self.tuning.snapshot(),
            content_hash: String::new(),
        };
        result.content_hash = content_hash(&(COMPARISON_STATISTICS_VERSION, &result))?;
        bounded_encoding(&result, self.context.rules.maximum_frozen_bytes)?;
        Ok(result)
    }
}

#[cfg(test)]
#[path = "comparison_statistics_tests.rs"]
pub(crate) mod tests;
