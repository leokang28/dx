//! Reproject original sources, then verify every physical M2 association and root.
use super::{
    history_runs::typed,
    research_candidates::{charge, raw_observations},
};
use crate::{
    application::{
        error::Result,
        history_inputs::{HistoryDaySource, conflict},
        research_groups::ResearchGroupEvidence,
        research_links::ResearchLinkEvidence,
        research_news::ResearchNewsEvidence,
    },
    domain::{
        policy::content_hash,
        research_capabilities::ResearchCapabilityEvidence as Capability,
        research_rules::ResearchRules,
        state_inputs::bounded_encoding,
        theme_business::BusinessProjectionStatus,
        theme_evidence::{MAX_THEME_LINKS, ThemeEvidenceRef},
        theme_result::{
            ThemeBusinessSummary, ThemeCounts, ThemeLinkRow, ThemeObservation, ThemeObservationRow,
            ThemeRunRequest, ThemeSummary, theme_rule_hash,
        },
        time::TimeEvidence,
    },
};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;

pub(super) fn capacity() -> crate::domain::error::DomainError {
    crate::application::history_inputs::capacity("research_links")
}

async fn request(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    remaining: &mut usize,
) -> Result<ThemeRunRequest> {
    Ok(
        super::research_theme_source::original_request(tx, &source.into(), remaining)
            .await?
            .0,
    )
}

pub(super) async fn observations(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    remaining: &mut usize,
) -> Result<BTreeMap<String, ThemeObservationRow>> {
    let raw = raw_observations(tx, source, remaining).await?;
    let mut out = BTreeMap::new();
    for page in raw.chunks(128) {
        let ids: Vec<_> = page.iter().map(|r| r.id.clone()).collect();
        let sizes:Vec<i64>=sqlx::query_scalar("SELECT octet_length(content::text)::bigint FROM theme_observation WHERE run_id=$1 AND id=ANY($2) ORDER BY id")
            .bind(source.evidence_run_id).bind(&ids).fetch_all(&mut **tx).await?;
        if sizes.len() != page.len() {
            return Err(conflict("research_link_observations").into());
        }
        for bytes in sizes {
            charge(remaining, bytes, 16384)?;
        }
        let rows=sqlx::query("SELECT id,theme_id,content FROM theme_observation WHERE run_id=$1 AND id=ANY($2) ORDER BY id")
            .bind(source.evidence_run_id).bind(&ids).fetch_all(&mut **tx).await?;
        if rows.len() != page.len() {
            return Err(conflict("research_link_observations").into());
        }
        for (row, raw) in rows.into_iter().zip(page) {
            let item = ThemeObservationRow {
                id: row.try_get("id")?,
                theme_id: row.try_get("theme_id")?,
                content: typed(row.try_get("content")?)?,
            };
            if item.id != raw.id
                || item.theme_id != raw.theme_id
                || content_hash(&item.content)? != raw.content_hash
            {
                return Err(conflict("research_link_observations").into());
            }
            out.insert(item.id.clone(), item);
        }
    }
    Ok(out)
}

pub(super) fn verify_columns(row: &serde_json::Value, link: &ThemeLinkRow) -> Result<()> {
    let e = &link.evidence;
    let (entity, fact) = match e.evidence {
        ThemeEvidenceRef::News {
            entity_index,
            fact_index,
            ..
        } => (Some(entity_index), fact_index),
        _ => (None, None),
    };
    let expected = serde_json::json!({"security_id":e.security_id,"link_kind":e.link_kind,
        "support":e.support,"quality":e.quality,"entity_index":entity,"fact_index":fact});
    for (key, value) in expected.as_object().unwrap() {
        if &row[key] != value {
            return Err(conflict("research_link_columns").into());
        }
    }
    // PostgreSQL and serde use different RFC3339 spellings; compare instants.
    for (key, expected) in [
        ("valid_from", Some(e.validity.valid_from)),
        ("valid_to", e.validity.valid_to),
        ("known_at", e.known_at.at()),
        ("observed_at", Some(e.observed_at)),
    ] {
        let actual: Option<chrono::DateTime<chrono::Utc>> = typed(row[key].clone())?;
        if actual != expected {
            return Err(conflict("research_link_columns").into());
        }
    }
    Ok(())
}

pub(super) async fn link_evidence(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    news: (ResearchNewsEvidence, Vec<ThemeLinkRow>),
    groups: (ResearchGroupEvidence, Vec<ThemeLinkRow>),
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchLinkEvidence> {
    link_evidence_borrowed(
        tx,
        source,
        (&news.0, news.1),
        (&groups.0, groups.1),
        rules,
        remaining,
    )
    .await
}

/// Compose without cloning the already verified complete news and group evidence.
pub(super) async fn link_evidence_borrowed(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    news: (&ResearchNewsEvidence, Vec<ThemeLinkRow>),
    groups: (&ResearchGroupEvidence, Vec<ThemeLinkRow>),
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchLinkEvidence> {
    let (news, mut projected) = news;
    let (groups, trading) = groups;
    let day_hash = content_hash(source)?;
    if news.source_day_hash != day_hash
        || groups.source_day_hash != day_hash
        || news.content_hash != news.fingerprint(rules)?
        || groups.content_hash != groups.fingerprint(rules)?
    {
        return Err(conflict("research_link_sources").into());
    }
    let request = request(tx, source, remaining).await?;
    let business = super::research_business::business_evidence(
        tx,
        request.business_context.clone(),
        &request.context,
        source.provenance,
        remaining,
    )
    .await?;
    let observed = observations(tx, source, remaining).await?;
    let business_observations: BTreeMap<_, _> = observed
        .iter()
        .filter(|(_, o)| matches!(o.content, ThemeObservation::Business { .. }))
        .collect();
    if business_observations.len() != business.links.len() {
        return Err(conflict("research_business_projection").into());
    }
    if projected.len() + trading.len() + business.links.len() > MAX_THEME_LINKS {
        return Err(capacity().into());
    }
    projected.extend(trading);
    for link in &business.links {
        let observation =
            ThemeObservationRow::new(ThemeObservation::Business { link: link.clone() })?;
        let original = business_observations
            .get(&observation.id)
            .ok_or_else(|| conflict("research_business_projection"))?;
        if content_hash(&observation)? != content_hash(original)? {
            return Err(conflict("research_business_projection").into());
        }
        projected.push(ThemeLinkRow::new(&observation, link.clone())?);
    }
    bounded_encoding(&projected, rules.maximum_frozen_bytes)?;
    let projected_count = projected.len();
    let mut expected: BTreeMap<_, _> = projected.into_iter().map(|l| (l.id.clone(), l)).collect();
    if expected.len() != projected_count || projected_count != source.links {
        return Err(conflict("research_link_inventory").into());
    }
    let mut links = Vec::new();
    let mut after = String::new();
    loop {
        let sizes=sqlx::query("SELECT id,octet_length(to_jsonb(l)::text)::bigint AS bytes FROM theme_link l WHERE run_id=$1 AND id>$2 ORDER BY id LIMIT 128")
            .bind(source.evidence_run_id).bind(&after).fetch_all(&mut **tx).await?;
        if sizes.is_empty() {
            break;
        }
        if links.len() + sizes.len() > source.links {
            return Err(conflict("research_link_inventory").into());
        }
        for row in &sizes {
            charge(remaining, row.try_get("bytes")?, 32768)?;
        }
        let rows: Vec<serde_json::Value> = sqlx::query_scalar(
            "SELECT to_jsonb(l) FROM theme_link l WHERE run_id=$1 AND id>$2 ORDER BY id LIMIT 128",
        )
        .bind(source.evidence_run_id)
        .bind(&after)
        .fetch_all(&mut **tx)
        .await?;
        if rows.len() != sizes.len() {
            return Err(conflict("research_link_inventory").into());
        }
        for (row, size) in rows.into_iter().zip(sizes) {
            let link = ThemeLinkRow {
                id: typed(row["id"].clone())?,
                observation_id: typed(row["observation_id"].clone())?,
                theme_id: typed(row["theme_id"].clone())?,
                evidence: typed(row["content"].clone())?,
            };
            link.validate_observation(
                observed
                    .get(&link.observation_id)
                    .ok_or_else(|| conflict("research_link_observation"))?,
            )?;
            link.evidence
                .validate_context(source.report_id, request.dataset_id())?;
            if !link.evidence.visible_at(source.as_of, source.mode)? {
                return Err(conflict("research_link_visibility").into());
            }
            if link.id != size.try_get::<String, _>("id")?
                || content_hash(&link.evidence)? != typed::<String>(row["content_hash"].clone())?
            {
                return Err(conflict("research_link_body").into());
            }
            verify_columns(&row, &link)?;
            let original = expected
                .remove(&link.id)
                .ok_or_else(|| conflict("research_link_projection"))?;
            if content_hash(&original)? != content_hash(&link)? {
                return Err(conflict("research_link_projection").into());
            }
            after = link.id.clone();
            links.push(link);
        }
    }
    if !expected.is_empty() || links.len() != source.links {
        return Err(conflict("research_link_inventory").into());
    }
    let summary_size: i64 = sqlx::query_scalar(
        "SELECT octet_length(summary::text)::bigint FROM theme_evidence_run WHERE id=$1",
    )
    .bind(source.evidence_run_id)
    .fetch_one(&mut **tx)
    .await?;
    charge(remaining, summary_size, 1024 * 1024)?;
    let summary: ThemeSummary = typed(
        sqlx::query_scalar("SELECT summary FROM theme_evidence_run WHERE id=$1")
            .bind(source.evidence_run_id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    let counts = ThemeCounts::from_rows(&observed.into_values().collect::<Vec<_>>(), &links);
    let projected_business = ThemeBusinessSummary {
        status: business.status,
        dataset_hash: business.dataset_hash,
        provenance: business.provenance,
        non_business_relations: business.non_business_relations,
        excluded_relations: business.excluded_relations,
        retracted_relations: business.retracted_relations,
        unavailable_evidence_relations: business.unavailable_evidence_relations,
        source_selection_conflicts: business.source_selection_conflicts,
        limitations: business.limitations,
    };
    if counts != summary.counts
        || content_hash(&projected_business)? != content_hash(&summary.business)?
    {
        return Err(conflict("research_link_summary").into());
    }
    let observed_news_links =
        matches!(news.capability, Capability::Available { .. }).then_some(counts.news_links);
    let observed_trading_links =
        matches!(groups.capability, Capability::Available { .. }).then_some(counts.trading_links);
    let observed_business_links = (summary.business.status
        != BusinessProjectionStatus::Unavailable)
        .then_some(counts.business_links);
    let latest_received_at = links.iter().map(|l| l.evidence.observed_at).fold(
        news.latest_received_at.max(groups.latest_received_at),
        |a, b| a.max(b),
    );
    let mut limitations = summary.limitations.clone();
    limitations.extend(summary.business.limitations.clone());
    for (kind, evidence) in [("news", &news.capability), ("groups", &groups.capability)] {
        match evidence {
            Capability::Missing { reason } => limitations.push(format!("{kind}_missing:{reason}")),
            Capability::Available {
                limitations: source,
                ..
            } => limitations.extend(source.iter().map(|v| format!("{kind}:{v}"))),
        }
    }
    let capability = if observed_news_links.is_none()
        && observed_trading_links.is_none()
        && observed_business_links.is_none()
    {
        Capability::Missing {
            reason: "all_association_sources_unavailable".into(),
        }
    } else {
        Capability::Available {
            source_ref_hash: content_hash(&(
                &day_hash,
                &news.content_hash,
                &groups.content_hash,
                &summary.business,
                &links,
            ))?,
            rule_hash: theme_rule_hash()?,
            known_at: TimeEvidence::Unverified {
                at: source.as_of,
                reason: "sealed_association_derivation; per_link_time_and_quality_preserved".into(),
            },
            received_at: latest_received_at,
            limitations,
        }
    };
    let mut result = ResearchLinkEvidence {
        source_day_hash: day_hash,
        report_id: source.report_id,
        report_hash: source.report_hash.clone(),
        evidence_run_id: source.evidence_run_id,
        evidence_hash: source.evidence_hash.clone(),
        news_evidence_hash: news.content_hash.clone(),
        group_evidence_hash: groups.content_hash.clone(),
        business_dataset_id: request.dataset_id(),
        business: summary.business,
        counts,
        observed_news_links,
        observed_trading_links,
        observed_business_links,
        latest_received_at,
        links,
        capability,
        content_hash: String::new(),
    };
    result.content_hash = result.fingerprint(rules)?;
    Ok(result)
}
