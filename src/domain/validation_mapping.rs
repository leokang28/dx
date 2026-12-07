//! Frozen numeric PAV lookup. Actual Calibration/model authority is bound by the application.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    state_numeric::{divide, number},
    validation_pav::{ValidationPavFit, ValidationPavStatus},
    validation_ranking::ValidationRankingDirection,
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;

const VERSION: &str = "m4-validation-pav-mapping-v1";
const SCRATCH_BYTES: usize = 128 * 1024;
const BLOCK_BYTES: usize = 256;
const SCORE_BYTES: usize = 4096;

/// Bounds refer to the original score axis, including when the oriented coordinate is negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationMappingExtrapolation {
    WithinTrainingRange,
    BelowOriginalScoreRange,
    AboveOriginalScoreRange,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationMappedBlock {
    pub ordinal: usize,
    pub first_group: usize,
    pub through_group: usize,
    pub positive: usize,
    pub samples: usize,
    pub probability: String,
    /// Exact equality to this block's oriented left endpoint, not to an interior score group.
    pub at_left_boundary: bool,
    pub extrapolation: ValidationMappingExtrapolation,
}

/// Numeric facts only. Neither these values nor a mathematical fit authorize probability release.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationMappedScore {
    pub mapping_hash: String,
    pub original_score: String,
    pub oriented_score: Option<String>,
    pub fit_status: ValidationPavStatus,
    pub block: Option<ValidationMappedBlock>,
}

struct FrozenBlock {
    left: Decimal,
    probability: String,
}

/// Borrows the original immutable fit and retains only parsed block starts and rounded probabilities.
pub struct ValidationPavMap<'a> {
    fit: &'a ValidationPavFit,
    blocks: Vec<FrozenBlock>,
    minimum: Option<Decimal>,
    maximum: Option<Decimal>,
    content_hash: String,
    maximum_bytes: usize,
}

fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "validation_mapping_workspace",
        "original fit, frozen mapping and caller workspace exceed the shared bound",
    )
}
fn budget(maximum: usize, items: &[usize]) -> Result<usize> {
    items.iter().try_fold(0usize, |a, b| {
        a.checked_add(*b)
            .filter(|v| *v <= maximum)
            .ok_or_else(capacity)
    })
}
fn parse_score(raw: &str) -> Result<Decimal> {
    if raw.len() > 31 {
        return Err(DomainError::invalid(
            "validation_mapping_score",
            "supported plain exact Decimal required",
        ));
    }
    number(raw).map(|v| v.normalize())
}

impl<'a> ValidationPavMap<'a> {
    /// `reserved` covers other live material; this method charges the borrowed fit itself.
    pub fn new<E: From<DomainError>>(
        fit: &'a ValidationPavFit,
        rules: &ValidationRules,
        reserved: usize,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<Self, E> {
        check()?;
        rules.validate()?;
        budget(
            rules.maximum_frozen_bytes,
            &[
                reserved,
                fit.retained_bytes(),
                SCRATCH_BYTES,
                fit.blocks().len() * BLOCK_BYTES,
            ],
        )?;
        let mut result = Self {
            fit,
            blocks: Vec::with_capacity(fit.blocks().len()),
            minimum: None,
            maximum: None,
            content_hash: content_hash(&(
                VERSION,
                fit.content_hash(),
                &rules.probability_policy,
                &rules.calibration_policy,
            ))?,
            maximum_bytes: rules.maximum_frozen_bytes,
        };
        if fit.status() == ValidationPavStatus::Fitted {
            // Private PAV construction already guarantees nonempty, sorted groups and complete blocks.
            result.minimum = Some(parse_score(&fit.groups()[0].oriented_score)?);
            result.maximum = Some(parse_score(
                &fit.groups().last().expect("fitted groups").oriented_score,
            )?);
        }
        for block in fit.blocks() {
            check()?;
            let left = parse_score(&fit.groups()[block.first_group].oriented_score)?;
            let probability = divide(Decimal::from(block.positive), Decimal::from(block.samples))?;
            result.blocks.push(FrozenBlock {
                left,
                probability: probability.normalize().to_string(),
            });
        }
        // Hash bounded chunks of original ranges/counts and their one-time quantized probabilities.
        for (chunk, prepared) in result.blocks.chunks(rules.batch_size).enumerate() {
            check()?;
            let offset = chunk * rules.batch_size;
            let values: Vec<_> = prepared
                .iter()
                .enumerate()
                .map(|(index, prepared)| {
                    let block = &fit.blocks()[offset + index];
                    (
                        block.first_group,
                        block.through_group,
                        block.positive,
                        block.samples,
                        fit.groups()[block.first_group].oriented_score.as_str(),
                        prepared.probability.as_str(),
                    )
                })
                .collect();
            result.content_hash = content_hash(&(VERSION, &result.content_hash, values))?;
        }
        check()?;
        Ok(result)
    }
    /// Owned lookup storage and workspace only; the original fit is charged separately on every call.
    pub fn retained_bytes(&self) -> usize {
        SCRATCH_BYTES + self.blocks.capacity() * BLOCK_BYTES
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn fit(&self) -> &ValidationPavFit {
        self.fit
    }
    /// No labels, mutable thresholds or directions are accepted at prediction time.
    pub fn map<E: From<DomainError>>(
        &self,
        original_score: &str,
        reserved: usize,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<ValidationMappedScore, E> {
        check()?;
        // Validate even unavailable maps: malformed input is not an empty or one-class fit.
        budget(
            self.maximum_bytes,
            &[
                reserved,
                self.fit.retained_bytes(),
                self.retained_bytes(),
                SCORE_BYTES,
            ],
        )?;
        let raw = parse_score(original_score)?;
        let coordinate = match self.fit.direction() {
            Some(ValidationRankingDirection::HigherPositive) => Some(raw),
            Some(ValidationRankingDirection::LowerPositive) => Some(-raw),
            None => None,
        };
        let mut result = ValidationMappedScore {
            mapping_hash: self.content_hash.clone(),
            original_score: raw.to_string(),
            oriented_score: coordinate.map(|v| v.normalize().to_string()),
            fit_status: self.fit.status(),
            block: None,
        };
        if self.fit.status() == ValidationPavStatus::Fitted {
            let coordinate = coordinate.expect("fitted event direction");
            let mut first = 0;
            let mut end = self.blocks.len();
            while first < end {
                check()?;
                let mid = first + (end - first) / 2;
                if self.blocks[mid].left <= coordinate {
                    first = mid + 1;
                } else {
                    end = mid;
                }
            }
            // The lower extension uses the first block; equality belongs to that block's left edge.
            let ordinal = first.saturating_sub(1);
            let prepared = &self.blocks[ordinal];
            let original = &self.fit.blocks()[ordinal];
            let below = coordinate < self.minimum.expect("fitted minimum");
            let above = coordinate > self.maximum.expect("fitted maximum");
            let lower_positive =
                self.fit.direction() == Some(ValidationRankingDirection::LowerPositive);
            let extrapolation = match (below, above, lower_positive) {
                (false, false, _) => ValidationMappingExtrapolation::WithinTrainingRange,
                (true, false, false) | (false, true, true) => {
                    ValidationMappingExtrapolation::BelowOriginalScoreRange
                }
                _ => ValidationMappingExtrapolation::AboveOriginalScoreRange,
            };
            result.block = Some(ValidationMappedBlock {
                ordinal,
                first_group: original.first_group,
                through_group: original.through_group,
                positive: original.positive,
                samples: original.samples,
                probability: prepared.probability.clone(),
                at_left_boundary: coordinate == prepared.left,
                extrapolation,
            });
        }
        check()?;
        Ok(result)
    }
}

#[cfg(test)]
#[path = "validation_mapping_tests.rs"]
mod tests;
