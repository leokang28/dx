//! Exact nearest-rank diagnostics from every original mathematical resampling batch.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::{conflict, encoded_size},
    state_numeric::number,
    validation_bootstrap::ValidationBootstrapGroups,
    validation_resampling_batch::{
        ValidationResamplingBatch, ValidationResamplingInput, ValidationResamplingKind,
    },
    validation_rules::ValidationRules,
    validation_weighted_additive::ValidationAdditiveKind,
};
use rust_decimal::Decimal;
use serde::Serialize;
#[path = "validation_paired_test.rs"]
mod paired;
#[path = "validation_interval_value.rs"]
mod value;
pub use paired::{ValidationMonteCarloP, ValidationPairedExceedances, ValidationPairedTestResult};
pub use value::{
    ValidationIntervalCounts, ValidationIntervalObservation, ValidationIntervalPoint,
    ValidationIntervalSelection, ValidationIntervalValueStatus,
};

const VERSION: &str = "m4-validation-percentile-interval-v1";
const SCRATCH: usize = 128 * 1024;
#[path = "validation_interval_evidence.rs"]
mod evidence;
pub use evidence::ValidationIntervalBatchEvidence;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationNearestRankPlan {
    pub policy: String,
    pub confidence_level: String,
    pub replicates: usize,
    pub lower_tail_numerator: String,
    pub upper_tail_numerator: String,
    pub tail_denominator: String,
    pub lower_rank: usize,
    pub upper_rank: usize,
}
pub fn validation_nearest_rank_plan(confidence_level: &str) -> Result<ValidationNearestRankPlan> {
    let confidence = number(confidence_level)?.normalize();
    if confidence <= Decimal::ZERO || confidence >= Decimal::ONE {
        return Err(DomainError::invalid(
            "validation_interval_confidence",
            "explicit confidence strictly between zero and one required",
        ));
    }
    let rules = ValidationRules::baseline();
    let coefficient = confidence.mantissa().unsigned_abs();
    let unit = 10u128.pow(confidence.scale());
    let denominator = unit * 2;
    let lower = unit - coefficient;
    let upper = unit + coefficient;
    let rank = |n: u128| {
        n.checked_mul(rules.bootstrap_replicates as u128)
            .and_then(|n| n.checked_add(denominator - 1))
            .map(|n| (n / denominator) as usize)
            .filter(|n| (1..=rules.bootstrap_replicates).contains(n))
            .ok_or_else(|| conflict("validation_interval_rank"))
    };
    Ok(ValidationNearestRankPlan {
        policy: rules.interval_policy,
        confidence_level: confidence.to_string(),
        replicates: rules.bootstrap_replicates,
        lower_tail_numerator: lower.to_string(),
        upper_tail_numerator: upper.to_string(),
        tail_denominator: denominator.to_string(),
        lower_rank: rank(lower)?,
        upper_rank: rank(upper)?,
    })
}
pub struct ValidationIntervalSpec<'a> {
    pub confidence_level: &'a str,
    pub seed: u64,
    pub selection: ValidationIntervalSelection,
}
#[derive(Clone, Debug, Serialize)]
pub struct ValidationIntervalSupport {
    pub eligible_samples: usize,
    pub groups: usize,
    pub minimum_samples: usize,
    pub minimum_groups: usize,
    pub sample_minimum_met: bool,
    pub group_minimum_met: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationIntervalStatus {
    Computed,
    IncompleteResampling,
    PointUnavailable,
    InsufficientData,
}
#[derive(Clone, Debug, Serialize)]
pub struct ValidationPercentileBounds {
    pub lower: String,
    pub upper: String,
    pub lower_replicate: usize,
    pub upper_replicate: usize,
}
#[derive(Debug, Serialize)]
pub struct ValidationIntervalResult {
    version: &'static str,
    scope_hash: String,
    groups_hash: String,
    input_hash: String,
    kind: ValidationResamplingKind,
    seed: String,
    pub selection: ValidationIntervalSelection,
    pub status: ValidationIntervalStatus,
    pub approximate: bool,
    pub plan: ValidationNearestRankPlan,
    pub support: ValidationIntervalSupport,
    pub point: ValidationIntervalPoint,
    pub counts: ValidationIntervalCounts,
    pub bounds: Option<ValidationPercentileBounds>,
    pub observations: Vec<ValidationIntervalObservation>,
    pub batch_hashes: Vec<String>,
    input_batches_hash: String,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationIntervalResult {
    pub(crate) fn mathematical_identity(&self) -> (&str, &str, &str, &str) {
        (
            &self.scope_hash,
            &self.groups_hash,
            &self.input_hash,
            &self.seed,
        )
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
/// Complete mathematical batch collection, never authority for persisted source or release.
pub struct ValidationIntervalAccumulator {
    scope_hash: String,
    groups_hash: String,
    input_hash: String,
    kind: ValidationResamplingKind,
    additive_kind: Option<ValidationAdditiveKind>,
    seed: String,
    selection: ValidationIntervalSelection,
    plan: ValidationNearestRankPlan,
    support: ValidationIntervalSupport,
    point: ValidationIntervalPoint,
    counts: ValidationIntervalCounts,
    observations: Vec<ValidationIntervalObservation>,
    batch_hashes: Vec<String>,
    prefix_hash: String,
    retained: usize,
    reference_visits: usize,
}
fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete percentile evaluation exceeds its shared registered budget",
    )
}
fn bytes(parts: &[usize]) -> Result<usize> {
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    parts.iter().try_fold(0usize, |n, p| {
        n.checked_add(*p)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity("validation_interval_bytes"))
    })
}
fn tick<E: From<DomainError>>(
    used: &mut usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<(), E> {
    check()?;
    *used = used
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_interval_visits"))?;
    Ok(())
}
fn visit_prefix(previous: usize, minimum: usize) -> Result<()> {
    if previous < minimum {
        return Err(conflict("validation_interval_visit_prefix"));
    }
    if previous > ValidationRules::baseline().maximum_visits {
        return Err(capacity("validation_interval_visits"));
    }
    Ok(())
}
impl ValidationIntervalAccumulator {
    pub fn new<E: From<DomainError>>(
        frame: &ValidationBootstrapGroups,
        input: ValidationResamplingInput<'_>,
        spec: ValidationIntervalSpec<'_>,
        previous_visits: usize,
        reserved: usize,
        check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
    ) -> std::result::Result<Self, E> {
        check()?;
        let rules = ValidationRules::baseline();
        visit_prefix(
            previous_visits,
            input.reference_visits().max(frame.reference_visits()),
        )?;
        if input.groups_hash() != frame.content_hash() {
            return Err(conflict("validation_interval_frame").into());
        }
        let plan = validation_nearest_rank_plan(spec.confidence_level)?;
        let batch_count = rules.bootstrap_replicates / rules.bootstrap_batch_size;
        // Native vectors plus canonical Q12 value <=43 bytes and64-byte entry root per row.
        let native = rules.bootstrap_replicates
            * (std::mem::size_of::<ValidationIntervalObservation>() + 128)
            + batch_count * (std::mem::size_of::<String>() + 64)
            + SCRATCH;
        let statistic = input.calculate(
            None,
            previous_visits,
            bytes(&[reserved, frame.retained_bytes(), native])?,
            check,
        )?;
        bytes(&[
            reserved,
            frame.retained_bytes(),
            input.retained_bytes(),
            native,
            statistic.retained_bytes(),
            statistic.retained_bytes(),
        ])?;
        let projection = value::project(&statistic, spec.selection)?;
        let point = ValidationIntervalPoint {
            status: projection.status,
            value: projection.value,
            statistic_hash: statistic.content_hash().into(),
            first_error: projection.error.cloned(),
        };
        let point_bytes = encoded_size(&point, rules.maximum_frozen_bytes)?;
        let retained = bytes(&[native, point_bytes, SCRATCH])?;
        // content_hash holds a JSON tree and a growing encoded Vec at the same time.
        // The point's original error can be large; a fixed scratch reserve is not enough.
        bytes(&[
            reserved,
            frame.retained_bytes(),
            input.retained_bytes(),
            statistic.retained_bytes(),
            retained,
            point_bytes,
            point_bytes,
            point_bytes,
            SCRATCH,
        ])?;
        let mut visits = statistic.reference_visits();
        tick(&mut visits, check)?;
        let prefix_hash = content_hash(&(
            VERSION,
            "complete_batches",
            frame.content_hash(),
            input.content_hash(),
            input.kind(),
            format!("{:016x}", spec.seed),
            spec.selection,
            &plan,
            &point,
        ))?;
        check()?;
        Ok(Self {
            scope_hash: frame.scope_hash().into(),
            groups_hash: frame.content_hash().into(),
            input_hash: input.content_hash().into(),
            kind: input.kind(),
            additive_kind: match input {
                ValidationResamplingInput::Additive(v) => Some(v.kind()),
                _ => None,
            },
            seed: format!("{:016x}", spec.seed),
            selection: spec.selection,
            plan,
            support: ValidationIntervalSupport {
                eligible_samples: frame.selected_rows(),
                groups: frame.groups().len(),
                minimum_samples: rules.minimum_samples,
                minimum_groups: rules.minimum_groups,
                sample_minimum_met: frame.selected_rows() >= rules.minimum_samples,
                group_minimum_met: frame.groups().len() >= rules.minimum_groups,
            },
            point,
            counts: ValidationIntervalCounts::default(),
            observations: Vec::with_capacity(rules.bootstrap_replicates),
            batch_hashes: Vec::with_capacity(batch_count),
            prefix_hash,
            retained,
            reference_visits: visits,
        })
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn accepted_batches(&self) -> usize {
        self.batch_hashes.len()
    }
    pub fn accepted_replicates(&self) -> usize {
        self.observations.len()
    }
    pub fn prefix_hash(&self) -> &str {
        &self.prefix_hash
    }
    pub fn accept_batch<E: From<DomainError>>(
        &mut self,
        batch: &ValidationResamplingBatch,
        previous_visits: usize,
        reserved: usize,
        check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
    ) -> std::result::Result<(), E> {
        check()?;
        let rules = ValidationRules::baseline();
        visit_prefix(
            previous_visits,
            self.reference_visits.max(batch.reference_visits()),
        )?;
        if !batch.context_matches(&self.groups_hash, &self.input_hash, self.kind, &self.seed)
            || batch.batch_index() != self.batch_hashes.len()
            || batch.first_replicate() != self.observations.len()
            || batch.entries().len() != rules.bootstrap_batch_size
            || batch.next_replicate() != self.observations.len() + rules.bootstrap_batch_size
            || batch.next_replicate() > rules.bootstrap_replicates
        {
            return Err(conflict("validation_interval_batch_prefix").into());
        }
        bytes(&[reserved, self.retained, batch.retained_bytes(), SCRATCH])?;
        let mut visits = previous_visits;
        let mut staged = Vec::with_capacity(rules.bootstrap_batch_size);
        let mut counts = self.counts.clone();
        for (offset, entry) in batch.entries().iter().enumerate() {
            tick(&mut visits, check)?;
            if entry.replicate() != self.observations.len() + offset {
                return Err(conflict("validation_interval_replicate").into());
            }
            let projection = value::project(entry.statistic(), self.selection)?;
            counts.observe(projection.status);
            staged.push(ValidationIntervalObservation {
                replicate: entry.replicate(),
                status: projection.status,
                value: projection.value,
                entry_hash: entry.content_hash().into(),
            });
        }
        if counts.total() != batch.next_replicate() {
            return Err(conflict("validation_interval_denominator").into());
        }
        let prefix = content_hash(&(VERSION, &self.prefix_hash, batch.content_hash(), &staged))?;
        tick(&mut visits, check)?;
        self.observations.extend(staged);
        self.batch_hashes.push(batch.content_hash().into());
        self.counts = counts;
        self.prefix_hash = prefix;
        self.reference_visits = visits;
        Ok(())
    }
    pub fn finish<E: From<DomainError>>(
        &self,
        previous_visits: usize,
        reserved: usize,
        check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
    ) -> std::result::Result<ValidationIntervalResult, E> {
        check()?;
        let rules = ValidationRules::baseline();
        visit_prefix(previous_visits, self.reference_visits)?;
        if self.observations.len() != rules.bootstrap_replicates
            || self.counts.total() != rules.bootstrap_replicates
            || self.batch_hashes.len() != rules.bootstrap_replicates / rules.bootstrap_batch_size
        {
            return Err(conflict("validation_interval_incomplete_batches").into());
        }
        let held = bytes(&[
            reserved,
            self.retained,
            self.retained,
            self.retained,
            SCRATCH,
            rules.bootstrap_replicates * std::mem::size_of::<(Decimal, usize)>(),
        ])?;
        let mut visits = previous_visits;
        let status = if self.counts.finite != rules.bootstrap_replicates {
            ValidationIntervalStatus::IncompleteResampling
        } else if self.point.status != ValidationIntervalValueStatus::Finite {
            ValidationIntervalStatus::PointUnavailable
        } else if !self.support.sample_minimum_met || !self.support.group_minimum_met {
            ValidationIntervalStatus::InsufficientData
        } else {
            ValidationIntervalStatus::Computed
        };
        let bounds = if status == ValidationIntervalStatus::Computed {
            let mut sorted = Vec::with_capacity(rules.bootstrap_replicates);
            for row in &self.observations {
                tick(&mut visits, check)?;
                sorted.push((
                    number(
                        row.value
                            .as_deref()
                            .ok_or_else(|| conflict("validation_interval_finite_value"))?,
                    )?,
                    row.replicate,
                ));
            }
            check()?;
            sorted.sort_unstable();
            check()?;
            let lower = sorted[self.plan.lower_rank - 1];
            let upper = sorted[self.plan.upper_rank - 1];
            Some(ValidationPercentileBounds {
                lower: lower.0.normalize().to_string(),
                upper: upper.0.normalize().to_string(),
                lower_replicate: lower.1,
                upper_replicate: upper.1,
            })
        } else {
            None
        };
        let mut out = ValidationIntervalResult {
            version: VERSION,
            scope_hash: self.scope_hash.clone(),
            groups_hash: self.groups_hash.clone(),
            input_hash: self.input_hash.clone(),
            kind: self.kind,
            seed: self.seed.clone(),
            selection: self.selection,
            status,
            approximate: true,
            plan: self.plan.clone(),
            support: self.support.clone(),
            point: self.point.clone(),
            counts: self.counts.clone(),
            bounds,
            observations: self.observations.clone(),
            batch_hashes: self.batch_hashes.clone(),
            input_batches_hash: self.prefix_hash.clone(),
            content_hash: String::new(),
            retained: 0,
            reference_visits: 0,
        };
        let encoded = encoded_size(&out, rules.maximum_frozen_bytes)?;
        bytes(&[held, encoded, encoded, encoded])?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = bytes(&[
            encoded_size(&out, rules.maximum_frozen_bytes)?,
            self.retained,
            SCRATCH,
        ])?;
        out.reference_visits = visits;
        bytes(&[reserved, self.retained, out.retained])?;
        check()?;
        Ok(out)
    }
}

#[cfg(test)]
#[path = "validation_interval_tests.rs"]
mod tests;
