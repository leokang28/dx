//! Append state at the evaluation cutoff; discoveries and old reports remain immutable.
use super::{
    daily_report::CandidateReport,
    error::{DomainError, Result},
    market_numeric as n,
    market_rules::CalendarSnapshot,
    member_core::CoreAssessment,
    member_null::{ResponseEvaluation, ResponseResult},
    member_pools::{
        Confirmation, ConfirmationBasis, FrozenPools, PriorMember, confirmation_active,
    },
    member_reference::RelativeStrength,
    member_request::MemberRunRequest,
    policy::content_hash,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberRole {
    Candidate,
    Core,
    Responsive,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberState {
    pub security_id: String,
    pub membership: MemberRole,
    pub discovered: bool,
    pub valid_from: Option<DateTime<Utc>>,
    pub confirmations: Vec<Confirmation>,
    pub core: Option<CoreAssessment>,
    pub response: Option<ResponseResult>,
    pub strength: RelativeStrength,
    pub reasons: Vec<String>,
}
fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "membership evidence and confirmation differ",
    )
}
fn is_core(c: &Confirmation) -> bool {
    !matches!(c.basis, ConfirmationBasis::Responsive { .. })
}
pub fn derive_members(
    request: &MemberRunRequest,
    pools: &FrozenPools,
    core: &[CoreAssessment],
    response: &ResponseEvaluation,
    strength: &[RelativeStrength],
    evaluation: &CandidateReport,
    calendar: &CalendarSnapshot,
) -> Result<Vec<MemberState>> {
    request.validate()?;
    derive_with_identity(
        request,
        &request.business_hash()?,
        MemberStateInputs {
            pools,
            core,
            response,
            strength,
            evaluation,
            calendar,
        },
    )
}

pub(crate) struct MemberStateInputs<'a> {
    pub pools: &'a FrozenPools,
    pub core: &'a [CoreAssessment],
    pub response: &'a ResponseEvaluation,
    pub strength: &'a [RelativeStrength],
    pub evaluation: &'a CandidateReport,
    pub calendar: &'a CalendarSnapshot,
}

#[cfg(test)]
pub(crate) fn derive_members_recorded(
    request: &MemberRunRequest,
    build: &str,
    input: MemberStateInputs<'_>,
) -> Result<Vec<MemberState>> {
    derive_with_identity(request, &request.business_hash_recorded(build)?, input)
}

fn derive_with_identity(
    request: &MemberRunRequest,
    business_hash: &str,
    input: MemberStateInputs<'_>,
) -> Result<Vec<MemberState>> {
    let MemberStateInputs {
        pools,
        core,
        response,
        strength,
        evaluation,
        calendar,
    } = input;
    calendar.validate()?;
    request.evaluation_context.validate_report(evaluation)?;
    if evaluation.id != request.evaluation_report_id
        || evaluation.content_hash != pools.evaluation_report_hash
    {
        return Err(conflict("evaluation_report"));
    }
    let discovery = pools
        .discovery
        .iter()
        .map(|m| (m.security_id.clone(), m))
        .collect::<BTreeMap<_, _>>();
    let prior = pools
        .prior_assessments
        .iter()
        .map(|m| (m.security_id.clone(), m))
        .collect::<BTreeMap<_, _>>();
    let core_by_id = core
        .iter()
        .map(|c| (c.security_id.clone(), c))
        .collect::<BTreeMap<_, _>>();
    let response_by_id = response
        .results
        .iter()
        .map(|r| (r.observation.security_id.clone(), r))
        .collect::<BTreeMap<_, _>>();
    let strength_by_id = strength
        .iter()
        .map(|s| (s.security_id.clone(), s))
        .collect::<BTreeMap<_, _>>();
    let codes = discovery
        .keys()
        .chain(prior.keys())
        .cloned()
        .collect::<BTreeSet<_>>();
    if codes.len() > request.rules.max_candidates
        || core_by_id.len() != core.len()
        || response_by_id.len() != response.results.len()
        || strength_by_id.len() != strength.len()
        || core_by_id.keys().ne(discovery.keys())
        || response_by_id.keys().ne(discovery.keys())
        || strength_by_id.keys().ne(codes.iter())
    {
        return Err(conflict("member_family"));
    }
    if response.null.status == "complete"
        && (response.null.completed != usize::from(request.rules.null_replicates)
            || response.null.requested != request.rules.null_replicates
            || response.null.maxima.len() != response.null.completed)
    {
        return Err(conflict("null_completeness"));
    }
    let mut output = Vec::new();
    let response_hash = content_hash(response)?;
    for code in codes {
        let current = core_by_id.get(&code).copied();
        let tested = response_by_id.get(&code).copied();
        let mut confirmations = Vec::new();
        let mut reasons = Vec::new();
        if let Some(old) = prior.get(&code) {
            reasons.extend(old.excluded_reasons.iter().cloned());
            for c in &old.active {
                if current.is_some_and(|c| c.conflict) && is_core(c) {
                    reasons.push("prior_core_conflicted_by_current_evidence".into());
                    continue;
                }
                match confirmation_active(
                    c,
                    evaluation.as_of,
                    evaluation.session_date,
                    calendar,
                    request.rules.member_max_age_sessions,
                )? {
                    Ok(()) => confirmations.push(c.clone()),
                    Err(reason) => reasons.push(reason),
                }
            }
        }
        if let Some(c) = current {
            if c.eligible != !c.confirmations.is_empty() || (c.conflict && c.eligible) {
                return Err(conflict("core_confirmation"));
            }
            if c.conflict {
                reasons.push("contradictory_source_statements".into());
            }
            for confirmation in &c.confirmations {
                let link_id = match &confirmation.basis {
                    ConfirmationBasis::CoreBusiness { link_id, .. }
                    | ConfirmationBasis::CoreNews { link_id, .. } => link_id,
                    _ => return Err(conflict("core_confirmation")),
                };
                if confirmation.confirmed_at != evaluation.as_of
                    || !discovery[&code].link_ids.contains(link_id)
                    || !c.links.iter().any(|l| l.link_id == *link_id && l.eligible)
                    || confirmation_active(
                        confirmation,
                        evaluation.as_of,
                        evaluation.session_date,
                        calendar,
                        request.rules.member_max_age_sessions,
                    )?
                    .is_err()
                {
                    return Err(conflict("core_confirmation"));
                }
                confirmations.push(confirmation.clone());
            }
        }
        if let Some(result) = tested {
            let complete = response.null.status == "complete";
            if !complete && (result.passed || result.max_statistic_tail.is_some()) {
                return Err(conflict("partial_response"));
            }
            if result.passed {
                let tail = result
                    .max_statistic_tail
                    .as_deref()
                    .map(n::number)
                    .transpose()?
                    .ok_or_else(|| conflict("response_tail"))?;
                let r = result
                    .observation
                    .correlation
                    .as_deref()
                    .map(n::number)
                    .transpose()?
                    .ok_or_else(|| conflict("response_correlation"))?;
                if result.observation.status != "qualified"
                    || result.observation.complete_observations
                        != usize::from(request.rules.validation_sessions)
                    || r < n::number(&request.rules.correlation_cutoff)?
                    || tail <= 0.
                    || tail > n::number(&request.rules.null_tail_cutoff)?
                {
                    return Err(conflict("response_pass"));
                }
                confirmations.push(Confirmation {
                    confirmed_at: evaluation.as_of,
                    basis: ConfirmationBasis::Responsive {
                        validation_hash: content_hash(&(business_hash, &response_hash, &code))?,
                        session_date: evaluation.session_date,
                    },
                });
            } else {
                reasons.push(if result.observation.status == "qualified" {
                    if complete {
                        "response_not_passed".into()
                    } else {
                        response
                            .null
                            .reason
                            .clone()
                            .unwrap_or_else(|| "response_control_incomplete".into())
                    }
                } else {
                    result.observation.status.clone()
                });
            }
        } else {
            reasons.push("prior_member_not_in_current_discovery".into());
        }
        let keyed = confirmations
            .into_iter()
            .map(|c| Ok((content_hash(&c)?, c)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let confirmations = keyed.into_values().collect::<Vec<_>>();
        let membership = if confirmations.iter().any(is_core) {
            MemberRole::Core
        } else if !confirmations.is_empty() {
            MemberRole::Responsive
        } else {
            MemberRole::Candidate
        };
        let valid_from = confirmations
            .iter()
            .filter(|c| membership != MemberRole::Core || is_core(c))
            .map(|c| c.confirmed_at)
            .min();
        reasons.sort();
        reasons.dedup();
        output.push(MemberState {
            security_id: code.clone(),
            membership,
            discovered: discovery.contains_key(&code),
            valid_from,
            confirmations,
            core: current.cloned(),
            response: tested.cloned(),
            strength: strength_by_id[&code].clone(),
            reasons,
        });
    }
    Ok(output)
}
pub fn prior_members(states: &[MemberState]) -> Vec<PriorMember> {
    states
        .iter()
        .filter(|m| !m.confirmations.is_empty())
        .map(|m| PriorMember {
            security_id: m.security_id.clone(),
            confirmations: m.confirmations.clone(),
        })
        .collect()
}

#[cfg(test)]
#[path = "member_state_tests.rs"]
mod tests;
