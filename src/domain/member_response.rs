//! Independent response uses the entire target window and every frozen leave-one-out peer.
use super::{
    error::{DomainError, Result},
    market_correlation::CorrelationSeries,
    market_numeric as n,
    member_pools::FrozenPools,
    member_reference::{FrozenReferences, ReferenceKind},
    member_rules::MemberRules,
    member_window::{MemberWindow, WindowStatus},
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResponseGap {
    pub security_id: String,
    pub missing_dates: Vec<NaiveDate>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResponseObservation {
    pub security_id: String,
    pub reference_kind: ReferenceKind,
    pub peers: Vec<String>,
    pub status: String,
    pub reasons: Vec<String>,
    pub complete_observations: usize,
    pub gaps: Vec<ResponseGap>,
    pub correlation: Option<String>,
}
pub struct CompleteResponse {
    pub security_id: String,
    pub own: usize,
    pub peers: Vec<usize>,
}
pub struct PreparedResponses {
    pub observations: Vec<ResponseObservation>,
    /// All complete participating securities in code order, including fixed references.
    pub securities: Vec<String>,
    pub series: Vec<Vec<f64>>,
    pub eligible: Vec<CompleteResponse>,
}
pub(super) fn peer_mean(series: &[Vec<f64>], peers: &[usize], days: usize) -> Result<Vec<f64>> {
    (0..days)
        .map(|t| {
            let mean = n::sum(peers.iter().map(|i| series[*i][t])) / peers.len() as f64;
            if mean.is_finite() {
                Ok(mean)
            } else {
                Err(DomainError::invalid(
                    "peer_mean",
                    "finite residual mean required",
                ))
            }
        })
        .collect()
}
pub(super) fn correlation(a: &[f64], b: &[f64]) -> Result<Option<f64>> {
    CorrelationSeries::new(a.iter().copied().map(Some).collect())?
        .raw(&CorrelationSeries::new(
            b.iter().copied().map(Some).collect(),
        )?)?
        .map(n::quantize)
        .transpose()
}
pub fn prepare_responses(
    pools: &FrozenPools,
    references: &FrozenReferences,
    window: &MemberWindow,
    rules: &MemberRules,
) -> Result<PreparedResponses> {
    prepare_with(
        pools,
        references,
        window,
        rules,
        |_, series, own, peers, days| {
            let mean = peer_mean(series, peers, days)?;
            correlation(&series[own], &mean)
        },
    )
}

/// Reconstruct structure and input binding while retaining the original numeric result.
/// This does not recompute correlation, fit a model or rerun the original null draws.
pub(crate) fn restore_responses(
    pools: &FrozenPools,
    references: &FrozenReferences,
    window: &MemberWindow,
    rules: &MemberRules,
    recorded: &[ResponseObservation],
) -> Result<PreparedResponses> {
    let by_code: BTreeMap<_, _> = recorded
        .iter()
        .map(|r| (r.security_id.as_str(), r))
        .collect();
    if by_code.len() != recorded.len() || recorded.len() != pools.discovery.len() {
        return Err(DomainError::new(
            "context_conflict",
            "member_recorded_responses",
            "complete original response family required",
        ));
    }
    let prepared = prepare_with(pools, references, window, rules, |code, _, _, _, _| {
        let row = by_code.get(code).ok_or_else(|| {
            DomainError::new(
                "context_conflict",
                "member_recorded_responses",
                "original response missing",
            )
        })?;
        row.correlation.as_deref().map(n::number).transpose()
    })?;
    if super::policy::content_hash(&prepared.observations)?
        != super::policy::content_hash(&recorded)?
    {
        return Err(DomainError::new(
            "context_conflict",
            "member_recorded_responses",
            "original response structure differs from actual sources",
        ));
    }
    Ok(prepared)
}

fn prepare_with(
    pools: &FrozenPools,
    references: &FrozenReferences,
    window: &MemberWindow,
    rules: &MemberRules,
    mut evaluate: impl FnMut(&str, &[Vec<f64>], usize, &[usize], usize) -> Result<Option<f64>>,
) -> Result<PreparedResponses> {
    rules.validate()?;
    let days = usize::from(rules.validation_sessions);
    let reference_ids = references
        .response
        .iter()
        .map(|r| r.security_id.clone())
        .collect::<Vec<_>>();
    let required = pools
        .discovery
        .iter()
        .map(|m| m.security_id.clone())
        .chain(reference_ids.iter().cloned())
        .collect::<BTreeSet<_>>();
    if pools.discovery.len() > rules.max_candidates
        || references.session_date != window.freeze_date
        || reference_ids.len() > usize::from(rules.reference_cap)
        || reference_ids.iter().collect::<BTreeSet<_>>().len() != reference_ids.len()
        || window.dates.len() > days
        || (window.status == WindowStatus::Ready && window.dates.len() != days)
        || window.dates.windows(2).any(|d| d[0] >= d[1])
        || window
            .dates
            .iter()
            .any(|d| *d <= window.freeze_date || *d > window.evaluation_date)
    {
        return Err(DomainError::new(
            "context_conflict",
            "member_response",
            "fixed aligned window and references required",
        ));
    }
    let mut securities = Vec::new();
    let mut series = Vec::new();
    let mut index = BTreeMap::new();
    for code in &required {
        if let Some(s) = window.series.get(code) {
            if s.security_id != *code || s.residuals.len() != window.dates.len() {
                return Err(DomainError::invalid("response_series", "unaligned series"));
            }
            if s.residuals.iter().all(Option::is_some) && s.residuals.len() == days {
                index.insert(code.clone(), series.len());
                securities.push(code.clone());
                series.push(
                    s.residuals
                        .iter()
                        .map(|v| n::number(v.as_deref().expect("complete series")))
                        .collect::<Result<Vec<_>>>()?,
                );
            }
        }
    }
    let mut observations = Vec::new();
    let mut eligible = Vec::new();
    for member in &pools.discovery {
        let code = &member.security_id;
        let peers = reference_ids
            .iter()
            .filter(|p| *p != code)
            .cloned()
            .collect::<Vec<_>>();
        let mut out = ResponseObservation {
            security_id: code.clone(),
            reference_kind: references.response_kind,
            peers: peers.clone(),
            status: "incomplete".into(),
            reasons: vec![],
            complete_observations: 0,
            gaps: vec![],
            correlation: None,
        };
        if window.status != WindowStatus::Ready {
            out.status = match window.status {
                WindowStatus::WaitingWindow => "waiting_window",
                _ => "incomplete",
            }
            .into();
            out.reasons = window.reasons.clone();
            observations.push(out);
            continue;
        }
        if peers.len() < usize::from(rules.minimum_peers)
            || reference_ids.len() <= usize::from(rules.minimum_peers)
        {
            out.status = "reference_insufficient".into();
            out.reasons
                .push("frozen_leave_one_out_reference_insufficient".into());
            observations.push(out);
            continue;
        }
        for required in std::iter::once(code).chain(peers.iter()) {
            let missing = window
                .dates
                .iter()
                .enumerate()
                .filter_map(|(i, d)| {
                    window
                        .series
                        .get(required)
                        .and_then(|s| s.residuals[i].as_ref())
                        .is_none()
                        .then_some(*d)
                })
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                out.gaps.push(ResponseGap {
                    security_id: required.clone(),
                    missing_dates: missing,
                });
            }
        }
        out.complete_observations = window
            .dates
            .iter()
            .filter(|date| out.gaps.iter().all(|g| !g.missing_dates.contains(date)))
            .count();
        if !out.gaps.is_empty() {
            out.reasons
                .push("full_window_and_all_fixed_peers_required".into());
            observations.push(out);
            continue;
        }
        let own = index[code];
        let peer_indices = peers.iter().map(|p| index[p]).collect::<Vec<_>>();
        match evaluate(code, &series, own, &peer_indices, days)? {
            Some(value) => {
                out.status = "qualified".into();
                out.correlation = Some(n::store(value)?);
                eligible.push(CompleteResponse {
                    security_id: code.clone(),
                    own,
                    peers: peer_indices,
                });
            }
            None => {
                out.status = "constant_series".into();
                out.reasons
                    .push("nonconstant_own_and_reference_series_required".into());
            }
        }
        observations.push(out);
    }
    Ok(PreparedResponses {
        observations,
        securities,
        series,
        eligible,
    })
}

#[cfg(test)]
#[path = "member_response_tests.rs"]
pub(crate) mod tests;
