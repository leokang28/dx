use super::{
    error::Result,
    member_result::MemberWindowContext,
    member_state::MemberRole,
    policy::content_hash,
    role_evidence::{ROLE_KINDS, RoleEvidence, number},
    role_inputs::{RoleInputs, capacity, conflict},
    role_lead,
    role_request::{RoleRequest, RoleRules},
    role_resilience, role_simple,
    theme_evidence::ThemeOrigin,
};
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoleSource {
    pub theme_id: String,
    pub origin: ThemeOrigin,
    pub evidence_run_id: Uuid,
    pub evidence_content_hash: String,
    pub member_content_hash: String,
    pub freeze_report_id: Uuid,
    pub freeze_report_hash: String,
    pub evaluation_report_id: Uuid,
    pub evaluation_report_hash: String,
    pub member_rule_hash: String,
    pub target_window: MemberWindowContext,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoleMember {
    pub security_id: String,
    pub membership: MemberRole,
    pub membership_valid_from: Option<DateTime<Utc>>,
    pub discovered: bool,
    pub member_result_hash: String,
    pub frozen_security_hash: String,
    pub freeze_feature_hash: Option<String>,
    pub evaluation_feature_hash: Option<String>,
    pub evidence: Vec<RoleEvidence>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoleCounts {
    pub members: usize,
    pub evidence: usize,
    pub statuses: BTreeMap<String, BTreeMap<String, usize>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoleResult {
    pub request: RoleRequest,
    pub source: RoleSource,
    pub rule_hash: String,
    pub input_hash: String,
    pub content_hash: String,
    pub build_fingerprint: String,
    pub time_basis: String,
    pub causal_status: String,
    pub limitations: Vec<String>,
    pub unavailable_capabilities: Vec<String>,
    pub counts: RoleCounts,
    pub members: Vec<RoleMember>,
}
impl RoleResult {
    pub fn fingerprint(&self) -> Result<String> {
        let mut result = self.clone();
        result.content_hash.clear();
        content_hash(&result)
    }
}
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum RankValue {
    Date(NaiveDate),
    Number(Decimal),
}
fn ranks(members: &mut [RoleMember]) -> Result<()> {
    for (kind_index, kind) in ROLE_KINDS.iter().enumerate() {
        let mut values = Vec::new();
        for (index, m) in members.iter().enumerate() {
            let e = &m.evidence[kind_index];
            if e.status != "candidate" {
                continue;
            }
            let raw = e
                .value
                .as_deref()
                .ok_or_else(|| conflict("role_rank_value"))?;
            let value = if *kind == "first_response" {
                RankValue::Date(raw.parse().map_err(|_| conflict("role_rank_date"))?)
            } else {
                RankValue::Number(number(raw)?)
            };
            values.push((index, value, m.security_id.clone()));
        }
        values.sort_by(|a, b| {
            if *kind == "first_response" {
                a.1.cmp(&b.1)
            } else {
                b.1.cmp(&a.1)
            }
            .then(a.2.cmp(&b.2))
        });
        let mut rank = 0;
        for (position, (index, value, _)) in values.iter().enumerate() {
            if position == 0 || values[position - 1].1 != *value {
                rank = position + 1;
            }
            members[*index].evidence[kind_index].rank = Some(rank);
        }
    }
    Ok(())
}
pub fn identify_roles(r: &RoleRequest, input: &RoleInputs, build: &str) -> Result<RoleResult> {
    let window = input.validate(r)?;
    let input_hash = input.canonical_hash(r)?;
    let mut members = Vec::new();
    for row in &input.members {
        let evidence = vec![
            role_simple::first_response(input, row, &window)?,
            role_lead::historical_lead(input, row, &window)?,
            role_simple::elasticity(input, row, &window)?,
            role_simple::liquidity(input, row)?,
            role_simple::trend(input, row, &window)?,
            role_resilience::resilience(input, row, &window)?,
        ];
        for e in &evidence {
            if e.window_start > e.window_end
                || e.window_end > r.context.as_of
                || e.available_at > r.context.as_of
            {
                return Err(conflict("role_evidence_time"));
            }
        }
        members.push(RoleMember {
            security_id: row.member.security_id.clone(),
            membership: row.member.membership,
            membership_valid_from: row.member.valid_from,
            discovered: row.member.discovered,
            member_result_hash: content_hash(&row.member)?,
            frozen_security_hash: content_hash(&row.frozen)?,
            freeze_feature_hash: row.frozen.freeze_feature_hash.clone(),
            evaluation_feature_hash: row.frozen.evaluation_feature_hash.clone(),
            evidence,
        });
    }
    members.sort_by(|a, b| a.security_id.cmp(&b.security_id));
    ranks(&mut members)?;
    let mut statuses: BTreeMap<String, BTreeMap<String, usize>> = ROLE_KINDS
        .iter()
        .map(|k| (k.to_string(), BTreeMap::new()))
        .collect();
    for m in &members {
        for e in &m.evidence {
            *statuses
                .get_mut(&e.kind)
                .expect("registered role")
                .entry(e.status.clone())
                .or_default() += 1;
        }
    }
    let run = &input.run;
    let mut out = RoleResult {
        request: r.clone(),
        source: RoleSource {
            theme_id: run.theme_id.clone(),
            origin: run.frozen_context.origin.clone(),
            evidence_run_id: run.evidence_run_id,
            evidence_content_hash: run.frozen_context.evidence_content_hash.clone(),
            member_content_hash: run.content_hash.clone().expect("sealed"),
            freeze_report_id: input.freeze.id,
            freeze_report_hash: input.freeze.content_hash.clone(),
            evaluation_report_id: input.evaluation.id,
            evaluation_report_hash: input.evaluation.content_hash.clone(),
            member_rule_hash: run.rule_hash.clone(),
            target_window: run.frozen_context.window.clone(),
        },
        rule_hash: RoleRules::baseline().content_hash()?,
        input_hash,
        content_hash: String::new(),
        build_fingerprint: build.into(),
        time_basis: "exploratory_frozen_reports_not_actual_receipt".into(),
        causal_status: "unidentified".into(),
        limitations: vec![
            "selected_frozen_theme_scope_not_entire_market".into(),
            "role_candidates_do_not_promote_membership".into(),
            "market_only_no_industry_style_or_shared_news_control".into(),
            "conditional_comparison_not_significance_or_causal_influence".into(),
            "residual_sums_not_executable_total_returns".into(),
            "daily_ties_no_intraday_order".into(),
            "no_unique_leader_or_composite_weight".into(),
            "not_out_of_sample_validated".into(),
        ],
        unavailable_capabilities: vec![
            "intraday_order".into(),
            "order_book_depth".into(),
            "historical_limit_board_sentiment".into(),
            "execution_impact_and_fill_guarantee".into(),
        ],
        counts: RoleCounts {
            members: members.len(),
            evidence: members.len() * ROLE_KINDS.len(),
            statuses,
        },
        members,
    };
    out.content_hash = out.fingerprint()?;
    if serde_json::to_vec(&out)
        .map_err(|_| conflict("role_output_encoding"))?
        .len()
        > RoleRules::baseline().max_output_bytes
    {
        return Err(capacity("role_output"));
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::role_inputs::tests::{fixture, refresh};
    #[test]
    fn all_six_roles_keep_ties_exact_amount_ranks_and_canonical_hash() {
        let (r, mut input) = fixture();
        for row in &mut input.members {
            let p = &mut row.evaluation_feature.as_mut().unwrap().residuals[2];
            p.z = Some("3".into());
            p.residual = Some("0.01".into());
        }
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .activity
            .median_amount = Some("9007199254740993.0001".into());
        input.members[1]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .activity
            .median_amount = Some("9007199254740993.0002".into());
        refresh(&mut input);
        let out = identify_roles(&r, &input, "synthetic").unwrap();
        assert_eq!(out.counts.evidence, 30);
        assert!(
            out.members
                .iter()
                .all(|m| m.evidence[0].rank == Some(1) && m.evidence[2].rank == Some(1))
        );
        assert_eq!(out.members[0].evidence[3].rank, Some(2));
        assert_eq!(out.members[1].evidence[3].rank, Some(1));
        assert!(
            out.members
                .iter()
                .flat_map(|m| &m.evidence)
                .all(|e| e.window_end <= r.context.as_of && e.available_at <= r.context.as_of)
        );
        input.members.reverse();
        assert_eq!(
            out.content_hash,
            identify_roles(&r, &input, "synthetic")
                .unwrap()
                .content_hash
        );
        assert_eq!(out.content_hash, out.fingerprint().unwrap());
    }
}
