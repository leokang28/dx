//! Descriptive audit ratios. Unknown confirmations and unknown responses are distinct facts.
use super::{
    comparison_member_features::ComparisonMemberCounts,
    error::{DomainError, Result},
    state_numeric as n,
};
use rust_decimal::Decimal;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionRatioAbsence {
    NoSelectedMemberRun,
    EmptyOriginalPool,
    NoAssessedResponses,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AttributionRatio {
    Observed {
        numerator: usize,
        denominator: usize,
        value: String,
    },
    Unavailable {
        numerator: Option<usize>,
        denominator: Option<usize>,
        reason: AttributionRatioAbsence,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct AttributionMemberRates {
    pub confirmation_unknown_fraction: AttributionRatio,
    pub response_unknown_fraction: AttributionRatio,
    /// Only assessed responses; the complete pool and unknown fraction remain alongside it.
    pub known_response_pass_fraction: AttributionRatio,
}

fn conflict() -> DomainError {
    DomainError::new(
        "context_conflict",
        "attribution_member_counts",
        "original pool counts must remain complete",
    )
}
fn ratio(
    numerator: usize,
    denominator: usize,
    selected: bool,
    empty: AttributionRatioAbsence,
) -> Result<AttributionRatio> {
    if !selected || denominator == 0 {
        return Ok(AttributionRatio::Unavailable {
            numerator: selected.then_some(numerator),
            denominator: selected.then_some(denominator),
            reason: if selected {
                empty
            } else {
                AttributionRatioAbsence::NoSelectedMemberRun
            },
        });
    }
    Ok(AttributionRatio::Observed {
        numerator,
        denominator,
        value: n::store(n::divide(
            Decimal::from(numerator),
            Decimal::from(denominator),
        )?),
    })
}

/// Arithmetic only. The application must bind counts to actual original member evidence.
pub fn attribution_member_rates(
    counts: &ComparisonMemberCounts,
    selected: bool,
) -> Result<AttributionMemberRates> {
    let confirmed = counts
        .independently_confirmed
        .checked_add(counts.independently_failed)
        .and_then(|v| v.checked_add(counts.unknown))
        .ok_or_else(conflict)?;
    let assessed = counts
        .response_passed
        .checked_add(counts.response_failed)
        .ok_or_else(conflict)?;
    if confirmed != counts.original_pool
        || assessed.checked_add(counts.response_unknown) != Some(counts.original_pool)
        || (!selected && counts.original_pool != 0)
    {
        return Err(conflict());
    }
    let empty = AttributionRatioAbsence::EmptyOriginalPool;
    Ok(AttributionMemberRates {
        confirmation_unknown_fraction: ratio(
            counts.unknown,
            counts.original_pool,
            selected,
            empty,
        )?,
        response_unknown_fraction: ratio(
            counts.response_unknown,
            counts.original_pool,
            selected,
            empty,
        )?,
        known_response_pass_fraction: ratio(
            counts.response_passed,
            assessed,
            selected,
            if counts.original_pool == 0 {
                empty
            } else {
                AttributionRatioAbsence::NoAssessedResponses
            },
        )?,
    })
}

#[cfg(test)]
#[path = "validation_attribution_tests.rs"]
mod tests;
