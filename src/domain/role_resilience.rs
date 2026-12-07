//! Shock-time prior identities and completed repair, never retrospective core assignment.
use super::{
    error::Result,
    member_pools::{ConfirmationBasis, confirmation_active},
    member_window::{MemberWindow, WindowStatus},
    role_evidence::*,
    role_inputs::{RoleInputs, RoleMemberInput},
    role_lead::peer_mean,
    role_request::RoleRules,
    role_simple::point,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;

fn active(input: &RoleInputs, row: &RoleMemberInput, date: NaiveDate, core: bool) -> Result<bool> {
    let Some(prior) = &row.frozen.prior else {
        return Ok(false);
    };
    for c in &prior.active {
        if core && matches!(c.basis, ConfirmationBasis::Responsive { .. }) {
            continue;
        }
        if c.confirmed_at < input.freeze.as_of
            && confirmation_active(
                c,
                if date == input.freeze.session_date {
                    input.freeze.as_of
                } else {
                    close(date)
                },
                date,
                &input.evaluation_market.calendar,
                input.member_request.rules.member_max_age_sessions,
            )?
            .is_ok()
        {
            return Ok(true);
        }
    }
    Ok(false)
}
pub fn resilience(
    input: &RoleInputs,
    row: &RoleMemberInput,
    w: &MemberWindow,
) -> Result<RoleEvidence> {
    let rules = RoleRules::baseline();
    let peer_ids = input
        .run
        .frozen_context
        .formal_references
        .iter()
        .filter(|p| p.security_id != row.frozen.security_id)
        .map(|p| p.security_id.clone())
        .collect::<Vec<_>>();
    let mut evidence = RoleEvidence::new(
        "resilience",
        input,
        w.dates.first().copied().unwrap_or(w.freeze_date),
        w.dates.last().copied().unwrap_or(w.freeze_date),
        RoleDetails::Resilience {
            peer_ids: peer_ids.clone(),
            events: vec![],
            pending_dates: vec![],
            mean_relative_shock: None,
            mean_relative_repair: None,
        },
    );
    if !active(input, row, w.freeze_date, true)? {
        evidence.reason("no_prior_independent_core");
        return Ok(evidence);
    }
    if peer_ids.len() < rules.minimum_peers {
        evidence.reason("formal_leave_one_out_peers_insufficient");
        return Ok(evidence);
    }
    if w.status == WindowStatus::Incomplete || w.dates.is_empty() {
        evidence.reason("shock_window_unavailable");
        return Ok(evidence);
    }
    let mut own = Vec::new();
    let mut peers = Vec::new();
    for date in &w.dates {
        let Some(p) = point(row, *date, w.freeze_date) else {
            evidence.reason("shock_history_missing");
            return Ok(evidence);
        };
        own.push(number(p.residual.as_deref().expect("point"))?);
        let Some(value) = peer_mean(input, &peer_ids, *date)? else {
            evidence.reason("frozen_peer_observation_missing");
            return Ok(evidence);
        };
        peers.push(value);
    }
    let mut events = Vec::new();
    let mut pending_dates = Vec::new();
    let mut relative_shocks = Vec::new();
    let mut relative_repairs = Vec::new();
    let mut t = 0;
    let mut expired_at_shock = false;
    while t < w.dates.len() {
        if peers[t] > number(&rules.shock_cutoff)? {
            t += 1;
            continue;
        }
        if !active(input, row, w.dates[t], true)? {
            evidence.reason("prior_core_expired_at_shock");
            expired_at_shock = true;
            t += 1;
            continue;
        }
        let mut peer_expired = false;
        for code in &peer_ids {
            let peer = input
                .members
                .iter()
                .find(|m| m.frozen.security_id == *code)
                .expect("validated reference");
            if !active(input, peer, w.dates[t], false)? {
                evidence.reason("formal_peer_expired_at_shock");
                peer_expired = true;
                break;
            }
        }
        if peer_expired {
            expired_at_shock = true;
            t += 1;
            continue;
        }
        let end = t + rules.repair_sessions;
        if end >= w.dates.len() {
            pending_dates.push(w.dates[t]);
            t += 1;
            continue;
        }
        let relative_shock = own[t].checked_sub(peers[t]).ok_or_else(arithmetic)?;
        let own_repair = sum(own[t + 1..=end].iter().copied())?;
        let peer_repair = sum(peers[t + 1..=end].iter().copied())?;
        let relative_repair = own_repair.checked_sub(peer_repair).ok_or_else(arithmetic)?;
        let mut repaired_peers = 0;
        for code in &peer_ids {
            let peer = input
                .members
                .iter()
                .find(|m| m.frozen.security_id == *code)
                .expect("validated reference");
            let changes = w.dates[t + 1..=end]
                .iter()
                .map(|d| {
                    number(
                        point(peer, *d, w.freeze_date)
                            .expect("complete peers")
                            .residual
                            .as_deref()
                            .expect("point"),
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            if sum(changes)? > Decimal::ZERO {
                repaired_peers += 1;
            }
        }
        events.push(ShockSample {
            date: w.dates[t],
            end: w.dates[end],
            own_shock: store(own[t]),
            peer_shock: store(peers[t]),
            relative_shock: store(relative_shock),
            own_repair: store(own_repair),
            peer_repair: store(peer_repair),
            relative_repair: store(relative_repair),
            repaired_peers,
            peer_count: peer_ids.len(),
            supported: relative_shock >= Decimal::ZERO && relative_repair >= Decimal::ZERO,
        });
        relative_shocks.push(relative_shock);
        relative_repairs.push(relative_repair);
        t = end + 1;
    }
    evidence.sample_count = events.len();
    let (shock_mean, repair_mean) = if events.is_empty() {
        if expired_at_shock {
            evidence.status = "unknown".into();
        } else {
            evidence.status = if pending_dates.is_empty() {
                "not_applicable"
            } else {
                "waiting_window"
            }
            .into();
            evidence.reason(if pending_dates.is_empty() {
                "no_registered_negative_shock"
            } else {
                "repair_window_not_finished"
            });
        }
        (None, None)
    } else {
        let s = mean(&relative_shocks)?;
        let r = mean(&relative_repairs)?;
        evidence.value = Some(store(s));
        evidence.status = if s > Decimal::ZERO && r >= Decimal::ZERO {
            "candidate"
        } else {
            "no_candidate"
        }
        .into();
        if evidence.status == "no_candidate" {
            evidence.reason("shock_or_repair_resilience_not_met");
        }
        (Some(store(s)), Some(store(r)))
    };
    evidence.details = RoleDetails::Resilience {
        peer_ids,
        events,
        pending_dates,
        mean_relative_shock: shock_mean,
        mean_relative_repair: repair_mean,
    };
    Ok(evidence)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        member_pools::{Confirmation, PriorMemberAssessment},
        member_state::MemberRole,
        record::Validity,
        role_inputs::tests::{fixture, refresh},
    };
    fn prior(input: &mut RoleInputs) {
        for row in &mut input.members {
            row.frozen.formal_rank = row.frozen.response_rank;
            row.frozen.prior = Some(PriorMemberAssessment {
                security_id: row.frozen.security_id.clone(),
                active: vec![Confirmation {
                    confirmed_at: input.freeze.as_of - chrono::Duration::days(1),
                    basis: ConfirmationBasis::CoreBusiness {
                        link_id: "a".repeat(64),
                        validity: Validity {
                            valid_from: input.freeze.as_of - chrono::Duration::days(2),
                            valid_to: None,
                        },
                    },
                }],
                excluded_reasons: vec![],
            });
        }
        input.run.frozen_context.formal_references =
            input.run.frozen_context.response_references.clone();
    }
    #[test]
    fn resilience_requires_prior_core_and_keeps_stock_and_group_repair_separate() {
        let (r, mut input) = fixture();
        let w = input.validate(&r).unwrap();
        input.members[0].member.membership = MemberRole::Core;
        assert_eq!(
            resilience(&input, &input.members[0], &w).unwrap().reasons,
            ["no_prior_independent_core"]
        );
        prior(&mut input);
        // A prior confirmation between close and the frozen as_of is already known at freeze.
        input.members[0].frozen.prior.as_mut().unwrap().active[0].confirmed_at =
            input.freeze.as_of - chrono::Duration::minutes(30);
        assert_eq!(
            resilience(&input, &input.members[0], &w).unwrap().status,
            "not_applicable"
        );
        for (i, row) in input.members.iter_mut().enumerate() {
            let p = &mut row.evaluation_feature.as_mut().unwrap().residuals;
            p[0].residual = Some(if i == 0 { "-0.01" } else { "-0.03" }.into());
            for p in &mut p[1..4] {
                p.residual = Some(if i == 0 { "0.01" } else { "-0.002" }.into());
            }
        }
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        let out = resilience(&input, &input.members[0], &w).unwrap();
        assert_eq!(out.status, "candidate");
        assert_eq!(out.value.as_deref(), Some("0.02"));
        let RoleDetails::Resilience { events, .. } = out.details else {
            panic!("details")
        };
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].repaired_peers, 0);
        assert_eq!(events[0].own_repair, "0.03");
        assert_eq!(events[0].peer_repair, "-0.006");
        if let ConfirmationBasis::CoreBusiness { validity, .. } =
            &mut input.members[0].frozen.prior.as_mut().unwrap().active[0].basis
        {
            validity.valid_to = Some(close(w.dates[0]));
        }
        assert_eq!(
            resilience(&input, &input.members[0], &w).unwrap().reasons,
            ["prior_core_expired_at_shock"]
        );
        // If expiry occurs only before a later shock, earlier completed shock events survive.
        for row in &mut input.members {
            let p = &mut row.evaluation_feature.as_mut().unwrap().residuals;
            p[10].residual = Some("-0.03".into());
        }
        if let ConfirmationBasis::CoreBusiness { validity, .. } =
            &mut input.members[0].frozen.prior.as_mut().unwrap().active[0].basis
        {
            validity.valid_to = Some(close(w.dates[9]));
        }
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        let preserved = resilience(&input, &input.members[0], &w).unwrap();
        assert_eq!(preserved.status, "candidate");
        assert!(
            preserved
                .reasons
                .iter()
                .any(|r| r == "prior_core_expired_at_shock")
        );
        let RoleDetails::Resilience { events, .. } = preserved.details else {
            panic!("details")
        };
        assert_eq!(events.len(), 1);
    }
    #[test]
    fn unfinished_shock_and_missing_fixed_peer_never_create_repair_evidence() {
        let (r, mut input) = fixture();
        prior(&mut input);
        for row in &mut input.members {
            row.evaluation_feature.as_mut().unwrap().residuals[18].residual = Some("-0.03".into());
        }
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        let out = resilience(&input, &input.members[0], &w).unwrap();
        assert_eq!(out.status, "waiting_window");
        assert!(out.value.is_none());
        input.members[1]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals[0]
            .residual = None;
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        assert_eq!(
            resilience(&input, &input.members[0], &w).unwrap().status,
            "unknown"
        );
    }
}
