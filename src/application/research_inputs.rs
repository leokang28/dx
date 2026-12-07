//! Fixed M3 prefix identity. PostgreSQL subsequently proves source/body existence.
use super::{
    error::Result,
    history_queries::{HistoryDayIndex, HistoryReadContext, HistoryView},
};
use crate::domain::{
    episode_contract::{EpisodeRules, digest},
    error::DomainError,
    history_rules::HistoryRules,
    outcome_rules::OutcomeRules,
    policy::content_hash,
    research_candidates::ResearchCandidateDay,
    research_request::ResearchRunRequest,
    state_inputs::bounded_encoding,
    state_rules::StateRules,
};
use chrono::{NaiveDate, Timelike};
use serde::{Deserialize, Serialize};

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "research source prefix differs from the explicitly selected history",
    )
}

pub trait ResearchSourceRepository {
    /// Complete candidates, physical ancestors, selected outcomes and capabilities from one snapshot.
    fn research_source_index(
        &self,
        request: &ResearchRunRequest,
    ) -> impl Future<Output = Result<super::research_source_index::ResearchSourceIndex>> + Send;
    /// Complete eleven-family matrix from all fixed history days, with actual source proofs.
    fn research_capabilities(
        &self,
        request: &ResearchRunRequest,
    ) -> impl Future<
        Output = Result<super::research_capability_sources::ResearchCapabilityInventory>,
    > + Send;

    /// Actual complete state sources, original calculation and independent feature/label qualification.
    fn research_state_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_state_evidence::ResearchStateEvidence>> + Send;

    /// Original membership projection and active confirmation ancestry; no state capability yet.
    fn research_state_member_inputs(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_state_members::ResearchStateMemberInputs>> + Send;

    /// Actual episode coverage and discovery projection; membership and state capability remain separate.
    fn research_state_episode_inputs(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_state_episodes::ResearchStateEpisodeInputs>> + Send;

    /// Actual market inputs of the complete original state windows; no state capability yet.
    fn research_state_market_inputs(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_state_market::ResearchStateMarketInputs>> + Send;

    /// Complete fixed state windows and their actual cross-window predecessor closure.
    fn research_state_inventory(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_states::ResearchStateInventory>> + Send;

    /// Full original-source/rule/ancestry proof, retaining unknown members and failed tests.
    fn research_member_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_member_evidence::ResearchMemberEvidence>> + Send;
    fn research_member_fact_inputs(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_member_facts::ResearchMemberFactInputs>> + Send;
    /// Actual original freeze/evaluation reports, without granting member validation capability.
    fn research_member_market_inputs(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_member_market::ResearchMemberMarketInputs>> + Send;
    /// Complete explicitly selected member roots and physical predecessor closure.
    fn research_member_inventory(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_members::ResearchMemberInventory>> + Send;
    /// Complete original associations, reprojected from their actual frozen sources.
    fn research_link_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_links::ResearchLinkEvidence>> + Send;
    /// Complete discovery groups, original statistical status and physical members.
    fn research_group_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_groups::ResearchGroupEvidence>> + Send;
    /// Complete frozen news candidates, article membership and actual receipts.
    fn research_news_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_news::ResearchNewsEvidence>> + Send;
    /// Market feature inventory and actual source receipts for a fixed history day.
    fn research_market_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_market::ResearchMarketEvidence>> + Send;
    /// Exact selected result roots and their complete predecessor chains.
    fn research_outcome_inventory(
        &self,
        request: &ResearchRunRequest,
    ) -> impl Future<Output = Result<super::research_outcomes::ResearchOutcomeInventory>> + Send;
    fn research_history_index(
        &self,
        request: &ResearchRunRequest,
    ) -> impl Future<Output = Result<ResearchHistoryIndex>> + Send;
    /// Complete candidates of one explicitly selected day; no success filtering.
    fn research_candidate_day(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<ResearchCandidateDay>> + Send;
    /// Candidate registration and its complete physical ancestor closure, in one snapshot.
    fn research_day_sources(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> impl Future<Output = Result<super::research_lineage::ResearchDaySources>> + Send;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchHistoryDay {
    pub ordinal: usize,
    pub history_ordinal: usize,
    pub session_date: NaiveDate,
    pub day: HistoryDayIndex,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchHistorySource {
    pub context: HistoryReadContext,
    pub build_fingerprint: String,
    pub selected_days: usize,
    /// Preserves the distinction between a complete selected prefix and the full request.
    pub parent_requested_days: usize,
    pub parent_partial: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchHistoryIndex {
    pub request_hash: String,
    pub sources: Vec<ResearchHistorySource>,
    pub days: Vec<ResearchHistoryDay>,
    pub content_hash: String,
}
impl ResearchHistoryIndex {
    /// Read clocks bind identity but cannot establish trigger chronology or population counts.
    /// Raw candidates, calendar bodies and complete result chains are separate freeze steps.
    pub fn from_views(
        request: &ResearchRunRequest,
        views: &[HistoryView],
        build: &str,
    ) -> Result<Self> {
        request.validate()?;
        if views.len() != request.histories.len() || !digest(build) {
            return Err(conflict("research_history_inventory").into());
        }
        bounded_encoding(&views, request.rules.maximum_frozen_bytes)?;
        let mut sources = Vec::with_capacity(views.len());
        let mut days: Vec<ResearchHistoryDay> = Vec::new();
        for (history_ordinal, (selector, view)) in request.histories.iter().zip(views).enumerate() {
            view.validate()?;
            let ctx = &view.context;
            if ctx.parent_id != selector.parent_id
                || ctx.through_day != selector.through_day
                || ctx.as_of != selector.as_of
                || ctx.prefix_hash != selector.prefix_hash
            {
                return Err(conflict("research_history_selector").into());
            }
            if ctx.rule_hashes.history != HistoryRules::baseline().content_hash()?
                || ctx.rule_hashes.episode != EpisodeRules::baseline().content_hash()?
                || ctx.rule_hashes.state != StateRules::history_compatible().content_hash()?
                || ctx.rule_hashes.outcome != OutcomeRules::baseline().content_hash()?
            {
                return Err(DomainError::new(
                    "version_mismatch",
                    "research_history_rules",
                    "registered M3 history rule combination required",
                )
                .into());
            }
            for day in &view.days {
                let local = day.as_of.with_timezone(&chrono_tz::Asia::Shanghai);
                let date = local.date_naive();
                if local.hour() < 15
                    || days
                        .last()
                        .is_some_and(|previous| previous.session_date >= date)
                {
                    return Err(conflict("research_history_chronology").into());
                }
                if days.len() >= request.rules.maximum_sessions {
                    return Err(DomainError::new(
                        "capacity_exceeded",
                        "research_history_days",
                        "complete selected history exceeds registered session capacity",
                    )
                    .into());
                }
                days.push(ResearchHistoryDay {
                    ordinal: days.len(),
                    history_ordinal,
                    session_date: date,
                    day: day.clone(),
                });
            }
            sources.push(ResearchHistorySource {
                context: ctx.clone(),
                build_fingerprint: view.build_fingerprint.clone(),
                selected_days: view.days.len(),
                parent_requested_days: view.expected_days,
                parent_partial: view.partial,
            });
        }
        let request_hash = request.business_hash(build)?;
        let hash = content_hash(&("research-history-index-v1", &request_hash, &sources, &days))?;
        Ok(Self {
            request_hash,
            sources,
            days,
            content_hash: hash,
        })
    }
}

#[cfg(test)]
#[path = "research_input_tests.rs"]
mod tests;
