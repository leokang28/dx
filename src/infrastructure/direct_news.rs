//! Final-news reads use one snapshot and exclude mutable processing metadata.
use crate::{
    application::error::{AppError, Result},
    domain::{error::DomainError, news_input::*, policy::content_hash},
};
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};
use std::time::{Duration, Instant};

pub const NEWS_QUERY: &str = "SELECT CASE WHEN octet_length(row_to_json(n)::text)<=1048576 THEN row_to_json(n)::text ELSE NULL END AS raw FROM (SELECT public_id,source,source_item_id,published_at,title,content,source_url FROM public.news_article WHERE published_at >= $1 AND published_at < $2 AND ($3::timestamptz IS NULL OR (published_at,public_id COLLATE \"C\")>($3,$4 COLLATE \"C\")) ORDER BY published_at,public_id COLLATE \"C\" LIMIT $5) n";

#[derive(Clone, Copy)]
pub struct NewsBudget {
    pub page_size: usize,
    pub max_rows: usize,
    pub max_bytes: usize,
    pub timeout: Duration,
}
impl Default for NewsBudget {
    fn default() -> Self {
        Self {
            page_size: 32,
            max_rows: 100_000,
            max_bytes: 128 * 1024 * 1024,
            timeout: Duration::from_secs(30),
        }
    }
}

pub async fn read_window(pool: &PgPool, request: &NewsReadRequest) -> Result<NewsRead> {
    read_with_budget(pool, request, NewsBudget::default()).await
}
pub async fn read_with_budget(
    pool: &PgPool,
    request: &NewsReadRequest,
    budget: NewsBudget,
) -> Result<NewsRead> {
    request.validate()?;
    let max = NewsBudget::default();
    if budget.page_size == 0
        || budget.page_size > max.page_size
        || budget.max_rows == 0
        || budget.max_rows > max.max_rows
        || budget.max_bytes == 0
        || budget.max_bytes > max.max_bytes
        || budget.timeout.is_zero()
        || budget.timeout > max.timeout
    {
        return Err(DomainError::invalid("budget", "positive bounded news budget required").into());
    }
    tokio::time::timeout(budget.timeout, scan(pool, request, budget))
        .await
        .map_err(|_| AppError::WorkTimeout)?
}
fn now() -> DateTime<Utc> {
    DateTime::from_timestamp_micros(Utc::now().timestamp_micros()).expect("current timestamp")
}
async fn scan(pool: &PgPool, request: &NewsReadRequest, budget: NewsBudget) -> Result<NewsRead> {
    let timer = Instant::now();
    let started_at = now();
    if request.to > started_at {
        return Err(DomainError::invalid("to", "news window ends in the future").into());
    }
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL lock_timeout='1s'")
        .execute(&mut *tx)
        .await?;
    let mut after: Option<NewsKey> = None;
    let mut raw_bytes = 0;
    let mut pages = 0;
    let mut articles = Vec::new();
    loop {
        let rows = sqlx::query(NEWS_QUERY)
            .bind(request.from)
            .bind(request.to)
            .bind(after.as_ref().map(|k| k.published_at))
            .bind(after.as_ref().map(|k| k.public_id.as_str()))
            .bind(budget.page_size as i32)
            .fetch_all(&mut *tx)
            .await?;
        pages += 1;
        let exhausted = rows.len() < budget.page_size;
        for row in rows {
            let raw: Option<String> = row.try_get("raw")?;
            let raw = raw.ok_or_else(|| {
                DomainError::new("capacity_exceeded", "source_row", "article exceeds 1 MiB")
            })?;
            raw_bytes += raw.len();
            if articles.len() >= budget.max_rows || raw_bytes > budget.max_bytes {
                return Err(DomainError::new(
                    "capacity_exceeded",
                    "unit",
                    "news unit exceeds row or byte budget",
                )
                .into());
            }
            let article: Article = serde_json::from_str(&raw).map_err(|_| {
                DomainError::invalid("source_row", "invalid news business projection")
            })?;
            let key = article.key();
            key.validate()?;
            if key.published_at < request.from
                || key.published_at >= request.to
                || after.as_ref().is_some_and(|previous| &key <= previous)
            {
                return Err(DomainError::invalid(
                    "source_key",
                    "invalid or non-advancing news key",
                )
                .into());
            }
            after = Some(key);
            articles.push(article);
        }
        if exhausted {
            break;
        }
    }
    tx.commit().await?;
    let first_read_at = now();
    let scanned = articles.len();
    let mut accepted = Vec::new();
    let mut rejected = Vec::new();
    let mut references = Vec::new();
    let mut title_only = 0;
    for article in articles {
        if timer.elapsed() >= budget.timeout {
            return Err(AppError::WorkTimeout);
        }
        let reference = NewsReference {
            key: article.key(),
            source_content_hash: article.fingerprint()?,
        };
        references.push(reference.clone());
        match article.validate() {
            Ok(()) => {
                title_only += usize::from(article.title_only());
                accepted.push(NewsInput { reference, article });
            }
            Err(error) => rejected.push(NewsRejection { reference, error }),
        }
    }
    let hash = content_hash(&(
        SOURCE,
        PROJECTION,
        PARSER,
        request.from,
        request.to,
        references,
    ))?;
    if timer.elapsed() >= budget.timeout {
        return Err(AppError::WorkTimeout);
    }
    let summary = NewsReadSummary {
        scope: request.clone(),
        source: SOURCE.into(),
        projection_version: PROJECTION.into(),
        parser_version: PARSER.into(),
        started_at,
        first_read_at,
        scanned,
        accepted: accepted.len(),
        rejected: rejected.len(),
        title_only,
        raw_bytes,
        pages,
        elapsed_ms: timer.elapsed().as_millis(),
        content_hash: hash,
        scan_complete: true,
    };
    Ok(NewsRead {
        summary,
        accepted,
        rejected,
    })
}
