//! Original state membership projection and independently proven, still-active confirmations.
use super::{
    research_market_report::ResearchMarketReport,
    research_members::ResearchMemberRun,
    research_state_episodes::StateEpisodeOrigins,
    research_states::{ResearchStateInventory, ResearchStateRun},
};
use crate::domain::{
    error::Result,
    market_rules::CalendarSnapshot,
    member_pools::confirmation_active,
    member_result::MemberCounts,
    member_rules::MemberRules,
    member_window::residual_contract,
    policy::content_hash,
    research_member_independence::{ResearchConfirmationProof, ResearchMemberIndependence},
    research_rules::ResearchRules,
    state_inputs::{StateMember, bounded_encoding, conflict},
    state_projection::project_confirmed,
    theme_evidence::ThemeOrigin,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

pub use crate::domain::research_state_qualification::{
    ResearchStateActiveMember, ResearchStateMemberProjection, ResearchStateMemberWindow,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateMemberInputs {
    pub inventory: ResearchStateInventory,
    pub state_market_material_hash: String,
    pub episode_material_hash: String,
    pub selected_member_runs: Vec<Uuid>,
    pub member_inventory_hash: String,
    pub member_material_hash: String,
    /// Complete physical predecessor closure, including original failed/unknown assessments.
    pub proofs: Vec<ResearchMemberIndependence>,
    pub windows: Vec<ResearchStateMemberWindow>,
    pub latest_member_received_at: Option<DateTime<Utc>>,
    pub content_hash: String,
}
impl ResearchStateMemberInputs {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        content_hash(&(
            "research-state-member-inputs-v1",
            &self.inventory,
            &self.state_market_material_hash,
            &self.episode_material_hash,
            &self.selected_member_runs,
            &self.member_inventory_hash,
            &self.member_material_hash,
            &self.proofs,
            &self.windows,
            self.latest_member_received_at,
        ))
    }
}

fn validate_source(
    source: &ResearchMemberRun,
    report: &ResearchMarketReport,
    origin: &ThemeOrigin,
    current: bool,
) -> Result<()> {
    let run = &source.run;
    if run.frozen_context.origin != *origin
        || run.context.mode != report.report.mode
        || run.rule_hash != MemberRules::baseline().content_hash()?
        || run.frozen_context.window.return_policy_hash
            != content_hash(&report.market_request.return_policy)?
        || run.frozen_context.window.residual_contract_hash
            != residual_contract(&report.market_request.rules)?
        || run
            .summary
            .as_ref()
            .is_none_or(|s| s.counts != MemberCounts::from_rows(&source.rows.members))
        || if current {
            run.context.as_of != report.report.as_of
                || run.evaluation_report_id != report.report.id
                || run.frozen_context.evaluation_report_hash != report.report.content_hash
        } else {
            run.context.as_of >= report.report.as_of
        }
    {
        return Err(conflict("research_state_member_source"));
    }
    Ok(())
}

fn active_confirmations<'a>(
    proofs: &'a [ResearchConfirmationProof],
    at: DateTime<Utc>,
    calendar: &CalendarSnapshot,
) -> Result<Vec<&'a ResearchConfirmationProof>> {
    let date = at.with_timezone(&chrono_tz::Asia::Shanghai).date_naive();
    let mut active = Vec::new();
    for proof in proofs {
        if confirmation_active(
            &proof.confirmation,
            at,
            date,
            calendar,
            MemberRules::baseline().member_max_age_sessions,
        )?
        .is_ok()
        {
            active.push(proof);
        }
    }
    Ok(active)
}

fn qualify(
    source: &ResearchMemberRun,
    proof: &ResearchMemberIndependence,
    projected: &[StateMember],
    at: DateTime<Utc>,
    calendar: &CalendarSnapshot,
) -> Result<ResearchStateMemberProjection> {
    if proof.run_id != source.run.id
        || proof.original_run_hash != source.run.prepared_hash
        || proof.as_of != source.run.context.as_of
        || proof.members.len() != source.rows.members.len()
    {
        return Err(conflict("research_state_member_proof"));
    }
    let by_security: BTreeMap<_, _> = proof
        .members
        .iter()
        .map(|m| (m.security_id.as_str(), m))
        .collect();
    let mut members = Vec::with_capacity(projected.len());
    for original in projected {
        let assessment = by_security
            .get(original.security_id.as_str())
            .ok_or_else(|| conflict("research_state_member_proof"))?;
        let active = active_confirmations(&assessment.confirmations, at, calendar)?;
        let confirmations: Vec<_> = active.iter().map(|p| &p.confirmation).collect();
        if active.is_empty() || content_hash(&confirmations)? != original.evidence_hash {
            return Err(conflict("research_state_member_active_confirmations"));
        }
        let mut all = Vec::new();
        let mut independent = Vec::new();
        for p in active {
            let hash = content_hash(&p.confirmation)?;
            if p.independent {
                independent.push(hash.clone());
            }
            all.push(hash);
        }
        all.sort();
        independent.sort();
        members.push(ResearchStateActiveMember {
            security_id: original.security_id.clone(),
            active_confirmation_hashes: all,
            independence_proven: !independent.is_empty(),
            independent_confirmation_hashes: independent,
        });
    }
    Ok(ResearchStateMemberProjection {
        source_run_id: Some(source.run.id),
        as_of: at,
        members,
    })
}

/// Requires the original market/episode projections and complete c6 source/ancestry proofs.
/// It never replaces the original pool or turns the original M3 evidence flag into M4 qualification.
pub fn verify_state_membership(
    state: &ResearchStateRun,
    origins: &StateEpisodeOrigins,
    reports: &BTreeMap<Uuid, ResearchMarketReport>,
    members: &BTreeMap<Uuid, ResearchMemberRun>,
    proofs: &BTreeMap<Uuid, ResearchMemberIndependence>,
) -> Result<ResearchStateMemberWindow> {
    let input = &state.input.input;
    if origins.days.len() != input.days.len() || input.days.is_empty() {
        return Err(conflict("research_state_member_origins"));
    }
    let empty = |at| ResearchStateMemberProjection {
        source_run_id: None,
        as_of: at,
        members: vec![],
    };
    let first = &input.days[0];
    let frozen = if let Some(id) = state.request.prior_member_run_id {
        let source = members
            .get(&id)
            .ok_or_else(|| conflict("research_state_member_missing"))?;
        let report = reports
            .get(&first.report_id)
            .ok_or_else(|| conflict("research_state_member_report"))?;
        validate_source(source, report, &origins.days[0], false)?;
        let (pool, exclusions) = project_confirmed(
            &source.rows.members,
            source.run.context.as_of,
            first.as_of,
            &input.calendar,
        )?;
        if Some(&source.run.prepared_hash) != input.prior_member_hash.as_ref()
            || Some(source.run.context.as_of) != input.prior_member_as_of
            || content_hash(&pool)? != content_hash(&input.pool)?
            || content_hash(&exclusions)? != content_hash(&state.input.pool_exclusions)?
        {
            return Err(conflict("research_state_member_frozen_projection"));
        }
        qualify(
            source,
            proofs
                .get(&id)
                .ok_or_else(|| conflict("research_state_member_proof"))?,
            &pool,
            first.as_of,
            &input.calendar,
        )?
    } else {
        if !input.pool.is_empty()
            || !state.input.pool_exclusions.is_empty()
            || input.prior_member_hash.is_some()
            || input.prior_member_as_of.is_some()
        {
            return Err(conflict("research_state_member_frozen_projection"));
        }
        empty(first.as_of)
    };
    let mut days = Vec::with_capacity(input.days.len());
    for (index, day) in input.days.iter().enumerate() {
        let selected = state.request.sources[index].member_run_id;
        if day.confirmation_complete != selected.is_some()
            || day.independent_evidence != Some(!input.pool.is_empty() || !day.confirmed.is_empty())
        {
            return Err(conflict("research_state_member_original_flags"));
        }
        let projected = if let Some(id) = selected {
            let source = members
                .get(&id)
                .ok_or_else(|| conflict("research_state_member_missing"))?;
            let report = reports
                .get(&day.report_id)
                .ok_or_else(|| conflict("research_state_member_report"))?;
            validate_source(source, report, &origins.days[index], true)?;
            let (confirmed, _) = project_confirmed(
                &source.rows.members,
                source.run.context.as_of,
                day.as_of,
                &input.calendar,
            )?;
            if day.confirmation_source_hash.as_ref() != Some(&source.run.prepared_hash)
                || content_hash(&confirmed)? != content_hash(&day.confirmed)?
            {
                return Err(conflict("research_state_member_current_projection"));
            }
            qualify(
                source,
                proofs
                    .get(&id)
                    .ok_or_else(|| conflict("research_state_member_proof"))?,
                &confirmed,
                day.as_of,
                &input.calendar,
            )?
        } else {
            if day.confirmation_source_hash.is_some() || !day.confirmed.is_empty() {
                return Err(conflict("research_state_member_current_projection"));
            }
            empty(day.as_of)
        };
        days.push(projected);
    }
    Ok(ResearchStateMemberWindow {
        state_run_id: state.id,
        frozen,
        days,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::member_pools::{Confirmation, ConfirmationBasis};
    use chrono::Duration;

    // Synthetic all-open calendar; no claim about the actual exchange schedule.
    fn calendar() -> CalendarSnapshot {
        let from = "2026-11-01".parse().unwrap();
        let days = (0..45).map(|i| (from + Duration::days(i), true)).collect();
        CalendarSnapshot {
            version: "synthetic-confirmation-age".into(),
            source: "synthetic".into(),
            observed_at: "2026-12-15T08:00:00Z".parse().unwrap(),
            from,
            to: from + Duration::days(45),
            source_content_hash: content_hash(&days).unwrap(),
            days,
        }
    }

    fn confirmations() -> Vec<ResearchConfirmationProof> {
        let confirmed_at = "2026-11-21T08:00:00Z".parse().unwrap();
        [
            (
                true,
                ConfirmationBasis::CoreNews {
                    link_id: "a".repeat(64),
                    published_at: "2026-11-01T07:00:00Z".parse().unwrap(),
                },
            ),
            (
                false,
                ConfirmationBasis::Responsive {
                    validation_hash: "b".repeat(64),
                    session_date: "2026-11-21".parse().unwrap(),
                },
            ),
        ]
        .into_iter()
        .map(|(independent, basis)| ResearchConfirmationProof {
            confirmation: Confirmation {
                confirmed_at,
                basis,
            },
            origin_run_id: Uuid::from_u128(1),
            origin_run_hash: "c".repeat(64),
            independent,
            limitations: if independent {
                vec![]
            } else {
                vec!["synthetic_bootstrap".into()]
            },
        })
        .collect()
    }

    #[test]
    fn state_member_expired_core_cannot_qualify_active_bootstrap() {
        let calendar = calendar();
        calendar.validate().unwrap();
        let proofs = confirmations();
        let at = "2026-11-21T08:00:00Z".parse().unwrap();
        let at_original = active_confirmations(&proofs, at, &calendar).unwrap();
        assert_eq!(at_original.len(), 2);
        assert!(at_original.iter().any(|p| p.independent));
        let frozen = active_confirmations(&proofs, at + Duration::days(1), &calendar).unwrap();
        assert_eq!(frozen.len(), 1);
        assert!(!frozen[0].independent);
        assert!(matches!(
            frozen[0].confirmation.basis,
            ConfirmationBasis::Responsive { .. }
        ));
        assert_ne!(
            content_hash(
                &at_original
                    .iter()
                    .map(|p| &p.confirmation)
                    .collect::<Vec<_>>()
            )
            .unwrap(),
            content_hash(&frozen.iter().map(|p| &p.confirmation).collect::<Vec<_>>()).unwrap()
        );
    }

    #[test]
    fn state_member_current_confirmation_cannot_precede_its_exact_time() {
        let proofs = confirmations();
        let at = proofs[0].confirmation.confirmed_at;
        assert!(
            active_confirmations(&proofs, at - Duration::milliseconds(1), &calendar())
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            active_confirmations(&proofs, at, &calendar())
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn state_member_missing_calendar_does_not_make_age_zero() {
        let proofs = confirmations();
        let calendar = calendar();
        let after = "2026-12-16T08:00:00Z".parse().unwrap();
        assert!(
            active_confirmations(&proofs, after, &calendar)
                .unwrap()
                .is_empty()
        );
    }
}
