//! Group bodies, physical members and M2 projections within the caller's read snapshot.
use super::{
    history_runs::typed,
    research_candidates::{charge, raw_observations},
};
use crate::{
    application::{
        error::Result,
        history_inputs::{HistoryDaySource, conflict},
        research_groups::{ResearchGroupCandidate, ResearchGroupEvidence},
        research_market::ResearchMarketEvidence,
    },
    domain::{
        daily_report::ReportReadContext,
        market_graph::{CandidateGroup, GraphResult},
        market_result::{GraphSummary, MarketRun},
        market_rules::{MAX_GRAPH_CANDIDATES, MarketCapabilities},
        policy::content_hash,
        research_capabilities::ResearchCapabilityEvidence,
        research_rules::ResearchRules,
        state_inputs::bounded_encoding,
        theme_evidence::ThemeOrigin,
        theme_market::{MarketProjectionStatus, project_market_groups},
        theme_result::{ThemeLinkRow, ThemeMarketSummary, ThemeObservation, ThemeObservationRow},
        time::TimeEvidence,
    },
};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

async fn members(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
    group: &CandidateGroup,
    remaining: &mut usize,
) -> Result<()> {
    let mut count = 0;
    let mut after = String::new();
    loop {
        let page:Vec<Option<String>>=sqlx::query_scalar("SELECT CASE WHEN octet_length(security_id)<=16 THEN security_id END FROM candidate_member WHERE run_id=$1 AND group_id=$2 AND security_id COLLATE \"C\">$3 ORDER BY security_id COLLATE \"C\" LIMIT 128")
            .bind(run).bind(&group.id).bind(&after).fetch_all(&mut **tx).await?;
        if page.is_empty() {
            break;
        }
        charge(remaining, (page.len() * 32) as i64, 128 * 32)?;
        if count + page.len() > group.members.len() {
            return Err(conflict("research_group_members").into());
        }
        for value in page {
            let code = value.ok_or_else(|| conflict("research_group_members"))?;
            if group.members[count] != code {
                return Err(conflict("research_group_members").into());
            }
            count += 1;
            after = code;
        }
    }
    if count != group.members.len() {
        return Err(conflict("research_group_members").into());
    }
    Ok(())
}

async fn groups(
    tx: &mut Transaction<'_, Postgres>,
    market: &ResearchMarketEvidence,
    expected: usize,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<Vec<(CandidateGroup, String)>> {
    let codes: BTreeSet<_> = market
        .feature_hashes
        .iter()
        .map(|(code, _)| code.as_str())
        .collect();
    let mut groups = Vec::new();
    let mut member_count = 0usize;
    let mut after = String::new();
    loop {
        let page=sqlx::query("SELECT CASE WHEN octet_length(id)=64 THEN id END AS id,CASE WHEN octet_length(status)<=64 THEN status END AS status,expected_members,CASE WHEN octet_length(content_hash)=64 THEN content_hash END AS content_hash,octet_length(content::text)::bigint AS bytes FROM candidate_group WHERE run_id=$1 AND id COLLATE \"C\">$2 ORDER BY id COLLATE \"C\" LIMIT 128")
            .bind(market.market_run_id).bind(&after).fetch_all(&mut **tx).await?;
        if page.is_empty() {
            break;
        }
        if groups.len() + page.len() > expected {
            return Err(conflict("research_group_inventory").into());
        }
        let mut ids = Vec::new();
        for row in &page {
            // Existing M1 group storage has a 64-KiB JSON-text limit; preflight it before transfer.
            charge(remaining, row.try_get("bytes")?, 65536)?;
            ids.push(
                row.try_get::<Option<String>, _>("id")?
                    .ok_or_else(|| conflict("research_group_identity"))?,
            );
        }
        charge(remaining, (page.len() * 256) as i64, 128 * 256)?;
        let bodies=sqlx::query("SELECT g.id,g.content FROM unnest($2::text[]) WITH ORDINALITY k(id,n) JOIN candidate_group g USING(id) WHERE g.run_id=$1 ORDER BY k.n")
            .bind(market.market_run_id).bind(&ids).fetch_all(&mut **tx).await?;
        if bodies.len() != page.len() {
            return Err(conflict("research_group_inventory").into());
        }
        for ((id, row), body) in ids.into_iter().zip(page).zip(bodies) {
            let group: CandidateGroup = typed(body.try_get("content")?)?;
            bounded_encoding(&group, rules.maximum_sample_bytes)?;
            let hash = content_hash(&group)?;
            let count = usize::try_from(row.try_get::<i32, _>("expected_members")?)
                .map_err(|_| conflict("research_group_members"))?;
            if group.id != id
                || body.try_get::<String, _>("id")? != id
                || row.try_get::<Option<String>, _>("content_hash")?.as_deref()
                    != Some(hash.as_str())
                || row.try_get::<Option<String>, _>("status")?.as_deref()
                    != Some(group.status.as_str())
                || !(3..=MAX_GRAPH_CANDIDATES).contains(&count)
                || group.members.len() != count
                || group.members.windows(2).any(|p| p[0] >= p[1])
                || group
                    .members
                    .iter()
                    .any(|code| !codes.contains(code.as_str()))
            {
                return Err(conflict("research_group_body").into());
            }
            member_count = member_count
                .checked_add(count)
                .ok_or_else(|| conflict("research_group_members"))?;
            if member_count > rules.maximum_member_references {
                return Err(conflict("research_group_members").into());
            }
            members(tx, market.market_run_id, &group, remaining).await?;
            after = id;
            groups.push((group, hash));
        }
    }
    if groups.len() != expected {
        return Err(conflict("research_group_inventory").into());
    }
    Ok(groups)
}

/// `market` must come from market_evidence in this same transaction. This allows
/// the complete experiment assembler to share that verification and byte budget.
pub(super) async fn group_evidence(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    market: &ResearchMarketEvidence,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchGroupEvidence> {
    Ok(
        group_evidence_with_links(tx, source, market, rules, remaining)
            .await?
            .0,
    )
}

pub(super) async fn group_evidence_with_links(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    market: &ResearchMarketEvidence,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<(ResearchGroupEvidence, Vec<ThemeLinkRow>)> {
    if market.source_day_hash != content_hash(source)?
        || market.content_hash != market.fingerprint(rules)?
    {
        return Err(conflict("research_group_market_source").into());
    }
    // The market reader has already recomputed the full M1 manifest. Read its
    // graph metadata again in the same MVCC snapshot and charge the repeated bytes.
    let size:i64=sqlx::query_scalar("SELECT octet_length(to_jsonb(r)::text)::bigint FROM market_discovery_run r WHERE id=$1 AND sealed")
        .bind(market.market_run_id).fetch_one(&mut **tx).await?;
    charge(remaining, size, 2 * 1024 * 1024)?;
    let row=sqlx::query("SELECT graph_summary,capabilities,group_count,rule_hash FROM market_discovery_run WHERE id=$1 AND sealed")
        .bind(market.market_run_id).fetch_one(&mut **tx).await?;
    let summary: GraphSummary = typed(row.try_get("graph_summary")?)?;
    let capabilities: MarketCapabilities = typed(row.try_get("capabilities")?)?;
    let count = usize::try_from(row.try_get::<i32, _>("group_count")?)
        .map_err(|_| conflict("research_group_inventory"))?;
    if count > MAX_GRAPH_CANDIDATES {
        return Err(conflict("research_group_inventory").into());
    }
    let bodies = groups(tx, market, count, rules, remaining).await?;
    let graph = GraphResult {
        status: summary.status.clone(),
        candidate_count: summary.candidate_count,
        possible_pairs: summary.possible_pairs,
        compared_pairs: summary.compared_pairs,
        insufficient_overlap_pairs: summary.insufficient_overlap_pairs,
        constant_pairs: summary.constant_pairs,
        // project_market_groups consumes only summaries and groups. No individual
        // edge body is read or represented as verified by this evidence family.
        edges: vec![],
        groups: bodies.iter().map(|(g, _)| g.clone()).collect(),
        null: summary.null.clone(),
    };
    let projection = project_market_groups(
        source.report_id,
        &ReportReadContext {
            as_of: source.as_of,
            mode: source.mode,
            input_manifest_id: source.input_manifest_id,
        },
        market.latest_received_at,
        &MarketRun {
            id: market.market_run_id,
            input_manifest_id: source.input_manifest_id,
            session_date: source.session_date,
            as_of: source.as_of,
            sealed: true,
            security_count: market.feature_hashes.len(),
            content_hash: Some(market.market_hash.clone()),
        },
        &graph,
        &capabilities,
    )?;
    let raw = raw_observations(tx, source, remaining).await?;
    let mut by_group = BTreeMap::new();
    for observation in &raw {
        if let ThemeOrigin::MarketGroup { group_id } = &observation.origin
            && by_group.insert(group_id.as_str(), observation).is_some()
        {
            return Err(conflict("research_group_projection").into());
        }
    }
    if by_group.len() != bodies.len() || projection.observations.len() != bodies.len() {
        return Err(conflict("research_group_projection").into());
    }
    let size:i64=sqlx::query_scalar("SELECT octet_length((summary->'market')::text)::bigint FROM theme_evidence_run WHERE id=$1 AND sealed")
        .bind(source.evidence_run_id).fetch_one(&mut **tx).await?;
    charge(remaining, size, 65536)?;
    let original: ThemeMarketSummary = typed(
        sqlx::query_scalar(
            "SELECT summary->'market' FROM theme_evidence_run WHERE id=$1 AND sealed",
        )
        .bind(source.evidence_run_id)
        .fetch_one(&mut **tx)
        .await?,
    )?;
    let projected = ThemeMarketSummary {
        status: projection.status,
        graph_status: projection.graph_status,
        null_status: projection.null_status,
        null_reason: projection.null_reason,
    };
    if content_hash(&original)? != content_hash(&projected)? {
        return Err(conflict("research_group_summary").into());
    }
    let mut groups = Vec::new();
    let mut links_by_group = BTreeMap::<String, Vec<_>>::new();
    for link in projection.links {
        let ThemeOrigin::MarketGroup { group_id } = &link.origin else {
            return Err(conflict("research_group_projection").into());
        };
        links_by_group
            .entry(group_id.clone())
            .or_default()
            .push(link);
    }
    let mut links = Vec::new();
    for ((group, hash), observation) in bodies.into_iter().zip(projection.observations) {
        let limitations = observation.limitations.clone();
        let projected = ThemeObservationRow::new(ThemeObservation::Group {
            market_run_id: market.market_run_id,
            observation,
        })?;
        let observation_hash = content_hash(&projected.content)?;
        let original = by_group
            .get(group.id.as_str())
            .ok_or_else(|| conflict("research_group_projection"))?;
        if projected.id != original.id
            || projected.theme_id != original.theme_id
            || observation_hash != original.content_hash
            || projected.content.origin() != &original.origin
        {
            return Err(conflict("research_group_projection").into());
        }
        for link in links_by_group.remove(&group.id).unwrap_or_default() {
            links.push(ThemeLinkRow::new(&projected, link)?);
        }
        groups.push(ResearchGroupCandidate {
            group,
            content_hash: hash,
            observation_id: projected.id,
            observation_hash,
            limitations,
        });
    }
    let observed =
        (projection.status != MarketProjectionStatus::Unavailable).then_some(groups.len());
    let passed = (projection.status == MarketProjectionStatus::Complete).then(|| {
        groups
            .iter()
            .filter(|g| g.group.status == "passed_registered_null")
            .count()
    });
    let source_hash = content_hash(&(
        "research-group-source-v1",
        &market.content_hash,
        &source.evidence_hash,
        &summary,
        &groups,
    ))?;
    let capability = if observed.is_some() {
        let mut limitations = capabilities.limitations;
        limitations.extend([
            "discovery_groups_not_independently_validated_members".into(),
            "frozen_group_statistics; individual_edge_bodies_and_null_calculation_not_recomputed"
                .into(),
        ]);
        if passed.is_none() {
            limitations.push("statistical_control_unavailable; passed_group_count_unknown".into());
        }
        if groups
            .iter()
            .any(|g| g.group.status == "unvalidated_candidate")
        {
            limitations.push("unvalidated_candidate_groups_retained".into());
        }
        limitations.sort();
        limitations.dedup();
        ResearchCapabilityEvidence::Available {
            source_ref_hash: source_hash,
            rule_hash: row.try_get("rule_hash")?,
            known_at: TimeEvidence::Unverified {
                at: source.as_of,
                reason: "sealed_daily_group_derivation_with_unverified_publication_time".into(),
            },
            received_at: market.latest_received_at,
            limitations,
        }
    } else {
        ResearchCapabilityEvidence::Missing {
            reason: format!("group_discovery_unavailable:{}", summary.status),
        }
    };
    let mut evidence = ResearchGroupEvidence {
        source_day_hash: market.source_day_hash.clone(),
        report_id: source.report_id,
        report_hash: source.report_hash.clone(),
        market_run_id: market.market_run_id,
        market_hash: market.market_hash.clone(),
        market_evidence_hash: market.content_hash.clone(),
        evidence_run_id: source.evidence_run_id,
        evidence_hash: source.evidence_hash.clone(),
        latest_received_at: market.latest_received_at,
        projection_status: projection.status,
        graph: summary,
        groups,
        observed_group_count: observed,
        passed_null_group_count: passed,
        capability,
        content_hash: String::new(),
    };
    evidence.content_hash = evidence.fingerprint(rules)?;
    if !links_by_group.is_empty() {
        return Err(conflict("research_group_projection").into());
    }
    bounded_encoding(&links, rules.maximum_frozen_bytes)?;
    Ok((evidence, links))
}
