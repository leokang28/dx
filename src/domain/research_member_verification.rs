//! Reconstruct frozen member rules from original inputs, retaining the original numerical output.
//! The adapter must separately prove that every supplied source belongs to the sealed inventory.
use super::{
    error::{DomainError, Result},
    market_features::SecurityFeature,
    market_result::MarketRunRequest,
    member_core::{CoreAssessment, CoreInputs, qualify_core_recorded},
    member_null::ResponseEvaluation,
    member_pools::{FrozenPools, PoolInputs, freeze_pools_recorded},
    member_reference::{FrozenReferences, freeze_references, relative_strength},
    member_request::MemberRunRequest,
    member_result::{
        FrozenSecurity, MemberCounts, MemberFrozenContext, MemberOutputManifest, MemberRows,
        MemberWindowContext,
    },
    member_state::{MemberStateInputs, derive_members_recorded},
    member_window::{MemberWindow, align_window_recorded},
    news_result::StoredCandidate,
    policy::content_hash,
    research_member_statistics::verify_statistics,
    selection::Revision,
};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub struct RecordedMemberSources<'a> {
    pub pool: PoolInputs<'a>,
    pub freeze_market: &'a MarketRunRequest,
    pub evaluation_market: &'a MarketRunRequest,
    pub freeze_features: &'a [SecurityFeature],
    pub evaluation_features: &'a [SecurityFeature],
    pub news: &'a BTreeMap<usize, StoredCandidate>,
    pub business: &'a BTreeMap<Uuid, Revision>,
}

/// Local rule proof only. A later ancestry check and actual source proof determine independence.
pub struct VerifiedMemberDerivation {
    pub pools: FrozenPools,
    pub references: FrozenReferences,
    pub window: MemberWindow,
    pub core: Vec<CoreAssessment>,
    pub response: ResponseEvaluation,
}

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "recorded member output differs from original source derivation",
    )
}

fn verify_pool(
    pools: &FrozenPools,
    references: &FrozenReferences,
    sources: (&[SecurityFeature], &[SecurityFeature]),
    rows: &[FrozenSecurity],
) -> Result<()> {
    let discovery: BTreeMap<_, _> = pools
        .discovery
        .iter()
        .map(|p| (&p.security_id, p))
        .collect();
    let prior: BTreeMap<_, _> = pools
        .prior_assessments
        .iter()
        .map(|p| (&p.security_id, p))
        .collect();
    let codes: BTreeSet<_> = discovery.keys().chain(prior.keys()).copied().collect();
    let freeze: BTreeMap<_, _> = sources.0.iter().map(|f| (&f.security_id, f)).collect();
    let evaluation: BTreeMap<_, _> = sources.1.iter().map(|f| (&f.security_id, f)).collect();
    if rows.len() != codes.len()
        || freeze.len() != sources.0.len()
        || evaluation.len() != sources.1.len()
    {
        return Err(conflict("research_member_pool"));
    }
    for (row, code) in rows.iter().zip(codes) {
        row.validate()?;
        let expected = FrozenSecurity {
            security_id: code.clone(),
            discovered: discovery.contains_key(code),
            discovery_link_ids: discovery
                .get(code)
                .map(|p| p.link_ids.clone())
                .unwrap_or_default(),
            prior: prior.get(code).copied().cloned(),
            formal_rank: references
                .formal
                .iter()
                .position(|p| p.security_id == *code)
                .map(|n| (n + 1) as u16),
            response_rank: references
                .response
                .iter()
                .position(|p| p.security_id == *code)
                .map(|n| (n + 1) as u16),
            formal_exclusion: references
                .formal_exclusions
                .iter()
                .find(|p| p.security_id == *code)
                .map(|p| p.reason.clone()),
            bootstrap_exclusion: references
                .bootstrap_exclusions
                .iter()
                .find(|p| p.security_id == *code)
                .map(|p| p.reason.clone()),
            freeze_feature_hash: freeze.get(code).map(content_hash).transpose()?,
            evaluation_feature_hash: evaluation.get(code).map(content_hash).transpose()?,
        };
        if content_hash(row)? != content_hash(&expected)? {
            return Err(conflict("research_member_pool"));
        }
    }
    Ok(())
}

pub fn verify_recorded_members(
    request: &MemberRunRequest,
    recorded_build: &str,
    sources: RecordedMemberSources<'_>,
    rows: &MemberRows,
    output: &MemberOutputManifest,
) -> Result<VerifiedMemberDerivation> {
    output.validate()?;
    super::state_inputs::bounded_encoding(
        rows,
        super::research_rules::ResearchRules::baseline().maximum_frozen_bytes,
    )?;
    let business_hash = request.business_hash_recorded(recorded_build)?;
    if business_hash != output.business_hash
        || sources.freeze_market.numeric_environment != request.numeric_environment
        || sources.evaluation_market.numeric_environment != request.numeric_environment
        || content_hash(sources.pool.freeze_calendar)?
            != content_hash(&sources.freeze_market.calendar)?
    {
        return Err(conflict("research_member_recorded_identity"));
    }
    let source = sources.pool.evidence_run;
    let freeze = sources.pool.freeze_report;
    let evaluation = sources.pool.evaluation_report;
    let links = sources.pool.links;
    let observation_hashes: BTreeMap<_, _> = sources
        .pool
        .observations
        .iter()
        .map(|o| Ok((o.id.clone(), content_hash(&o.content)?)))
        .collect::<Result<_>>()?;
    let link_hashes: BTreeMap<_, _> = links
        .iter()
        .map(|l| Ok((l.id.clone(), content_hash(&l.evidence)?)))
        .collect::<Result<_>>()?;
    let pool_hashes: BTreeMap<_, _> = rows
        .frozen
        .iter()
        .map(|r| Ok((r.security_id.clone(), content_hash(r)?)))
        .collect::<Result<_>>()?;
    let member_hashes: BTreeMap<_, _> = rows
        .members
        .iter()
        .map(|r| Ok((r.security_id.clone(), content_hash(r)?)))
        .collect::<Result<_>>()?;
    if output.observation_hashes != observation_hashes
        || output.link_hashes != link_hashes
        || output.pool_hashes != pool_hashes
        || output.member_hashes != member_hashes
        || member_hashes.len() != rows.members.len()
        || pool_hashes.len() != rows.frozen.len()
        || rows.observations.len() != observation_hashes.len()
        || rows.links.len() != link_hashes.len()
        || rows
            .observations
            .iter()
            .map(|r| (&r.observation_id, &r.source_hash))
            .ne(observation_hashes.iter())
        || rows
            .links
            .iter()
            .map(|r| (&r.link_id, &r.source_hash))
            .ne(link_hashes.iter())
    {
        return Err(conflict("research_member_source_rows"));
    }
    let by_link: BTreeMap<_, _> = links.iter().map(|l| (&l.id, l)).collect();
    for recorded in &rows.links {
        let actual = by_link
            .get(&recorded.link_id)
            .ok_or_else(|| conflict("research_member_source_rows"))?;
        if recorded.observation_id != actual.observation_id
            || recorded.security_id != actual.evidence.security_id
        {
            return Err(conflict("research_member_source_rows"));
        }
    }
    let pools = freeze_pools_recorded(request, sources.pool)?;
    let references = freeze_references(
        &pools,
        freeze.session_date,
        sources.freeze_features,
        &request.rules,
    )?;
    verify_pool(
        &pools,
        &references,
        (sources.freeze_features, sources.evaluation_features),
        &rows.frozen,
    )?;
    let codes: Vec<_> = rows.frozen.iter().map(|r| r.security_id.clone()).collect();
    let window = align_window_recorded(
        request,
        freeze,
        evaluation,
        sources.freeze_market,
        sources.evaluation_market,
        sources.evaluation_features,
        &codes,
    )?;
    let expected_context = MemberFrozenContext {
        origin: pools.origin.clone(),
        evidence_context: source.context.clone(),
        freeze_context: super::daily_report::ReportReadContext {
            as_of: freeze.as_of,
            mode: freeze.mode,
            input_manifest_id: freeze.input_manifest_id,
        },
        evidence_content_hash: pools.evidence_content_hash.clone(),
        freeze_report_hash: pools.freeze_report_hash.clone(),
        evaluation_report_hash: pools.evaluation_report_hash.clone(),
        previous_content_hash: pools.previous_content_hash.clone(),
        formal_references: references.formal.clone(),
        response_kind: references.response_kind,
        response_references: references.response.clone(),
        window: MemberWindowContext::new(&window)?,
    };
    if content_hash(&expected_context)? != content_hash(&output.frozen_context)? {
        return Err(conflict("research_member_frozen_context"));
    }
    let core = qualify_core_recorded(
        request,
        &pools,
        CoreInputs {
            source,
            freeze,
            evaluation,
            calendar: &sources.evaluation_market.calendar,
            links,
            news: sources.news,
            business: sources.business,
        },
    )?;
    let response = ResponseEvaluation {
        null: output.summary.null.clone(),
        results: rows
            .members
            .iter()
            .filter_map(|m| m.response.clone())
            .collect(),
    };
    verify_statistics(&pools, &references, &window, &response, &request.rules)?;
    let strength = relative_strength(
        &codes,
        &references,
        evaluation.session_date,
        sources.evaluation_features,
        &request.rules,
    )?;
    let members = derive_members_recorded(
        request,
        recorded_build,
        MemberStateInputs {
            pools: &pools,
            core: &core,
            response: &response,
            strength: &strength,
            evaluation,
            calendar: &sources.evaluation_market.calendar,
        },
    )?;
    if content_hash(&members)? != content_hash(&rows.members)?
        || output.summary.counts != MemberCounts::from_rows(&members)
    {
        return Err(conflict("research_member_confirmation"));
    }
    Ok(VerifiedMemberDerivation {
        pools,
        references,
        window,
        core,
        response,
    })
}

#[cfg(test)]
#[path = "research_member_verification_tests.rs"]
mod tests;
