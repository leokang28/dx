//! User-confirmed final articles; publication and local capture remain distinct.
use crate::domain::{
    error::{DomainError, Result},
    policy::raw_hash,
    record::*,
    time::{TimeEvidence, VersionTimes},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const SOURCE: &str = "news.postgres";
pub const PARSER: &str = "news-final-row-v2";
pub const FINAL_NEWS_CONTRACT: &str = "user-confirmed-final-news-v1:2026-11-18:published_at";
pub const COVERAGE_LIMITATION: &str = "final_news_window_coverage_unverified";

#[derive(Clone)]
pub struct NewsWindow {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub limit: u16,
    pub after: Option<crate::application::ingestion::Cursor>,
}
impl NewsWindow {
    pub fn validate(&self) -> Result<()> {
        crate::domain::time::validate_timestamp(self.start, "from")?;
        crate::domain::time::validate_timestamp(self.end, "to")?;
        if self.start >= self.end
            || self.end - self.start > chrono::Duration::days(7)
            || !(1..=32).contains(&self.limit)
        {
            return Err(DomainError::invalid(
                "source_window",
                "nonempty window <=7 days and limit 1..32 required",
            ));
        }
        if let Some(cursor) = &self.after {
            let at = DateTime::from_timestamp_micros(cursor.sequence)
                .ok_or_else(|| DomainError::invalid("cursor", "invalid timestamp cursor"))?;
            if at < self.start || at >= self.end || cursor.key.is_empty() {
                return Err(DomainError::invalid(
                    "cursor",
                    "cursor outside source window",
                ));
            }
        }
        Ok(())
    }
    pub fn empty_page(&self) -> crate::application::ingestion::ImportPage {
        crate::application::ingestion::ImportPage {
            coverage_limitation: Some(COVERAGE_LIMITATION.into()),
            observed_at: None,
            collection_error: None,
            source: SOURCE.into(),
            cursor: self.after.clone(),
            next_cursor: None,
            exhausted: true,
            coverage_start: self.start,
            coverage_end: self.end,
            records: vec![],
        }
    }
}

pub async fn fetch_page(
    pool: &sqlx::PgPool,
    window: &NewsWindow,
) -> crate::application::error::Result<crate::application::ingestion::ImportPage> {
    use sqlx::Row;
    window.validate()?;
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let observed_at: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    let after = window
        .after
        .as_ref()
        .map(|c| DateTime::from_timestamp_micros(c.sequence).expect("validated cursor"));
    let rows=sqlx::query("SELECT CASE WHEN octet_length(row_to_json(n)::text)<=1048576 THEN row_to_json(n)::text ELSE NULL END AS raw FROM (SELECT id,public_id,source,source_item_id,title,content,source_url,published_at,source_modified_at,created_at,updated_at,content_hash,change_sequence,first_sequence FROM public.news_article WHERE published_at >= $1 AND published_at < $2 AND ($3::timestamptz IS NULL OR (published_at,public_id COLLATE \"C\")>($3,$4 COLLATE \"C\")) ORDER BY published_at,public_id COLLATE \"C\" LIMIT $5) n")
        .bind(window.start).bind(window.end).bind(after).bind(window.after.as_ref().map(|v|&v.key)).bind(i32::from(window.limit)+1).fetch_all(&mut *tx).await?;
    let mut page = window.empty_page();
    page.exhausted = rows.len() <= usize::from(window.limit);
    let mut bytes = 0;
    for row in rows.into_iter().take(usize::from(window.limit)) {
        let raw: Option<String> = row.try_get("raw")?;
        let raw = raw.ok_or_else(|| {
            DomainError::new(
                "capacity_exceeded",
                "source_row",
                "source row exceeds 1 MiB",
            )
        })?;
        let row: SourceNews = serde_json::from_str(&raw).map_err(|_| {
            DomainError::invalid(
                "source_row",
                "connected news schema differs from verified projection",
            )
        })?;
        let cursor = crate::application::ingestion::Cursor {
            sequence: row.published_at.timestamp_micros(),
            key: row.public_id.clone(),
        };
        let record = serde_json::to_value(normalize_current(&raw, observed_at)?).map_err(|_| {
            DomainError::invalid("source_row", "normalization serialization failed")
        })?;
        let size = serde_json::to_vec(&record)
            .map_err(|_| DomainError::invalid("source_row", "normalization serialization failed"))?
            .len();
        if bytes + size > 7 * 1024 * 1024 {
            page.exhausted = false;
            break;
        }
        bytes += size;
        page.records.push(record);
        page.next_cursor = Some(cursor);
    }
    tx.commit().await?;
    page.validate_bounds()?;
    page.validate_cursor()?;
    Ok(page)
}

pub async fn resume_cursor(
    store: &super::facts::PgStore,
    batch: uuid::Uuid,
    window: &NewsWindow,
) -> crate::application::error::Result<Option<crate::application::ingestion::Cursor>> {
    use sqlx::Row;
    let row = sqlx::query(
        "SELECT source,coverage_start,coverage_end,cursor_after FROM ingestion_batch WHERE id=$1",
    )
    .bind(batch)
    .fetch_optional(&store.pool)
    .await?
    .ok_or(crate::application::error::AppError::NotFound)?;
    if row.try_get::<String, _>("source")? != SOURCE
        || row.try_get::<DateTime<Utc>, _>("coverage_start")? != window.start
        || row.try_get::<DateTime<Utc>, _>("coverage_end")? != window.end
    {
        return Err(DomainError::new(
            "context_conflict",
            "after_batch",
            "batch belongs to another source window",
        )
        .into());
    }
    serde_json::from_value(row.try_get("cursor_after")?).map_err(|_| {
        DomainError::new(
            "invariant_violation",
            "cursor",
            "invalid stored source cursor",
        )
        .into()
    })
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceNews {
    pub id: i64,
    pub public_id: String,
    pub source: String,
    pub source_item_id: String,
    pub title: String,
    pub content: Option<String>,
    pub source_url: Option<String>,
    pub published_at: DateTime<Utc>,
    pub source_modified_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub content_hash: String,
    pub change_sequence: i64,
    pub first_sequence: i64,
}
pub fn normalize_current(raw: &str, observed_at: DateTime<Utc>) -> Result<NormalizedRecord> {
    let row: SourceNews = serde_json::from_str(raw)
        .map_err(|_| DomainError::invalid("source", "invalid source row schema"))?;
    let revision = raw_hash(raw.as_bytes());
    let identity = crate::domain::policy::content_hash(&(&row.source, &row.source_item_id))?;
    let body = row.content.filter(|v| !v.trim().is_empty());
    let url = row.source_url.filter(|v| !v.trim().is_empty());
    Ok(NormalizedRecord {
        validity_from_capture: false,
        schema_version: "normalized-0.1".into(),
        source: SOURCE.into(),
        logical_fact_id: identity,
        source_revision_key: revision.clone(),
        source_order: None,
        source_order_evidence: None,
        parser_version: PARSER.into(),
        operation: Operation::Upsert,
        retraction_reason: None,
        times: VersionTimes {
            version_published_at: TimeEvidence::Trusted {
                at: row.published_at,
                evidence: FINAL_NEWS_CONTRACT.into(),
            },
            version_first_seen_at: TimeEvidence::Missing {
                reason: "source first observation is not part of the final-news contract".into(),
            },
            // Supplier observation only. The receiving repository assigns its database clock.
            ingested_at: observed_at,
        },
        raw_payload: RawPayload {
            media_type: "application/json".into(),
            text: raw.to_owned(),
        },
        provenance_kind: Provenance::Source,
        fact: Payload::News(News {
            title: row.title,
            title_only: body.is_none(),
            body,
            body_version_id: revision,
            backfilled: true,
            url_missing_reason: if url.is_none() {
                Some("source row has no URL".into())
            } else {
                None
            },
            url,
            original_published_at: TimeEvidence::Trusted {
                at: row.published_at,
                evidence: FINAL_NEWS_CONTRACT.into(),
            },
            event_time: TimeEvidence::Missing {
                reason: "not supplied; no event-time inference in M0".into(),
            },
        }),
    })
}
