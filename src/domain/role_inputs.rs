//! Immutable role inputs; current confirmations never rewrite the frozen prior pool.
use super::{
    daily_report::CandidateReport,
    error::{DomainError, Result},
    market_features::SecurityFeature,
    market_result::MarketRunRequest,
    member_request::MemberRunRequest,
    member_result::{FrozenSecurity, MemberRun, MemberWindowContext},
    member_rules::MemberRules,
    member_state::MemberState,
    member_window::{MemberWindow, align_window_recorded},
    policy::content_hash,
    role_request::{RoleRequest, RoleRules},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoleMemberInput {
    pub frozen: FrozenSecurity,
    pub member: MemberState,
    pub freeze_feature: Option<SecurityFeature>,
    pub evaluation_feature: Option<SecurityFeature>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoleInputs {
    pub run: MemberRun,
    pub member_request: MemberRunRequest,
    pub freeze: CandidateReport,
    pub evaluation: CandidateReport,
    pub freeze_market: MarketRunRequest,
    pub evaluation_market: MarketRunRequest,
    pub members: Vec<RoleMemberInput>,
}
pub(super) fn conflict(field: &str) -> DomainError {
    DomainError::new("context_conflict", field, "sealed role inputs differ")
}
pub(super) fn capacity(field: &str) -> DomainError {
    DomainError::new("capacity_exceeded", field, "roles exceed registered budget")
}
impl RoleInputs {
    pub fn validate(&self, r: &RoleRequest) -> Result<MemberWindow> {
        r.validate()?;
        let rules = RoleRules::baseline();
        let run = &self.run;
        run.validate_read(&r.context)?;
        self.member_request.validate_recorded()?;
        r.context.validate_report(&self.evaluation)?;
        run.frozen_context
            .freeze_context
            .validate_report(&self.freeze)?;
        let mr = &self.member_request;
        if run.id != r.member_run_id
            || run.evaluation_report_id != self.evaluation.id
            || run.freeze_report_id != self.freeze.id
            || run.rule_version != MemberRules::baseline().version
            || run.rule_hash != MemberRules::baseline().content_hash()?
            || run.theme_id != mr.theme_id
            || run.evidence_run_id != mr.evidence_run_id
            || run.previous_member_run_id != mr.previous_member_run_id
            || run.evaluation_report_id != mr.evaluation_report_id
            || run.freeze_report_id != mr.freeze_report_id
            || run.frozen_context.freeze_report_hash != self.freeze.content_hash
            || run.frozen_context.evaluation_report_hash != self.evaluation.content_hash
            || self.freeze.mode != self.evaluation.mode
            || self.freeze.as_of > self.evaluation.as_of
            || run.frozen_context.origin.theme_id()? != run.theme_id
        {
            return Err(conflict("role_parents"));
        }
        if self.members.len() > rules.max_members {
            return Err(capacity("role_members"));
        }
        if self.members.len() != run.expected_members {
            return Err(conflict("role_member_count"));
        }
        let mut codes = BTreeSet::new();
        for m in &self.members {
            m.frozen.validate()?;
            let code = &m.frozen.security_id;
            if !codes.insert(code.clone())
                || m.member.security_id != *code
                || m.member.discovered != m.frozen.discovered
                || m.member.valid_from.is_some_and(|t| t > r.context.as_of)
                || m.member
                    .confirmations
                    .iter()
                    .any(|c| c.confirmed_at > r.context.as_of)
                || m.frozen
                    .prior
                    .as_ref()
                    .is_some_and(|p| p.active.iter().any(|c| c.confirmed_at >= self.freeze.as_of))
            {
                return Err(conflict("role_membership"));
            }
            for (f, h, report) in [
                (
                    &m.freeze_feature,
                    &m.frozen.freeze_feature_hash,
                    &self.freeze,
                ),
                (
                    &m.evaluation_feature,
                    &m.frozen.evaluation_feature_hash,
                    &self.evaluation,
                ),
            ] {
                if f.as_ref().map(content_hash).transpose()? != *h {
                    return Err(conflict("role_feature_hash"));
                }
                if let Some(f) = f {
                    if f.security_id != *code
                        || f.session_date != report.session_date
                        || f.residuals.len() > 60
                    {
                        return Err(conflict("role_feature_context"));
                    }
                    let mut dates = BTreeSet::new();
                    for point in &f.residuals {
                        if point.date > report.session_date
                            || !dates.insert(point.date)
                            || point.fit.as_ref().is_some_and(|fit| {
                                fit.training_to >= point.date || fit.training_from > fit.training_to
                            })
                        {
                            return Err(conflict("role_residual_time"));
                        }
                    }
                }
            }
        }
        for (refs, formal) in [
            (&run.frozen_context.formal_references, true),
            (&run.frozen_context.response_references, false),
        ] {
            let mut seen = BTreeSet::new();
            if refs.len() > 8 {
                return Err(conflict("role_references"));
            }
            for reference in refs {
                let m = self
                    .members
                    .iter()
                    .find(|m| m.frozen.security_id == reference.security_id)
                    .ok_or_else(|| conflict("role_references"))?;
                if !seen.insert(&reference.security_id)
                    || (formal && m.frozen.formal_rank.is_none())
                    || (!formal && m.frozen.response_rank.is_none())
                {
                    return Err(conflict("role_references"));
                }
            }
        }
        let features = self
            .members
            .iter()
            .filter_map(|m| m.evaluation_feature.clone())
            .collect::<Vec<_>>();
        let codes = codes.into_iter().collect::<Vec<_>>();
        let window = align_window_recorded(
            mr,
            &self.freeze,
            &self.evaluation,
            &self.freeze_market,
            &self.evaluation_market,
            &features,
            &codes,
        )?;
        if content_hash(&MemberWindowContext::new(&window)?)?
            != content_hash(&run.frozen_context.window)?
        {
            return Err(conflict("role_window"));
        }
        if serde_json::to_vec(self)
            .map_err(|_| conflict("role_encoding"))?
            .len()
            > rules.max_input_bytes
        {
            return Err(capacity("role_bytes"));
        }
        Ok(window)
    }
    pub fn canonical_hash(&self, r: &RoleRequest) -> Result<String> {
        self.validate(r)?;
        let mut input = self.clone();
        input
            .members
            .sort_by(|a, b| a.frozen.security_id.cmp(&b.frozen.security_id));
        content_hash(&input)
    }
}
#[cfg(test)]
#[path = "role_input_tests.rs"]
pub(crate) mod tests;
