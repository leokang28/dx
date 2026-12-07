//! Bounded staged rows and an immutable manifest binding every source and output identity.
use super::{
    daily_report::ReportReadContext,
    error::{DomainError, Result},
    member_null::MemberNullSummary,
    member_pools::{PriorMemberAssessment, valid_digest},
    member_reference::{ReferenceKind, ReferenceMember},
    member_request::MemberRunRequest,
    member_state::{MemberRole, MemberState},
    member_window::{MemberWindow, WindowStatus},
    policy::content_hash,
    theme_evidence::ThemeOrigin,
    time::validate_timestamp,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberObservationRef {
    pub observation_id: String,
    pub source_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberLinkRef {
    pub link_id: String,
    pub observation_id: String,
    pub security_id: String,
    pub source_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrozenSecurity {
    pub security_id: String,
    pub discovered: bool,
    pub discovery_link_ids: Vec<String>,
    pub prior: Option<PriorMemberAssessment>,
    pub formal_rank: Option<u16>,
    pub response_rank: Option<u16>,
    pub formal_exclusion: Option<String>,
    pub bootstrap_exclusion: Option<String>,
    pub freeze_feature_hash: Option<String>,
    pub evaluation_feature_hash: Option<String>,
}
impl FrozenSecurity {
    pub fn validate(&self) -> Result<()> {
        super::source_read::exchange_for_code(
            self.security_id
                .strip_prefix("TEST.")
                .unwrap_or(&self.security_id),
        )?;
        if self.discovered == self.discovery_link_ids.is_empty()
            || (!self.discovered && self.prior.is_none())
            || self
                .prior
                .as_ref()
                .is_some_and(|p| p.security_id != self.security_id)
            || self.formal_rank.is_some_and(|r| {
                !(1..=8).contains(&r) || self.prior.as_ref().is_none_or(|p| p.active.is_empty())
            })
            || self.response_rank.is_some_and(|r| !(1..=8).contains(&r))
            || self.discovery_link_ids.windows(2).any(|p| p[0] >= p[1])
            || self.discovery_link_ids.iter().any(|id| !valid_digest(id))
            || [&self.freeze_feature_hash, &self.evaluation_feature_hash]
                .into_iter()
                .flatten()
                .any(|h| !valid_digest(h))
        {
            return Err(conflict("frozen_security"));
        }
        bounded(self, 512 * 1024, "frozen_security")
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberWindowContext {
    pub status: WindowStatus,
    pub reasons: Vec<String>,
    pub freeze_date: NaiveDate,
    pub evaluation_date: NaiveDate,
    pub dates: Vec<NaiveDate>,
    pub ended_sessions: usize,
    pub residual_contract_hash: String,
    pub return_policy_hash: String,
    pub calendar_hash: String,
    pub input_hash: String,
}
impl MemberWindowContext {
    pub fn new(w: &MemberWindow) -> Result<Self> {
        Ok(Self {
            status: w.status,
            reasons: w.reasons.clone(),
            freeze_date: w.freeze_date,
            evaluation_date: w.evaluation_date,
            dates: w.dates.clone(),
            ended_sessions: w.ended_sessions,
            residual_contract_hash: w.residual_contract_hash.clone(),
            return_policy_hash: w.return_policy_hash.clone(),
            calendar_hash: w.calendar_hash.clone(),
            input_hash: content_hash(w)?,
        })
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberFrozenContext {
    pub origin: ThemeOrigin,
    pub evidence_context: ReportReadContext,
    pub freeze_context: ReportReadContext,
    pub evidence_content_hash: String,
    pub freeze_report_hash: String,
    pub evaluation_report_hash: String,
    pub previous_content_hash: Option<String>,
    pub formal_references: Vec<ReferenceMember>,
    pub response_kind: ReferenceKind,
    pub response_references: Vec<ReferenceMember>,
    pub window: MemberWindowContext,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberCounts {
    pub discovery: usize,
    pub prior_only: usize,
    pub core: usize,
    pub responsive: usize,
    pub candidate: usize,
    pub current_core_qualified: usize,
    pub fact_conflicts: usize,
    pub response_passed: usize,
    pub response_statuses: BTreeMap<String, usize>,
    pub strength_statuses: BTreeMap<String, usize>,
}
impl MemberCounts {
    pub fn from_rows(rows: &[MemberState]) -> Self {
        let mut c = Self::default();
        for row in rows {
            c.discovery += usize::from(row.discovered);
            c.prior_only += usize::from(!row.discovered);
            match row.membership {
                MemberRole::Core => c.core += 1,
                MemberRole::Responsive => c.responsive += 1,
                MemberRole::Candidate => c.candidate += 1,
            }
            c.current_core_qualified += usize::from(row.core.as_ref().is_some_and(|v| v.eligible));
            c.fact_conflicts += usize::from(row.core.as_ref().is_some_and(|v| v.conflict));
            if let Some(r) = &row.response {
                c.response_passed += usize::from(r.passed);
                *c.response_statuses
                    .entry(r.observation.status.clone())
                    .or_default() += 1;
            }
            *c.strength_statuses
                .entry(row.strength.status.clone())
                .or_default() += 1;
        }
        c
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberSummary {
    pub counts: MemberCounts,
    pub null: MemberNullSummary,
    pub limitations: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberRows {
    pub observations: Vec<MemberObservationRef>,
    pub links: Vec<MemberLinkRef>,
    pub frozen: Vec<FrozenSecurity>,
    pub members: Vec<MemberState>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberOutputManifest {
    pub business_hash: String,
    pub observation_hashes: BTreeMap<String, String>,
    pub link_hashes: BTreeMap<String, String>,
    pub pool_hashes: BTreeMap<String, String>,
    pub member_hashes: BTreeMap<String, String>,
    pub frozen_context: MemberFrozenContext,
    pub summary: MemberSummary,
    pub content_hash: String,
}
fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "member manifest and complete rows differ",
    )
}
pub fn bounded<T: Serialize>(value: &T, limit: usize, field: &str) -> Result<()> {
    if serde_json::to_vec(value)
        .map_err(|_| DomainError::invalid(field, "cannot encode member output"))?
        .len()
        > limit
    {
        return Err(DomainError::new(
            "capacity_exceeded",
            field,
            "member output exceeds bounded row size",
        ));
    }
    Ok(())
}
impl MemberOutputManifest {
    pub fn new(
        request: &MemberRunRequest,
        rows: &MemberRows,
        context: MemberFrozenContext,
        summary: MemberSummary,
    ) -> Result<Self> {
        request.validate()?;
        if context.origin.theme_id()? != request.theme_id
            || summary.counts != MemberCounts::from_rows(&rows.members)
        {
            return Err(conflict("member_summary"));
        }
        let mut observations = BTreeMap::new();
        let mut links = BTreeMap::new();
        let mut frozen = BTreeMap::new();
        let mut members = BTreeMap::new();
        for row in &rows.observations {
            if !valid_digest(&row.observation_id)
                || !valid_digest(&row.source_hash)
                || observations
                    .insert(row.observation_id.clone(), row.source_hash.clone())
                    .is_some()
            {
                return Err(conflict("member_observations"));
            }
        }
        let by_security = rows
            .frozen
            .iter()
            .map(|r| (&r.security_id, r))
            .collect::<BTreeMap<_, _>>();
        for row in &rows.links {
            if !valid_digest(&row.link_id)
                || !valid_digest(&row.source_hash)
                || !observations.contains_key(&row.observation_id)
                || !by_security
                    .get(&row.security_id)
                    .is_some_and(|p| p.discovery_link_ids.contains(&row.link_id))
                || links
                    .insert(row.link_id.clone(), row.source_hash.clone())
                    .is_some()
            {
                return Err(conflict("member_links"));
            }
        }
        for row in &rows.frozen {
            row.validate()?;
            if frozen
                .insert(row.security_id.clone(), content_hash(row)?)
                .is_some()
                || row
                    .discovery_link_ids
                    .iter()
                    .any(|id| !links.contains_key(id))
            {
                return Err(conflict("member_pool"));
            }
        }
        for row in &rows.members {
            bounded(row, 512 * 1024, "member_result")?;
            if !by_security
                .get(&row.security_id)
                .is_some_and(|p| p.discovered == row.discovered)
                || row
                    .confirmations
                    .iter()
                    .any(|c| c.confirmed_at > request.evaluation_context.as_of)
                || (row.membership == MemberRole::Candidate) != row.confirmations.is_empty()
                || (row.membership == MemberRole::Candidate) != row.valid_from.is_none()
                || members
                    .insert(row.security_id.clone(), content_hash(row)?)
                    .is_some()
            {
                return Err(conflict("member_result"));
            }
        }
        if frozen.keys().ne(members.keys()) {
            return Err(conflict("member_family"));
        }
        // Every discovery reference appears exactly once under its original security.
        if rows
            .frozen
            .iter()
            .map(|r| r.discovery_link_ids.len())
            .sum::<usize>()
            != links.len()
        {
            return Err(conflict("discovery_references"));
        }
        for ranks in [
            rows.frozen
                .iter()
                .filter_map(|p| p.formal_rank)
                .collect::<Vec<_>>(),
            rows.frozen.iter().filter_map(|p| p.response_rank).collect(),
        ] {
            if ranks.iter().collect::<BTreeSet<_>>().len() != ranks.len() {
                return Err(conflict("reference_ranks"));
            }
        }
        let mut out = Self {
            business_hash: request.business_hash()?,
            observation_hashes: observations,
            link_hashes: links,
            pool_hashes: frozen,
            member_hashes: members,
            frozen_context: context,
            summary,
            content_hash: String::new(),
        };
        out.content_hash = out.fingerprint()?;
        out.validate()?;
        Ok(out)
    }
    fn fingerprint(&self) -> Result<String> {
        content_hash(&(
            "m2-member-output-v1",
            &self.business_hash,
            &self.observation_hashes,
            &self.link_hashes,
            &self.pool_hashes,
            &self.member_hashes,
            &self.frozen_context,
            &self.summary,
        ))
    }
    pub fn validate(&self) -> Result<()> {
        bounded(&self.frozen_context, 128 * 1024, "frozen_context")?;
        bounded(&self.summary, 128 * 1024, "member_summary")?;
        if self.observation_hashes.is_empty()
            || self.observation_hashes.len() > 21024
            || self.link_hashes.len() > 100000
            || self.member_hashes.len() > 10000
            || self.pool_hashes.keys().ne(self.member_hashes.keys())
            || !valid_digest(&self.business_hash)
            || self.content_hash != self.fingerprint()?
        {
            return Err(conflict("member_output"));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberRun {
    pub id: Uuid,
    pub evidence_run_id: Uuid,
    pub theme_id: String,
    pub freeze_report_id: Uuid,
    pub evaluation_report_id: Uuid,
    pub previous_member_run_id: Option<Uuid>,
    pub context: ReportReadContext,
    pub rule_version: String,
    pub rule_hash: String,
    pub expected_observations: usize,
    pub expected_links: usize,
    pub expected_members: usize,
    pub frozen_context: MemberFrozenContext,
    pub prepared_hash: String,
    pub sealed: bool,
    pub content_hash: Option<String>,
    pub summary: Option<MemberSummary>,
}
impl MemberRun {
    pub fn validate_read(&self, context: &ReportReadContext) -> Result<()> {
        validate_timestamp(context.as_of, "as_of")?;
        if !self.sealed || self.content_hash.is_none() || self.summary.is_none() {
            return Err(DomainError::new(
                "not_ready",
                "member_run",
                "member run is not sealed",
            ));
        }
        if self.context.as_of != context.as_of
            || self.context.mode != context.mode
            || self.context.input_manifest_id != context.input_manifest_id
        {
            return Err(conflict("member_read_context"));
        }
        Ok(())
    }
}
