//! Completed conditional comparisons; no future target or causal promotion.
use super::{
    error::Result,
    member_window::MemberWindow,
    role_evidence::*,
    role_inputs::{RoleInputs, RoleMemberInput},
    role_request::RoleRules,
    role_simple::{complete_points, point},
};
use chrono::NaiveDate;
use rust_decimal::Decimal;

pub(super) fn peer_mean(
    input: &RoleInputs,
    codes: &[String],
    date: NaiveDate,
) -> Result<Option<Decimal>> {
    let mut values = Vec::new();
    for code in codes {
        let Some(row) = input.members.iter().find(|r| r.frozen.security_id == *code) else {
            return Ok(None);
        };
        let Some(p) = point(row, date, input.freeze.session_date) else {
            return Ok(None);
        };
        values.push(number(p.residual.as_deref().expect("point"))?);
    }
    if values.len() < RoleRules::baseline().minimum_peers {
        return Ok(None);
    }
    Ok(Some(mean(&values)?))
}
pub fn historical_lead(
    input: &RoleInputs,
    row: &RoleMemberInput,
    w: &MemberWindow,
) -> Result<RoleEvidence> {
    let rules = RoleRules::baseline();
    let peer_ids = input
        .run
        .frozen_context
        .response_references
        .iter()
        .filter(|p| p.security_id != row.frozen.security_id)
        .map(|p| p.security_id.clone())
        .collect::<Vec<_>>();
    let reference_kind = match input.run.frozen_context.response_kind {
        super::member_reference::ReferenceKind::Bootstrap => "bootstrap",
        super::member_reference::ReferenceKind::PriorValidated => "prior_validated",
    }
    .to_string();
    let mut evidence = RoleEvidence::new(
        "historical_lead",
        input,
        w.dates.first().copied().unwrap_or(w.freeze_date),
        w.dates.last().copied().unwrap_or(w.freeze_date),
        RoleDetails::HistoricalLead {
            reference_kind: reference_kind.clone(),
            peer_ids: peer_ids.clone(),
            samples: vec![],
            event_count: 0,
            control_count: 0,
            event_mean: None,
            control_mean: None,
        },
    );
    if peer_ids.len() < rules.minimum_peers {
        evidence.reason("leave_one_out_peers_insufficient");
        return Ok(evidence);
    }
    let Some(own) = complete_points(input, row, w) else {
        evidence.reason("complete_target_window_required");
        return Ok(evidence);
    };
    let peers = w
        .dates
        .iter()
        .map(|d| peer_mean(input, &peer_ids, *d))
        .collect::<Result<Vec<_>>>()?;
    let Some(peers) = peers.into_iter().collect::<Option<Vec<_>>>() else {
        evidence.reason("frozen_peer_observation_missing");
        return Ok(evidence);
    };
    let mut events = Vec::new();
    let mut controls = Vec::new();
    let mut samples = Vec::new();
    for t in (0..w.dates.len() - rules.lead_horizon).step_by(rules.lead_horizon + 1) {
        let z = number(own[t].z.as_deref().expect("point"))?;
        let sample_kind = if peers[t] > Decimal::ZERO {
            "peer_already_positive"
        } else if z >= number(&rules.anomaly_z)? {
            events.push(peers[t + 1]);
            "event"
        } else if z.abs() < number(&rules.neutral_abs_z)? {
            controls.push(peers[t + 1]);
            "control"
        } else {
            "outside_registered_condition"
        };
        samples.push(LeadSample {
            date: w.dates[t],
            end: w.dates[t + 1],
            sample_kind: sample_kind.into(),
            own_z: own[t].z.clone().expect("point"),
            peer_same_day: store(peers[t]),
            peer_next_day: store(peers[t + 1]),
        });
    }
    evidence.sample_count = events.len() + controls.len();
    let event_mean = if events.is_empty() {
        None
    } else {
        Some(mean(&events)?)
    };
    let control_mean = if controls.is_empty() {
        None
    } else {
        Some(mean(&controls)?)
    };
    if events.len() < rules.minimum_lead_samples || controls.len() < rules.minimum_lead_samples {
        evidence.reason("conditional_samples_insufficient");
    } else {
        let difference = event_mean
            .expect("event samples")
            .checked_sub(control_mean.expect("control samples"))
            .ok_or_else(arithmetic)?;
        evidence.value = Some(store(difference));
        evidence.status = if difference > Decimal::ZERO {
            "candidate"
        } else {
            "no_candidate"
        }
        .into();
        if evidence.status == "no_candidate" {
            evidence.reason("no_positive_conditional_difference");
        }
    }
    evidence.details = RoleDetails::HistoricalLead {
        reference_kind,
        peer_ids,
        samples,
        event_count: events.len(),
        control_count: controls.len(),
        event_mean: event_mean.map(store),
        control_mean: control_mean.map(store),
    };
    Ok(evidence)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::role_inputs::tests::{fixture, refresh};
    #[test]
    fn completed_leading_groups_exclude_self_and_missing_or_future_responses() {
        let (r, mut input) = fixture();
        let w = input.validate(&r).unwrap();
        assert!(
            historical_lead(&input, &input.members[0], &w)
                .unwrap()
                .reasons
                .contains(&"conditional_samples_insufficient".into())
        );
        let mut only_self = input.clone();
        only_self.run.frozen_context.response_references.truncate(1);
        assert_eq!(
            historical_lead(&only_self, &only_self.members[0], &w)
                .unwrap()
                .reasons,
            ["leave_one_out_peers_insufficient"]
        );
        for row in &mut input.members {
            for (i, p) in row
                .evaluation_feature
                .as_mut()
                .unwrap()
                .residuals
                .iter_mut()
                .enumerate()
            {
                p.residual = Some(
                    if i % 2 == 0 {
                        "-0.001"
                    } else if i < 6 {
                        "0.02"
                    } else {
                        "0.001"
                    }
                    .into(),
                );
                p.z = Some("0".into());
            }
        }
        for i in [0, 2, 4] {
            input.members[0]
                .evaluation_feature
                .as_mut()
                .unwrap()
                .residuals[i]
                .z = Some("3".into());
        }
        // A very large own future residual must not contaminate the peer mean.
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals[1]
            .residual = Some("100".into());
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        let out = historical_lead(&input, &input.members[0], &w).unwrap();
        assert_eq!(out.status, "candidate");
        assert_eq!(out.value.as_deref(), Some("0.019"));
        assert!(
            matches!(out.details,RoleDetails::HistoricalLead{event_count:3,control_count:7,ref reference_kind,..} if reference_kind=="bootstrap")
        );
        input.members[1]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals[1]
            .residual = None;
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        assert_eq!(
            historical_lead(&input, &input.members[0], &w)
                .unwrap()
                .status,
            "unknown"
        );
        let mut unfinished = w;
        unfinished.dates.pop();
        unfinished.status = super::super::member_window::WindowStatus::WaitingWindow;
        assert!(
            historical_lead(&input, &input.members[0], &unfinished)
                .unwrap()
                .value
                .is_none()
        );
    }
}
