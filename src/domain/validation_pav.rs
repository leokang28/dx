//! Bounded weighted PAV mathematics. Original Calibration selection and release eligibility are separate.
use super::{
    comparison_trigger::ComparisonTriggerPolicy,
    episode_contract::digest,
    error::{DomainError, Result},
    policy::content_hash,
    state_numeric::number,
    validation_ranking::{ValidationRankingDirection, validation_ranking_direction},
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[path = "validation_pav_input.rs"]
mod input;

#[path = "validation_pav_restoration.rs"]
pub mod restoration;

const VERSION: &str = "m4-validation-pav-numeric-v1";
const SCRATCH_BYTES: usize = 256 * 1024;
const GROUP_BYTES: usize = 1024;
const BLOCK_BYTES: usize = 512;

/// Declares one already selected fitting observation; it cannot attest its original stage/source.
pub struct ValidationPavObservation<'a> {
    pub ordinal: usize,
    pub sample_id: &'a str,
    pub score: &'a str,
    pub positive: bool,
}

struct Parsed<'a> {
    ordinal: usize,
    sample_id: &'a str,
    score: Decimal,
    positive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationPavStatus {
    Fitted,
    NoEligibleSamples,
    PositiveOnly,
    NegativeOnly,
    NotApplicable,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationPavGroup {
    pub original_score: String,
    /// Ascending coordinate. Negates the original score only for a lower-positive continuous event.
    pub oriented_score: String,
    pub samples: usize,
    pub positive: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValidationPavBlock {
    /// Half-open range in the original exact-score groups; equal ratios keep distinct boundaries.
    pub first_group: usize,
    pub through_group: usize,
    pub samples: usize,
    pub positive: usize,
}

/// A numeric fit, never an attestation of Calibration provenance, support thresholds or publication.
#[derive(Debug, Serialize)]
pub struct ValidationPavFit {
    version: &'static str,
    calibration_policy: String,
    original_policy: ComparisonTriggerPolicy,
    direction: Option<ValidationRankingDirection>,
    status: ValidationPavStatus,
    eligible_samples: usize,
    positive_samples: usize,
    negative_samples: usize,
    input_hash: String,
    groups: Vec<ValidationPavGroup>,
    blocks: Vec<ValidationPavBlock>,
    content_hash: String,
}
impl ValidationPavFit {
    pub fn original_policy(&self) -> &ComparisonTriggerPolicy {
        &self.original_policy
    }
    pub fn direction(&self) -> Option<ValidationRankingDirection> {
        self.direction
    }
    pub fn status(&self) -> ValidationPavStatus {
        self.status
    }
    pub fn eligible_samples(&self) -> usize {
        self.eligible_samples
    }
    pub fn positive_samples(&self) -> usize {
        self.positive_samples
    }
    pub fn negative_samples(&self) -> usize {
        self.negative_samples
    }
    pub fn groups(&self) -> &[ValidationPavGroup] {
        &self.groups
    }
    pub fn blocks(&self) -> &[ValidationPavBlock] {
        &self.blocks
    }
    pub fn input_hash(&self) -> &str {
        &self.input_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Includes native output, encoding workspace and fixed metadata; reserve alongside other fits.
    pub fn retained_bytes(&self) -> usize {
        SCRATCH_BYTES + self.groups.capacity() * GROUP_BYTES + self.blocks.capacity() * BLOCK_BYTES
    }
}

fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "validation_pav_workspace",
        "single-experiment input, sorting and output exceed the joint registered bound",
    )
}
fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "unique original fitting identities and an applicable event required",
    )
}
fn budget(maximum: usize, values: &[usize]) -> Result<usize> {
    values.iter().try_fold(0usize, |a, b| {
        a.checked_add(*b)
            .filter(|n| *n <= maximum)
            .ok_or_else(capacity)
    })
}
fn hash_chain<T: Serialize, E: From<DomainError>>(
    kind: &str,
    values: &[T],
    batch: usize,
    check: &dyn Fn() -> std::result::Result<(), E>,
) -> std::result::Result<String, E> {
    let mut root = content_hash(&(VERSION, kind, values.len()))?;
    for chunk in values.chunks(batch) {
        check()?;
        root = content_hash(&(VERSION, kind, root, chunk))?;
    }
    Ok(root)
}

pub fn fit_validation_pav<E: From<DomainError>>(
    policy: &ComparisonTriggerPolicy,
    rows: &[ValidationPavObservation<'_>],
    rules: &ValidationRules,
    reserved: usize,
    check: &dyn Fn() -> std::result::Result<(), E>,
) -> std::result::Result<ValidationPavFit, E> {
    let input::PavInput {
        direction,
        positives,
        input_hash,
        groups,
    } = input::prepare_input(policy, rows, rules, reserved, check)?;
    let group_count = groups.len();
    use ValidationPavStatus::*;
    let status = if direction.is_none() {
        NotApplicable
    } else if rows.is_empty() {
        NoEligibleSamples
    } else if positives == 0 {
        NegativeOnly
    } else if positives == rows.len() {
        PositiveOnly
    } else {
        Fitted
    };
    let mut blocks: Vec<ValidationPavBlock> = Vec::new();
    if status == Fitted {
        blocks.reserve_exact(group_count);
        for (index, group) in groups.iter().enumerate() {
            check()?;
            blocks.push(ValidationPavBlock {
                first_group: index,
                through_group: index + 1,
                samples: group.samples,
                positive: group.positive,
            });
            while blocks.len() >= 2 {
                check()?;
                let (left, right) = (&blocks[blocks.len() - 2], &blocks[blocks.len() - 1]);
                // Counts are bounded by65536, so these exact integer cross-products fit u128.
                if left.positive as u128 * right.samples as u128
                    <= right.positive as u128 * left.samples as u128
                {
                    break;
                }
                let right = blocks.pop().expect("two blocks checked");
                let left = blocks.last_mut().expect("left block remains");
                left.through_group = right.through_group;
                left.samples += right.samples;
                left.positive += right.positive;
            }
        }
    }
    let group_hash = hash_chain("groups", &groups, rules.batch_size, check)?;
    let block_hash = hash_chain("blocks", &blocks, rules.batch_size, check)?;
    let content_hash = content_hash(&(
        VERSION,
        policy.content_hash(),
        &rules.calibration_policy,
        direction,
        status,
        rows.len(),
        positives,
        &input_hash,
        group_hash,
        block_hash,
    ))?;
    let result = ValidationPavFit {
        version: VERSION,
        calibration_policy: rules.calibration_policy.clone(),
        original_policy: policy.clone(),
        direction,
        status,
        eligible_samples: rows.len(),
        positive_samples: positives,
        negative_samples: rows.len() - positives,
        input_hash,
        groups,
        blocks,
        content_hash,
    };
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_pav_tests.rs"]
mod tests;
