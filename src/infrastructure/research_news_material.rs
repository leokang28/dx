//! Original report news material, independent of M3 history-day selection.
use super::{
    history_runs::typed, research_articles, research_candidates::charge,
    research_receipts::ResearchReceipts,
};
use crate::{
    application::{error::Result, history_inputs::conflict, research_news::ResearchNewsCandidate},
    domain::{
        comparison_news_features::ComparisonNewsWindowCandidate,
        daily_report::{CandidateReport, DailyReportRequest},
        direct_inputs::InputScope,
        episode_contract::digest,
        news_result::{ArticleEvidence, CandidateContent, StoredCandidate},
        news_similarity::SimilarityResult,
        policy::content_hash,
        research_rules::ResearchRules,
        state_inputs::bounded_encoding,
        theme_news::project_news_candidate,
        theme_result::{ThemeLinkRow, ThemeObservation, ThemeObservationRow},
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(super) struct NewsMaterialInputs<'a> {
    pub report: &'a CandidateReport,
    pub request: &'a DailyReportRequest,
    pub receipts: &'a ResearchReceipts,
    pub observations: BTreeMap<String, String>,
}
pub(super) struct NewsMaterial {
    pub candidates: Vec<ResearchNewsCandidate>,
    pub links: Vec<ThemeLinkRow>,
    pub article_inventory_hash: String,
    pub latest_received_at: DateTime<Utc>,
    pub latest_published_at: Option<DateTime<Utc>>,
    pub scanned: usize,
    pub accepted: usize,
    pub rejected: usize,
    pub similarity_status: String,
}

/// Retain only the original candidates actually referenced by selected member runs.
pub(super) struct SelectedCandidates<'a> {
    pub ordinals: &'a BTreeSet<usize>,
    pub rows: BTreeMap<usize, StoredCandidate>,
    pub remaining: &'a mut usize,
}

struct CandidateHeader {
    ordinal: i32,
    event_id: String,
    hash: String,
    members_hash: String,
    members: usize,
    anchor: Uuid,
}
async fn headers(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
    expected: usize,
    remaining: &mut usize,
) -> Result<Vec<CandidateHeader>> {
    let mut out = Vec::new();
    let mut after = -1;
    loop {
        let rows=sqlx::query("SELECT ordinal,event_id,anchor_evidence_id,expected_members,CASE WHEN octet_length(content_hash)=64 THEN content_hash END AS hash,CASE WHEN octet_length(members_hash)=64 THEN members_hash END AS members_hash,octet_length(content::text)::bigint AS bytes FROM news_run_candidate WHERE run_id=$1 AND ordinal>$2 ORDER BY ordinal LIMIT 128")
            .bind(run).bind(after).fetch_all(&mut **tx).await?;
        if rows.is_empty() {
            break;
        }
        if out.len() + rows.len() > expected {
            return Err(conflict("research_news_candidates").into());
        }
        let mut page_remaining = 8 * 1024 * 1024;
        for row in rows {
            let bytes: i64 = row.try_get("bytes")?;
            charge(remaining, bytes, 2 * 1024 * 1024)?;
            charge(&mut page_remaining, bytes, 2 * 1024 * 1024)?;
            after = row.try_get("ordinal")?;
            let hash = row
                .try_get::<Option<String>, _>("hash")?
                .filter(|v| digest(v))
                .ok_or_else(|| conflict("research_news_candidates"))?;
            let members_hash = row
                .try_get::<Option<String>, _>("members_hash")?
                .filter(|v| digest(v))
                .ok_or_else(|| conflict("research_news_candidates"))?;
            let members = usize::try_from(row.try_get::<i32, _>("expected_members")?)
                .map_err(|_| conflict("research_news_candidates"))?;
            if after as usize != out.len() || !(1..=700000).contains(&members) {
                return Err(conflict("research_news_candidates").into());
            }
            out.push(CandidateHeader {
                ordinal: after,
                event_id: row.try_get("event_id")?,
                hash,
                members_hash,
                members,
                anchor: row.try_get("anchor_evidence_id")?,
            });
        }
    }
    if out.len() != expected {
        return Err(conflict("research_news_candidates").into());
    }
    Ok(out)
}

/// The caller verifies the report root, request identity and receipt inventory in this transaction.
pub(super) async fn news_material(
    tx: &mut Transaction<'_, Postgres>,
    input: NewsMaterialInputs<'_>,
    rules: &ResearchRules,
    remaining: &mut usize,
    selected: Option<&mut SelectedCandidates<'_>>,
) -> Result<NewsMaterial> {
    news_material_with_body(tx, input, rules, remaining, selected, None).await
}

pub(super) struct CompleteNewsBody<'a> {
    pub articles: Vec<ArticleEvidence>,
    pub candidates: Vec<ComparisonNewsWindowCandidate>,
    pub remaining: &'a mut usize,
}

/// Keep the existing root proof and optionally retain the full comparison window while scanning.
pub(super) async fn news_material_with_body(
    tx: &mut Transaction<'_, Postgres>,
    input: NewsMaterialInputs<'_>,
    rules: &ResearchRules,
    remaining: &mut usize,
    mut selected: Option<&mut SelectedCandidates<'_>>,
    mut complete: Option<&mut CompleteNewsBody<'_>>,
) -> Result<NewsMaterial> {
    if selected.is_some() && complete.is_some() {
        return Err(conflict("research_news_selected_candidates").into());
    }
    let NewsMaterialInputs {
        report,
        request,
        receipts,
        mut observations,
    } = input;
    if selected.as_ref().is_some_and(|s| !s.rows.is_empty()) {
        return Err(conflict("research_news_selected_candidates").into());
    }
    let mut accepted = 0;
    let mut scanned = 0;
    let mut rejected = 0;
    let mut latest_received = None;
    let mut windows = Vec::new();
    for unit in receipts.units.values() {
        if let InputScope::News(scope) = &unit.scope {
            accepted += unit.accepted;
            scanned += unit.scanned;
            rejected += unit.rejected;
            latest_received = Some(
                latest_received.map_or(unit.first_read_at, |at: DateTime<Utc>| {
                    at.max(unit.first_read_at)
                }),
            );
            windows.push((scope.from, scope.to));
        }
    }
    windows.sort();
    if accepted > 700000
        || windows.is_empty()
        || windows.last().unwrap().1 - windows[0].0 > chrono::Duration::days(7)
    {
        return Err(conflict("research_news_scope").into());
    }
    let latest_received_at = latest_received.ok_or_else(|| conflict("research_news_scope"))?;
    let meta=sqlx::query("SELECT expected_articles,candidate_count,octet_length(to_jsonb(n)::text)::bigint AS bytes FROM news_discovery_run n WHERE id=$1 AND sealed")
        .bind(report.news_run_id).fetch_optional(&mut **tx).await?.ok_or_else(||conflict("research_news_run"))?;
    let expected = usize::try_from(meta.try_get::<i32, _>("candidate_count")?)
        .map_err(|_| conflict("research_news_inventory"))?;
    if meta.try_get::<i32, _>("expected_articles")? as usize != accepted
        || expected > 10000
        || expected != report.summary.counts.news_candidates
        || accepted != report.summary.counts.source_news_articles
        || observations.len() != expected
    {
        return Err(conflict("research_news_inventory").into());
    }
    charge(
        remaining,
        meta.try_get("bytes")?,
        rules.maximum_frozen_bytes * 2,
    )?;
    let run = sqlx::query("SELECT * FROM news_discovery_run WHERE id=$1 AND sealed")
        .bind(report.news_run_id)
        .fetch_one(&mut **tx)
        .await?;
    let similarity: SimilarityResult = typed(run.try_get("similarities")?)?;
    bounded_encoding(&similarity, rules.maximum_frozen_bytes)?;
    let news_request = request.news_request(report.id);
    let request_hash = news_request.identity_hash()?;
    if run.try_get::<Uuid, _>("input_manifest_id")? != report.input_manifest_id
        || run.try_get::<DateTime<Utc>, _>("as_of")? != report.as_of
        || typed::<crate::domain::time::Mode>(serde_json::Value::String(run.try_get("mode")?))?
            != report.mode
        || run.try_get::<String, _>("rule_hash")? != request.news_rules.fingerprint()?
        || run.try_get::<String, _>("rule_version")? != request.news_rules.version
        || run.try_get::<String, _>("dictionary_hash")? != request.dictionary.fingerprint()?
        || run.try_get::<String, _>("dictionary_version")? != request.dictionary.version
        || run.try_get::<String, _>("request_hash")? != request_hash
        || run.try_get::<String, _>("content_hash")? != report.summary.news_content_hash
        || !["complete", "comparison_budget_exceeded"].contains(&similarity.status.as_str())
        || similarity.comparisons > request.news_rules.near_pair_budget
        || similarity.suggestions.len() > similarity.comparisons
    {
        return Err(conflict("research_news_context").into());
    }
    let headers = headers(tx, report.news_run_id, expected, remaining).await?;
    let ids = headers.iter().map(|c| c.anchor).collect::<BTreeSet<_>>();
    let articles = if let Some(body) = complete.as_mut() {
        let mut selection = research_articles::RetainedArticles {
            rows: &mut body.articles,
            remaining: body.remaining,
        };
        research_articles::inventory_with_articles(
            tx,
            report.news_run_id,
            accepted,
            &ids,
            receipts,
            remaining,
            Some(&mut selection),
        )
        .await?
    } else {
        research_articles::inventory(tx, report.news_run_id, accepted, &ids, receipts, remaining)
            .await?
    };
    let mut candidates = Vec::new();
    let mut links = Vec::new();
    let mut output_hashes = Vec::new();
    for page in headers.chunks(128) {
        let ordinals = page.iter().map(|c| c.ordinal).collect::<Vec<_>>();
        let rows=sqlx::query("SELECT ordinal,content FROM news_run_candidate WHERE run_id=$1 AND ordinal=ANY($2) ORDER BY ordinal")
            .bind(report.news_run_id).bind(ordinals).fetch_all(&mut **tx).await?;
        if rows.len() != page.len() {
            return Err(conflict("research_news_candidates").into());
        }
        for (row, header) in rows.into_iter().zip(page) {
            let content: CandidateContent = typed(row.try_get("content")?)?;
            bounded_encoding(&content, 1024 * 1024)?;
            if row.try_get::<i32, _>("ordinal")? != header.ordinal
                || content_hash(&content)? != header.hash
            {
                return Err(conflict("research_news_candidate_hash").into());
            }
            let mut article_ids = Vec::new();
            let member_hash = if let Some(body) = complete.as_mut() {
                research_articles::member_inventory(
                    tx,
                    research_articles::MemberRead {
                        run: report.news_run_id,
                        ordinal: header.ordinal,
                        expected: header.members,
                        anchor: header.anchor,
                        window_seconds: request.news_rules.dedup_window_seconds,
                    },
                    remaining,
                    Some(research_articles::MemberIds {
                        rows: &mut article_ids,
                        remaining: body.remaining,
                    }),
                )
                .await?
            } else {
                research_articles::members(
                    tx,
                    report.news_run_id,
                    header.ordinal,
                    header.members,
                    header.anchor,
                    request.news_rules.dedup_window_seconds,
                    remaining,
                )
                .await?
            };
            if member_hash != header.members_hash {
                return Err(conflict("research_news_members_hash").into());
            }
            let candidate = StoredCandidate {
                ordinal: header.ordinal as usize,
                event_id: header.event_id.clone(),
                member_count: header.members,
                content,
                anchor: articles
                    .anchors
                    .get(&header.anchor)
                    .ok_or_else(|| conflict("research_news_anchor"))?
                    .clone(),
            };
            let projected =
                project_news_candidate(report.id, report.as_of, report.mode, &candidate)?;
            let complete_projection = complete.as_ref().map(|_| projected.clone());
            let observation = ThemeObservationRow::new(ThemeObservation::News {
                news_run_id: report.news_run_id,
                observation: projected.observation,
            })?;
            let observation_hash = content_hash(&observation.content)?;
            if observations.remove(&observation.id).as_deref() != Some(observation_hash.as_str()) {
                return Err(conflict("research_news_projection").into());
            }
            if links.len() + projected.links.len() > crate::domain::theme_evidence::MAX_THEME_LINKS
            {
                return Err(
                    crate::application::history_inputs::capacity("research_news_links").into(),
                );
            }
            for link in projected.links {
                links.push(ThemeLinkRow::new(&observation, link)?);
            }
            output_hashes.push((
                header.ordinal,
                &header.event_id,
                &header.hash,
                header.members as i32,
                &header.members_hash,
            ));
            if let Some(selection) = selected.as_mut()
                && selection.ordinals.contains(&candidate.ordinal)
            {
                super::research_market::retain(&candidate, selection.remaining)?;
                selection.rows.insert(candidate.ordinal, candidate.clone());
            }
            if let Some(body) = complete.as_mut() {
                let projection = complete_projection
                    .ok_or_else(|| conflict("research_news_complete_projection"))?;
                // IDs were charged before insertion by the same retained allowance.
                super::research_market::retain(&(&candidate, &projection), body.remaining)?;
                body.candidates.push(ComparisonNewsWindowCandidate {
                    candidate: candidate.clone(),
                    projection,
                    article_ids,
                });
            }
            candidates.push(ResearchNewsCandidate {
                ordinal: candidate.ordinal,
                event_id: candidate.event_id,
                content_hash: header.hash.clone(),
                members_hash: header.members_hash.clone(),
                member_count: header.members,
                anchor_id: header.anchor,
                observation_id: observation.id,
                observation_hash,
            });
            tokio::task::yield_now().await;
        }
    }
    if !observations.is_empty()
        || content_hash(&(request_hash, &output_hashes, &similarity))?
            != report.summary.news_content_hash
    {
        return Err(conflict("research_news_output_manifest").into());
    }
    bounded_encoding(&links, rules.maximum_frozen_bytes)?;
    if selected
        .as_ref()
        .is_some_and(|s| s.rows.keys().ne(s.ordinals.iter()))
    {
        return Err(conflict("research_news_selected_candidates").into());
    }
    Ok(NewsMaterial {
        candidates,
        links,
        article_inventory_hash: articles.content_hash,
        latest_received_at,
        latest_published_at: articles.latest_published_at,
        scanned,
        accepted,
        rejected,
        similarity_status: similarity.status,
    })
}
