//! Complete numeric ranking population. Source selection and original denominators are separate.
use super::{
    comparison_trigger::ComparisonTriggerPolicy,
    error::{DomainError, Result},
    policy::content_hash,
    research_request::{ResearchComparison, ResearchResponse},
    state_numeric::{divide, number, store},
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;

#[path = "validation_ap.rs"]
pub(super) mod exact;
pub use exact::ValidationAveragePrecision;
const VERSION: &str = "m4-validation-ranking-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationRankingDirection {
    HigherPositive,
    LowerPositive,
}
pub fn validation_ranking_direction(
    policy: &ComparisonTriggerPolicy,
) -> Option<ValidationRankingDirection> {
    use ValidationRankingDirection::*;
    match &policy.target().response {
        ResearchResponse::Binary { .. } => Some(HigherPositive),
        ResearchResponse::Continuous {} => policy.outcome_event().map(|e| match e.comparison {
            ResearchComparison::Gt | ResearchComparison::Ge => HigherPositive,
            ResearchComparison::Lt | ResearchComparison::Le => LowerPositive,
        }),
    }
}

/// Declaration of an already selected event observation, not authority for its original label.
pub struct ValidationRankingObservation<'a> {
    pub ordinal: usize,
    pub score: &'a str,
    pub positive: bool,
}
struct Parsed {
    ordinal: usize,
    score: Decimal,
    positive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationRankingStatus {
    Scored,
    NoEligibleSamples,
    NoPositiveSamples,
    NotApplicable,
    NumericalFailure,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationRankingClasses {
    Empty,
    PositiveOnly,
    NegativeOnly,
    Both,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationPrecisionRecallPoint {
    pub threshold: String,
    pub tied_positive: usize,
    pub tied_negative: usize,
    pub true_positive: usize,
    pub false_positive: usize,
    pub precision: String,
    pub recall: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct ValidationRankingResult {
    version: String,
    original_policy: ComparisonTriggerPolicy,
    direction: Option<ValidationRankingDirection>,
    status: ValidationRankingStatus,
    classes: ValidationRankingClasses,
    eligible_samples: usize,
    positive_samples: usize,
    negative_samples: usize,
    input_hash: String,
    curve: Vec<ValidationPrecisionRecallPoint>,
    average_precision: Option<ValidationAveragePrecision>,
    content_hash: String,
}
impl ValidationRankingResult {
    pub fn status(&self) -> ValidationRankingStatus {
        self.status
    }
    pub fn classes(&self) -> ValidationRankingClasses {
        self.classes
    }
    pub fn direction(&self) -> Option<ValidationRankingDirection> {
        self.direction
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
    pub fn curve(&self) -> &[ValidationPrecisionRecallPoint] {
        &self.curve
    }
    pub fn average_precision(&self) -> Option<&ValidationAveragePrecision> {
        self.average_precision.as_ref()
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}
fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "validation_ranking_workspace",
        "ranking input, sorting and output exceed the shared registered budget",
    )
}
fn budget(maximum: usize, values: &[usize]) -> Result<usize> {
    values.iter().try_fold(0usize, |a, b| {
        a.checked_add(*b)
            .filter(|n| *n <= maximum)
            .ok_or_else(capacity)
    })
}

/// Sorts exactly the supplied complete numeric population. Global source authority is not implied.
/// Cancellation error type is preserved across the domain/application boundary.
pub fn calculate_validation_ranking<E: From<DomainError>>(
    policy: &ComparisonTriggerPolicy,
    rows: &[ValidationRankingObservation<'_>],
    rules: &ValidationRules,
    reserved: usize,
    check: &dyn Fn() -> std::result::Result<(), E>,
) -> std::result::Result<ValidationRankingResult, E> {
    check()?;
    rules.validate()?;
    if rows.len() > rules.maximum_total_samples {
        return Err(capacity().into());
    }
    let direction = validation_ranking_direction(policy);
    if direction.is_none() && !rows.is_empty() {
        return Err(DomainError::new(
            "context_conflict",
            "validation_ranking_event",
            "undefined event cannot authorize positive or negative ranking observations",
        )
        .into());
    }
    let input_bytes = rows.iter().try_fold(std::mem::size_of_val(rows), |n, r| {
        n.checked_add(r.score.len()).ok_or_else(capacity)
    })?;
    let retained = budget(
        rules.maximum_frozen_bytes,
        &[
            reserved,
            input_bytes,
            rows.len() * std::mem::size_of::<Parsed>(),
            rules.maximum_total_samples / 8,
            128 * 1024,
        ],
    )?;
    let mut seen = vec![0u64; rules.maximum_total_samples / 64];
    let mut parsed = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        if i % rules.batch_size == 0 {
            check()?;
        }
        if row.ordinal >= rules.maximum_total_samples {
            return Err(capacity().into());
        }
        let flag = 1u64 << (row.ordinal % 64);
        if seen[row.ordinal / 64] & flag != 0 {
            return Err(DomainError::new(
                "context_conflict",
                "validation_ranking_ordinal",
                "ranking observations must have unique original ordinals",
            )
            .into());
        }
        seen[row.ordinal / 64] |= flag;
        parsed.push(Parsed {
            ordinal: row.ordinal,
            score: number(row.score)?.normalize(),
            positive: row.positive,
        });
    }
    check()?;
    parsed.sort_unstable_by(|a, b| {
        let scores = match direction {
            Some(ValidationRankingDirection::LowerPositive) => a.score.cmp(&b.score),
            _ => b.score.cmp(&a.score),
        };
        scores.then_with(|| a.ordinal.cmp(&b.ordinal))
    });
    check()?;
    let mut groups = 0;
    let mut positives = 0;
    for (i, row) in parsed.iter().enumerate() {
        if i % rules.batch_size == 0 {
            check()?;
        }
        groups += usize::from(i == 0 || parsed[i - 1].score != row.score);
        positives += usize::from(row.positive);
    }
    // Includes the native curve, canonical JSON tree and final encoded hash material.
    budget(rules.maximum_frozen_bytes, &[retained, groups * 2048])?;
    let mut input_hash = content_hash(&(VERSION, policy.content_hash(), rows.len()))?;
    for chunk in parsed.chunks(rules.batch_size) {
        check()?;
        let values: Vec<_> = chunk
            .iter()
            .map(|r| (r.ordinal, r.score.normalize().to_string(), r.positive))
            .collect();
        input_hash = content_hash(&(VERSION, &input_hash, values))?;
    }
    let mut curve = Vec::with_capacity(groups);
    let mut ap = exact::ApSum::new();
    let (mut start, mut tp) = (0, 0);
    while start < parsed.len() {
        check()?;
        let score = parsed[start].score;
        let mut end = start;
        let mut positive = 0;
        while end < parsed.len() && parsed[end].score == score {
            if end % rules.batch_size == 0 {
                check()?;
            }
            positive += usize::from(parsed[end].positive);
            end += 1;
        }
        tp += positive;
        curve.push(ValidationPrecisionRecallPoint {
            threshold: score.normalize().to_string(),
            tied_positive: positive,
            tied_negative: end - start - positive,
            true_positive: tp,
            false_positive: end - tp,
            precision: store(divide(Decimal::from(tp), Decimal::from(end))?),
            recall: if positives == 0 {
                None
            } else {
                Some(store(divide(Decimal::from(tp), Decimal::from(positives))?))
            },
        });
        if positives > 0 {
            ap.add(
                positive as u128 * tp as u128,
                positives as u128 * end as u128,
            )?;
        }
        start = end;
    }
    let average_precision = (positives > 0).then(|| ap.finish()).transpose()?;
    use ValidationRankingStatus::*;
    let status = if direction.is_none() {
        NotApplicable
    } else if rows.is_empty() {
        NoEligibleSamples
    } else if positives == 0 {
        NoPositiveSamples
    } else if average_precision
        .as_ref()
        .is_some_and(|a| a.error.is_some())
    {
        NumericalFailure
    } else {
        Scored
    };
    let mut result = ValidationRankingResult {
        version: VERSION.into(),
        original_policy: policy.clone(),
        direction,
        status,
        classes: match (positives, rows.len() - positives) {
            (0, 0) => ValidationRankingClasses::Empty,
            (0, _) => ValidationRankingClasses::NegativeOnly,
            (_, 0) => ValidationRankingClasses::PositiveOnly,
            _ => ValidationRankingClasses::Both,
        },
        eligible_samples: rows.len(),
        positive_samples: positives,
        negative_samples: rows.len() - positives,
        input_hash,
        curve,
        average_precision,
        content_hash: String::new(),
    };
    result.content_hash = content_hash(&(VERSION, &result))?;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_ranking_tests.rs"]
mod tests;
