//! Rebind saved numerical results to original sources, without rerunning old statistics.
use super::{
    error::{DomainError, Result},
    member_null::ResponseEvaluation,
    member_pools::FrozenPools,
    member_reference::FrozenReferences,
    member_response::restore_responses,
    member_rules::MemberRules,
    member_window::MemberWindow,
    policy::content_hash,
};
use rust_decimal::Decimal;

fn conflict() -> DomainError {
    DomainError::new(
        "context_conflict",
        "research_member_statistics",
        "recorded statistical control differs from original source binding",
    )
}
fn number(value: &str) -> Result<Decimal> {
    Decimal::from_str_exact(value).map_err(|_| conflict())
}

pub(crate) fn verify_statistics(
    pools: &FrozenPools,
    references: &FrozenReferences,
    window: &MemberWindow,
    response: &ResponseEvaluation,
    rules: &MemberRules,
) -> Result<()> {
    let observations = response
        .results
        .iter()
        .map(|r| r.observation.clone())
        .collect::<Vec<_>>();
    let prepared = restore_responses(pools, references, window, rules, &observations)?;
    let family = observations
        .iter()
        .map(|r| &r.security_id)
        .collect::<Vec<_>>();
    let null = &response.null;
    let full_products = (null.completed as u64)
        .checked_mul(null.eligible_count as u64)
        .and_then(|n| n.checked_mul(u64::from(rules.validation_sessions)))
        .ok_or_else(conflict)?;
    if null.method != rules.null_method
        || null.requested != rules.null_replicates
        || null.seed != rules.null_seed
        || null.candidate_count != family.len()
        || null.eligible_count != prepared.eligible.len()
        || null.family_hash != content_hash(&family)?
        || null.input_hash
            != content_hash(&(
                &prepared.securities,
                &prepared.series,
                &prepared.observations,
                rules.content_hash()?,
            ))?
        || null.completed != null.maxima.len()
        || null.completed > usize::from(rules.null_replicates)
        || null.maxima_hash != content_hash(&null.maxima)?
        || null.pair_products < full_products
        || null.pair_products > rules.pair_products_budget
        || !null
            .pair_products
            .is_multiple_of(u64::from(rules.validation_sessions))
    {
        return Err(conflict());
    }
    match null.status.as_str() {
        "complete"
            if null.completed == usize::from(rules.null_replicates)
                && null.eligible_count > 0
                && null.reason.is_none()
                && null.pair_products == full_products => {}
        "unavailable"
            if null.eligible_count == 0
                && null.completed == 0
                && null.pair_products == 0
                && null.reason.as_deref() == Some("no_complete_nonconstant_response_tests") => {}
        "incomplete"
            if null.eligible_count > 0
                && matches!(
                    null.reason.as_deref(),
                    Some(
                        "cancelled"
                            | "compute_time_budget"
                            | "pair_product_budget"
                            | "null_constant_reference"
                    )
                )
                && null.pair_products
                    <= full_products
                        + null.eligible_count as u64 * u64::from(rules.validation_sessions) => {}
        _ => return Err(conflict()),
    }
    let maxima = null
        .maxima
        .iter()
        .map(|v| number(v))
        .collect::<Result<Vec<_>>>()?;
    if maxima
        .iter()
        .any(|v| *v < Decimal::ZERO || *v > Decimal::ONE)
    {
        return Err(conflict());
    }
    for row in &response.results {
        let observed = row
            .observation
            .correlation
            .as_deref()
            .map(number)
            .transpose()?;
        if observed.is_some_and(|v| v < -Decimal::ONE || v > Decimal::ONE) {
            return Err(conflict());
        }
        let expected_tail = if null.status == "complete" {
            observed.map(|r| {
                Decimal::from(maxima.iter().filter(|v| **v >= r).count() + 1)
                    / Decimal::from(maxima.len() + 1)
            })
        } else {
            None
        };
        let tail = row.max_statistic_tail.as_deref().map(number).transpose()?;
        let passed = match (observed, expected_tail) {
            (Some(r), Some(t)) => {
                r >= number(&rules.correlation_cutoff)? && t <= number(&rules.null_tail_cutoff)?
            }
            _ => false,
        };
        if tail != expected_tail || row.passed != passed {
            return Err(conflict());
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "research_member_statistics_tests.rs"]
mod tests;
