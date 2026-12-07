//! Inputs are immutable local projections. No lookup of current source tables is permitted.
use super::{
    daily_report::{CandidateReport, ReportReadContext},
    error::{DomainError, Result},
    explanation_request::{ExplanationRequest, ExplanationRules},
    market_features::SecurityFeature,
    member_pools::valid_digest,
    member_state::MemberState,
    policy::content_hash,
    theme_result::{ThemeLinkRow, ThemeObservationRow, ThemeRun},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExplanationSource {
    pub run: ThemeRun,
    pub links: Vec<ThemeLinkRow>,
    pub observations: Vec<ThemeObservationRow>,
    pub discovery: BTreeMap<String, BTreeSet<String>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExplanationMember {
    pub run_id: Uuid,
    pub evidence_run_id: Uuid,
    pub theme_id: String,
    pub evaluation_report_id: Uuid,
    pub context: ReportReadContext,
    pub sealed: bool,
    pub content_hash: Option<String>,
    pub rule_version: String,
    pub rule_hash: String,
    pub member: Option<MemberState>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExplanationInputs {
    pub report: CandidateReport,
    pub feature: Option<SecurityFeature>,
    pub sources: Vec<ExplanationSource>,
    pub members: Vec<ExplanationMember>,
}
pub(super) fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "explanation requires explicit compatible sealed inputs",
    )
}
pub(super) fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "explanation exceeds registered bound",
    )
}
impl ExplanationInputs {
    pub fn validate(&self, request: &ExplanationRequest) -> Result<()> {
        let request = request.normalized()?;
        let rules = ExplanationRules::baseline();
        request.context.validate_report(&self.report)?;
        if self.report.id != request.report_id || !valid_digest(&self.report.content_hash) {
            return Err(conflict("report"));
        }
        let ids = self
            .sources
            .iter()
            .map(|s| s.run.id)
            .collect::<BTreeSet<_>>();
        if ids.iter().copied().collect::<Vec<_>>() != request.evidence_run_ids
            || self.sources.len() != ids.len()
        {
            return Err(conflict("evidence_sources"));
        }
        let mids = self
            .members
            .iter()
            .map(|m| m.run_id)
            .collect::<BTreeSet<_>>();
        if mids.iter().copied().collect::<Vec<_>>() != request.member_run_ids
            || self.members.len() != mids.len()
        {
            return Err(conflict("member_sources"));
        }
        if self.feature.as_ref().is_some_and(|f| {
            f.security_id != request.security_id || f.session_date != self.report.session_date
        }) {
            return Err(conflict("market_feature"));
        }
        let mut owners = BTreeMap::new();
        let mut link_count = 0;
        let mut discovery_count = 0;
        for source in &self.sources {
            let r = &source.run;
            r.validate_read(&r.context)?;
            if r.rule_version != super::theme_result::THEME_RULE_VERSION
                || r.rule_hash != super::theme_result::theme_rule_hash()?
            {
                return Err(conflict("evidence_version"));
            }
            if r.context.as_of > request.context.as_of || r.context.mode != request.context.mode {
                return Err(conflict("evidence_time"));
            }
            let observations = source
                .observations
                .iter()
                .map(|o| (&o.id, o))
                .collect::<BTreeMap<_, _>>();
            if observations.len() != source.observations.len() {
                return Err(conflict("observation_identity"));
            }
            let themes = source
                .observations
                .iter()
                .map(|o| o.theme_id.clone())
                .collect::<BTreeSet<_>>();
            if source.discovery.keys().cloned().collect::<BTreeSet<_>>() != themes {
                return Err(conflict("discovery_scope"));
            }
            for o in &source.observations {
                o.validate()?;
            }
            for theme in &themes {
                if owners.insert(theme.clone(), r.id).is_some() {
                    return Err(conflict("ambiguous_theme_version"));
                }
            }
            let mut unique_links = BTreeSet::new();
            for l in &source.links {
                if !unique_links.insert(&l.id) || l.evidence.security_id != request.security_id {
                    return Err(conflict("security_link"));
                }
                let observation = observations
                    .get(&l.observation_id)
                    .ok_or_else(|| conflict("missing_observation"))?;
                l.validate_observation(observation)?;
                l.evidence.validate_context(r.report_id, r.dataset_id)?;
                if !l.evidence.visible_at(r.context.as_of, r.context.mode)?
                    || !source.discovery[&l.theme_id].contains(&request.security_id)
                {
                    return Err(conflict("original_evidence_scope"));
                }
            }
            link_count += source.links.len();
            for codes in source.discovery.values() {
                discovery_count += codes.len();
                for code in codes {
                    super::source_read::exchange_for_code(
                        code.strip_prefix("TEST.").unwrap_or(code),
                    )?;
                }
            }
        }
        if owners.len() > rules.max_themes
            || link_count > rules.max_links
            || discovery_count > rules.max_discovery_rows
        {
            return Err(capacity("input_rows"));
        }
        let mut member_themes = BTreeSet::new();
        for m in &self.members {
            let rules = super::member_rules::MemberRules::baseline();
            if m.rule_version != rules.version || m.rule_hash != rules.content_hash()? {
                return Err(conflict("member_version"));
            }
            if !m.sealed
                || m.content_hash.as_ref().is_none_or(|h| !valid_digest(h))
                || m.evaluation_report_id != request.report_id
                || m.context.as_of != request.context.as_of
                || m.context.mode != request.context.mode
                || m.context.input_manifest_id != request.context.input_manifest_id
                || !request.evidence_run_ids.contains(&m.evidence_run_id)
                || !member_themes.insert(&m.theme_id)
            {
                return Err(conflict("member_context"));
            }
            if m.member.is_some() && owners.get(&m.theme_id) != Some(&m.evidence_run_id) {
                return Err(conflict("member_origin"));
            }
            if let Some(member) = &m.member
                && (member.security_id != request.security_id
                    || member.valid_from.is_some_and(|t| t > request.context.as_of)
                    || member
                        .confirmations
                        .iter()
                        .any(|c| c.confirmed_at > request.context.as_of))
            {
                return Err(conflict("confirmation_time"));
            }
        }
        if serde_json::to_vec(self)
            .map_err(|_| conflict("encoding"))?
            .len()
            > rules.max_input_bytes
        {
            return Err(capacity("input_bytes"));
        }
        Ok(())
    }
    pub fn canonical_hash(&self, request: &ExplanationRequest) -> Result<String> {
        self.validate(request)?;
        let mut input = self.clone();
        input.sources.sort_by_key(|s| s.run.id);
        input.members.sort_by_key(|m| m.run_id);
        for s in &mut input.sources {
            s.links.sort_by(|a, b| a.id.cmp(&b.id));
            s.observations.sort_by(|a, b| a.id.cmp(&b.id));
        }
        content_hash(&input)
    }
}
#[cfg(test)]
#[path = "explanation_input_tests.rs"]
pub(crate) mod tests;
