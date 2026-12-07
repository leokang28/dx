//! Complete source-driven feature families, separate from sample or prediction qualification.
use super::{
    history_inputs::HistoryDaySource,
    research_groups::ResearchGroupEvidence,
    research_inputs::ResearchHistoryIndex,
    research_links::ResearchLinkEvidence,
    research_market::ResearchMarketEvidence,
    research_member_evidence::{ResearchMemberEvidence, ResearchMemberProofCounts},
    research_news::ResearchNewsEvidence,
    research_state_evidence::{ResearchStateCounts, ResearchStateEvidence},
};
use crate::domain::{
    error::Result,
    policy::content_hash,
    research_capabilities::{ResearchCapabilities, ResearchCapabilityDay, ResearchFeatureFamily},
    research_rules::ResearchRules,
    state_inputs::{bounded_encoding, conflict},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCapabilityCounts {
    pub market_securities: usize,
    pub current_prices: usize,
    pub previous_prices: usize,
    pub current_amounts: usize,
    pub adjusted_returns: usize,
    pub complete_market_scope: bool,
    pub scanned_articles: usize,
    pub accepted_articles: usize,
    pub rejected_articles: usize,
    pub news_candidates: usize,
    pub observed_groups: Option<usize>,
    pub passed_null_groups: Option<usize>,
    pub observed_news_links: Option<usize>,
    pub observed_trading_links: Option<usize>,
    pub observed_business_links: Option<usize>,
    pub members: ResearchMemberProofCounts,
    pub states: ResearchStateCounts,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCapabilityDayEvidence {
    pub ordinal: usize,
    pub day: ResearchCapabilityDay,
    /// Each family references its complete original verified reader result, including Missing.
    pub evidence_hashes: BTreeMap<ResearchFeatureFamily, String>,
    pub counts: ResearchCapabilityCounts,
    pub content_hash: String,
}
impl ResearchCapabilityDayEvidence {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        content_hash(&(
            "research-capability-day-evidence-v1",
            self.ordinal,
            &self.day,
            &self.evidence_hashes,
            &self.counts,
        ))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCapabilityInventory {
    pub history: ResearchHistoryIndex,
    pub days: Vec<ResearchCapabilityDayEvidence>,
    pub matrix: ResearchCapabilities,
    pub content_hash: String,
}
impl ResearchCapabilityInventory {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        content_hash(&(
            "research-capability-inventory-v1",
            &self.history,
            &self.days,
            &self.matrix,
        ))
    }
}

/// Supplied only after physical source verification in the same database snapshot.
pub struct CapabilityDayInputs<'a> {
    pub source: &'a HistoryDaySource,
    pub market: &'a ResearchMarketEvidence,
    pub news: &'a ResearchNewsEvidence,
    pub groups: &'a ResearchGroupEvidence,
    pub links: &'a ResearchLinkEvidence,
    pub members: &'a ResearchMemberEvidence,
    pub states: &'a ResearchStateEvidence,
}

pub fn assemble_capability_day(
    ordinal: usize,
    input: CapabilityDayInputs<'_>,
    rules: &ResearchRules,
) -> Result<ResearchCapabilityDayEvidence> {
    use ResearchFeatureFamily::*;
    let CapabilityDayInputs {
        source,
        market,
        news,
        groups,
        links,
        members,
        states,
    } = input;
    let day_hash = content_hash(source)?;
    let fail = || conflict("research_capability_source_binding");
    if ordinal >= rules.maximum_sessions
        || [
            &market.source_day_hash,
            &news.source_day_hash,
            &groups.source_day_hash,
            &links.source_day_hash,
            &members.source_day_hash,
            &states.source_day_hash,
        ]
        .into_iter()
        .any(|h| *h != day_hash)
        || market.content_hash != market.fingerprint(rules)?
        || news.content_hash != news.fingerprint(rules)?
        || groups.content_hash != groups.fingerprint(rules)?
        || links.content_hash != links.fingerprint(rules)?
        || members.content_hash != members.fingerprint(rules)?
        || states.content_hash != states.fingerprint(rules)?
    {
        return Err(fail());
    }
    if [
        market.report_id,
        news.report_id,
        groups.report_id,
        links.report_id,
    ]
    .into_iter()
    .any(|id| id != source.report_id)
        || [
            &market.report_hash,
            &news.report_hash,
            &groups.report_hash,
            &links.report_hash,
        ]
        .into_iter()
        .any(|h| **h != source.report_hash)
        || market.input_manifest_hash != source.input_manifest_hash
        || news.input_manifest_hash != source.input_manifest_hash
        || groups.market_run_id != market.market_run_id
        || groups.market_hash != market.market_hash
        || groups.market_evidence_hash != market.content_hash
        || groups.evidence_run_id != source.evidence_run_id
        || groups.evidence_hash != source.evidence_hash
        || links.evidence_run_id != source.evidence_run_id
        || links.evidence_hash != source.evidence_hash
        || links.news_evidence_hash != news.content_hash
        || links.group_evidence_hash != groups.content_hash
        || members.selected_runs != source.members.iter().map(|m| m.run_id).collect::<Vec<_>>()
        || members.counts.selected_runs != source.members.len()
        || members.counts.selected_pool_rows
            != source.members.iter().map(|m| m.member_count).sum::<usize>()
        || states.selected_runs.len() != states.counts.selected_runs
    {
        return Err(fail());
    }
    let market_families = [
        PriceHistory,
        TurnoverHistory,
        MarketProxy,
        HistoricalIndustry,
        HistoricalStyle,
        HistoricalConcept,
    ];
    if market.families.len() != market_families.len()
        || market_families
            .iter()
            .any(|f| !market.families.contains_key(f))
    {
        return Err(fail());
    }
    let mut families = market.families.clone();
    let mut evidence_hashes = market_families
        .into_iter()
        .map(|family| (family, market.content_hash.clone()))
        .collect::<BTreeMap<_, _>>();
    for (family, evidence, hash) in [
        (News, &news.capability, &news.content_hash),
        (AbnormalGroups, &groups.capability, &groups.content_hash),
        (DynamicLinks, &links.capability, &links.content_hash),
        (ValidatedMembers, &members.capability, &members.content_hash),
        (States, &states.capability, &states.content_hash),
    ] {
        families.insert(family, evidence.clone());
        evidence_hashes.insert(family, hash.clone());
    }
    let mut value = ResearchCapabilityDayEvidence {
        ordinal,
        day: ResearchCapabilityDay {
            source_day_hash: day_hash,
            as_of: source.as_of,
            mode: source.mode,
            provenance: source.provenance,
            families,
        },
        evidence_hashes,
        counts: ResearchCapabilityCounts {
            market_securities: market.feature_hashes.len(),
            current_prices: market.current_prices,
            previous_prices: market.previous_prices,
            current_amounts: market.current_amounts,
            adjusted_returns: market.adjusted_returns,
            complete_market_scope: market.complete_market_scope,
            scanned_articles: news.scanned_articles,
            accepted_articles: news.accepted_articles,
            rejected_articles: news.rejected_articles,
            news_candidates: news.candidates.len(),
            observed_groups: groups.observed_group_count,
            passed_null_groups: groups.passed_null_group_count,
            observed_news_links: links.observed_news_links,
            observed_trading_links: links.observed_trading_links,
            observed_business_links: links.observed_business_links,
            members: members.counts.clone(),
            states: states.counts.clone(),
        },
        content_hash: "0".repeat(64),
    };
    value.content_hash = value.fingerprint(rules)?;
    Ok(value)
}
