//! Bounded article receipts and candidate membership from one database snapshot.
use super::{
    history_runs::typed, research_candidates::charge, research_receipts::ResearchReceipts,
};
use crate::{
    application::{error::Result, history_inputs::conflict},
    domain::{
        direct_inputs::{InputKey, InputScope},
        episode_contract::digest,
        news_result::ArticleEvidence,
        policy::content_hash,
        time::Mode,
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

/// Bind actual input keys and rejection evidence to the immutable page hashes.
async fn input_pages(
    tx: &mut Transaction<'_, Postgres>,
    receipts: &ResearchReceipts,
    remaining: &mut usize,
) -> Result<()> {
    for (unit, metadata) in &receipts.units {
        if matches!(metadata.scope, InputScope::News(_)) {
            super::research_input_pages::visit_unit(
                tx,
                *unit,
                metadata,
                remaining,
                "research_news_input_page",
                |_, _| Ok(()),
            )
            .await?;
        }
    }
    Ok(())
}

/// Only fields used by the frozen news projection are transferred; URLs and
/// growing global event membership are neither read nor used as feature evidence.
pub(super) async fn article_page(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
    after: Uuid,
    receipts: &ResearchReceipts,
    remaining: &mut usize,
) -> Result<Vec<ArticleEvidence>> {
    let rows=sqlx::query("SELECT a.id,a.input_unit_id,a.member_ordinal,CASE WHEN octet_length(a.source)<=64 THEN a.source END AS source,CASE WHEN octet_length(a.public_id)<=64 THEN a.public_id END AS public_id,CASE WHEN octet_length(a.source_content_hash)=64 THEN a.source_content_hash END AS source_content_hash,a.published_at,a.first_read_at,a.title_only,a.title_excerpt,m.source_key,m.key_hash,m.source_content_hash AS input_hash,m.accepted,EXISTS(SELECT 1 FROM news_candidate_evidence c WHERE c.run_id=r.run_id AND c.evidence_id=a.id) AS has_candidate FROM news_run_article r JOIN article_evidence a ON a.id=r.evidence_id JOIN direct_input_member m ON m.unit_id=a.input_unit_id AND m.ordinal=a.member_ordinal WHERE r.run_id=$1 AND r.evidence_id>$2 ORDER BY r.evidence_id LIMIT 128")
        .bind(run).bind(after).fetch_all(&mut **tx).await?;
    // SQL CHECKs cap title excerpts and input keys; CASE bounds legacy text fields.
    charge(remaining, (rows.len() * 4096) as i64, 128 * 4096)?;
    let mut out = Vec::new();
    for row in rows {
        let article = ArticleEvidence {
            id: row.try_get("id")?,
            input_unit_id: row.try_get("input_unit_id")?,
            member_ordinal: usize::try_from(row.try_get::<i32, _>("member_ordinal")?)
                .map_err(|_| conflict("research_article_reference"))?,
            source: row
                .try_get::<Option<String>, _>("source")?
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| conflict("research_article_source"))?,
            public_id: row
                .try_get::<Option<String>, _>("public_id")?
                .ok_or_else(|| conflict("research_article_source"))?,
            source_content_hash: row
                .try_get::<Option<String>, _>("source_content_hash")?
                .filter(|v| digest(v))
                .ok_or_else(|| conflict("research_article_source"))?,
            published_at: row.try_get("published_at")?,
            first_read_at: row.try_get("first_read_at")?,
            title_only: row.try_get("title_only")?,
            title_excerpt: row.try_get("title_excerpt")?,
            source_url: None,
        };
        let metadata = receipts
            .units
            .get(&article.input_unit_id)
            .ok_or_else(|| conflict("research_article_receipt"))?;
        let key: InputKey = typed(row.try_get("source_key")?)?;
        if article.id.is_nil()
            || article.member_ordinal >= metadata.scanned
            || !matches!(&metadata.scope,InputScope::News(scope) if article.published_at>=scope.from && article.published_at<scope.to)
            || article.published_at > receipts.plan.as_of
            || article.first_read_at != metadata.first_read_at
            || (receipts.plan.mode == Mode::StrictLive
                && article.first_read_at > receipts.plan.as_of)
            || !row.try_get::<bool, _>("accepted")?
            || !row.try_get::<bool, _>("has_candidate")?
            || row.try_get::<String, _>("input_hash")? != article.source_content_hash
            || row.try_get::<String, _>("key_hash")? != content_hash(&key)?
            || !matches!(&key,InputKey::News(key) if key.public_id==article.public_id && key.published_at==article.published_at && key.validate().is_ok())
        {
            return Err(conflict("research_article_reference").into());
        }
        out.push(article);
    }
    Ok(out)
}

pub(super) struct ArticleInventory {
    pub content_hash: String,
    pub latest_published_at: Option<DateTime<Utc>>,
    /// Only candidate anchors are retained; non-anchor article bodies are discarded per page.
    pub anchors: BTreeMap<Uuid, ArticleEvidence>,
}
pub(super) async fn inventory(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
    expected: usize,
    anchor_ids: &std::collections::BTreeSet<Uuid>,
    receipts: &ResearchReceipts,
    remaining: &mut usize,
) -> Result<ArticleInventory> {
    inventory_with_articles(tx, run, expected, anchor_ids, receipts, remaining, None).await
}

pub(super) struct RetainedArticles<'a> {
    pub rows: &'a mut Vec<ArticleEvidence>,
    pub remaining: &'a mut usize,
}

pub(super) async fn inventory_with_articles(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
    expected: usize,
    anchor_ids: &std::collections::BTreeSet<Uuid>,
    receipts: &ResearchReceipts,
    remaining: &mut usize,
    mut retained: Option<&mut RetainedArticles<'_>>,
) -> Result<ArticleInventory> {
    let mut counts = BTreeMap::<Uuid, usize>::new();
    let mut pages = Vec::new();
    let mut anchors = BTreeMap::new();
    let mut after = Uuid::nil();
    let mut latest_published_at = None;
    let mut count = 0;
    loop {
        let page = article_page(tx, run, after, receipts, remaining).await?;
        if page.is_empty() {
            break;
        }
        if count + page.len() > expected {
            return Err(conflict("research_news_articles").into());
        }
        pages.push(content_hash(&page)?);
        for article in page {
            after = article.id;
            count += 1;
            *counts.entry(article.input_unit_id).or_default() += 1;
            latest_published_at = Some(
                latest_published_at.map_or(article.published_at, |at: DateTime<Utc>| {
                    at.max(article.published_at)
                }),
            );
            if let Some(selection) = retained.as_mut() {
                super::research_market::retain(&article, selection.remaining)?;
                selection.rows.push(article.clone());
            }
            if anchor_ids.contains(&article.id) {
                anchors.insert(article.id, article);
            }
        }
    }
    if count != expected
        || anchors.len() != anchor_ids.len()
        || receipts.units.iter().any(|(id, u)| {
            matches!(u.scope, InputScope::News(_))
                && counts.get(id).copied().unwrap_or(0) != u.accepted
        })
    {
        return Err(conflict("research_news_articles").into());
    }
    input_pages(tx, receipts, remaining).await?;
    Ok(ArticleInventory {
        content_hash: content_hash(&("research-news-articles-v1", count, pages))?,
        latest_published_at,
        anchors,
    })
}

pub(super) async fn members(
    tx: &mut Transaction<'_, Postgres>,
    run: Uuid,
    ordinal: i32,
    expected: usize,
    anchor: Uuid,
    window_seconds: i64,
    remaining: &mut usize,
) -> Result<String> {
    member_inventory(
        tx,
        MemberRead {
            run,
            ordinal,
            expected,
            anchor,
            window_seconds,
        },
        remaining,
        None,
    )
    .await
}

pub(super) struct MemberRead {
    pub run: Uuid,
    pub ordinal: i32,
    pub expected: usize,
    pub anchor: Uuid,
    pub window_seconds: i64,
}
pub(super) struct MemberIds<'a> {
    pub rows: &'a mut Vec<Uuid>,
    pub remaining: &'a mut usize,
}

pub(super) async fn member_inventory(
    tx: &mut Transaction<'_, Postgres>,
    read: MemberRead,
    remaining: &mut usize,
    mut selected: Option<MemberIds<'_>>,
) -> Result<String> {
    let MemberRead {
        run,
        ordinal,
        expected,
        anchor,
        window_seconds,
    } = read;
    if !(1..=700000).contains(&expected) {
        return Err(conflict("research_news_members").into());
    }
    let mut keys = Vec::new();
    let mut after = Uuid::nil();
    let mut anchor_found = false;
    let mut first = None;
    let mut last = None;
    loop {
        let rows=sqlx::query("SELECT a.id,a.input_unit_id,a.member_ordinal,CASE WHEN octet_length(a.source_content_hash)=64 THEN a.source_content_hash END AS hash,a.published_at FROM news_candidate_evidence c JOIN article_evidence a ON a.id=c.evidence_id WHERE c.run_id=$1 AND c.ordinal=$2 AND c.evidence_id>$3 ORDER BY c.evidence_id LIMIT 128")
            .bind(run).bind(ordinal).bind(after).fetch_all(&mut **tx).await?;
        if rows.is_empty() {
            break;
        }
        if keys.len() + rows.len() > expected {
            return Err(conflict("research_news_members").into());
        }
        charge(remaining, (rows.len() * 160) as i64, 128 * 160)?;
        for row in rows {
            after = row.try_get("id")?;
            if let Some(selection) = selected.as_mut() {
                super::research_market::retain(&after, selection.remaining)?;
                selection.rows.push(after);
            }
            anchor_found |= after == anchor;
            let at: DateTime<Utc> = row.try_get("published_at")?;
            first = Some(first.map_or(at, |previous: DateTime<Utc>| previous.min(at)));
            last = Some(last.map_or(at, |previous: DateTime<Utc>| previous.max(at)));
            let hash = row
                .try_get::<Option<String>, _>("hash")?
                .filter(|v| digest(v))
                .ok_or_else(|| conflict("research_news_members"))?;
            keys.push((
                row.try_get::<Uuid, _>("input_unit_id")?,
                row.try_get::<i32, _>("member_ordinal")?,
                hash,
            ));
        }
    }
    if keys.len() != expected
        || !anchor_found
        || last
            .zip(first)
            .is_none_or(|(last, first)| (last - first).num_seconds() >= window_seconds)
    {
        return Err(conflict("research_news_members").into());
    }
    keys.sort();
    if keys.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(conflict("research_news_members").into());
    }
    Ok(content_hash(&keys)?)
}
