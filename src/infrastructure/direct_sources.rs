//! Source reads are isolated from target transactions and verify frozen keys.
use super::{direct_market, direct_news, market_capture, market_source, source_database};
use crate::{
    application::{
        decoding::decode_record,
        direct_inputs::*,
        error::{AppError, Result},
    },
    domain::{
        direct_inputs::*, error::DomainError, news_input::*, policy::raw_hash, source_read::*,
    },
};
use sqlx::{PgPool, Row};
use std::{collections::BTreeMap, path::Path, time::Duration};

#[derive(Clone)]
pub struct DirectSources {
    pub market: PgPool,
    pub news: PgPool,
}
impl DirectSources {
    pub async fn connect(env: &Path) -> Result<Self> {
        let market =
            source_database::connect_readonly(source_database::market_options(env)?).await?;
        let news = source_database::connect_readonly(source_database::news_options(env)?).await?;
        Ok(Self { market, news })
    }
    pub async fn close(&self) {
        self.market.close().await;
        self.news.close().await;
    }
}
fn changed() -> AppError {
    DomainError::new(
        "source_changed",
        "source_reference",
        "source business content differs from sealed reference",
    )
    .into()
}
fn missing() -> AppError {
    DomainError::new(
        "source_record_missing",
        "source_reference",
        "sealed source key no longer exists",
    )
    .into()
}
fn raw_row(row: sqlx::postgres::PgRow, bytes: &mut usize) -> Result<String> {
    let raw: Option<String> = row.try_get("raw")?;
    let raw = raw.ok_or_else(|| {
        DomainError::new(
            "capacity_exceeded",
            "source_row",
            "source row exceeds 1 MiB",
        )
    })?;
    *bytes += raw.len();
    if *bytes > 128 * 1024 * 1024 {
        return Err(
            DomainError::new("capacity_exceeded", "unit", "reread exceeds byte budget").into(),
        );
    }
    Ok(raw)
}
fn check_validation(
    expected: &InputMember,
    result: std::result::Result<(), DomainError>,
) -> Result<()> {
    match (&expected.rejection, result) {
        (None, Ok(())) => Ok(()),
        (Some(old), Err(current)) if old == &current => Ok(()),
        _ => Err(changed()),
    }
}
impl DirectSource for DirectSources {
    async fn capture(&self, scope: &InputScope) -> Result<CapturedUnit> {
        match scope {
            InputScope::Market(w) => Ok(CapturedUnit::from_daily(
                &direct_market::read_window(&self.market, w).await?,
            )),
            InputScope::News(w) => Ok(CapturedUnit::from_news(
                &direct_news::read_window(&self.news, w).await?,
            )),
        }
    }
    async fn reread(&self, unit: &StoredUnit) -> Result<SourceValues> {
        unit.capture.validate()?;
        tokio::time::timeout(Duration::from_secs(30), self.reread_inner(unit))
            .await
            .map_err(|_| AppError::WorkTimeout)?
    }
}
impl DirectSources {
    async fn reread_inner(&self, unit: &StoredUnit) -> Result<SourceValues> {
        let is_market = matches!(unit.capture.metadata.scope, InputScope::Market(_));
        let pool = if is_market { &self.market } else { &self.news };
        let mut tx = pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL extra_float_digits=3")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        let mut bytes = 0;
        let mut raw_values = Vec::new();
        for (page_index, page) in unit
            .capture
            .members
            .chunks(if is_market { 1024 } else { 32 })
            .enumerate()
        {
            let page_started = std::time::Instant::now();
            let rows = if is_market {
                let keys = page
                    .iter()
                    .map(|m| match &m.key {
                        InputKey::Market(k) => Ok(k),
                        _ => Err(changed()),
                    })
                    .collect::<Result<Vec<_>>>()?;
                sqlx::query(market_capture::DAILY_KEYS_QUERY)
                    .bind(keys.iter().map(|k| k.time).collect::<Vec<_>>())
                    .bind(keys.iter().map(|k| k.code.as_str()).collect::<Vec<_>>())
                    // Explicit bounds permit pruning the source's time partitions.
                    .bind(keys.first().expect("nonempty page").time)
                    .bind(keys.last().expect("nonempty page").time)
                    .fetch_all(&mut *tx)
                    .await?
            } else {
                let keys = page
                    .iter()
                    .map(|m| match &m.key {
                        InputKey::News(k) => Ok(k.public_id.as_str()),
                        _ => Err(changed()),
                    })
                    .collect::<Result<Vec<_>>>()?;
                sqlx::query("SELECT CASE WHEN octet_length(row_to_json(n)::text)<=1048576 THEN row_to_json(n)::text ELSE NULL END AS raw FROM (SELECT public_id,source,source_item_id,published_at,title,content,source_url FROM public.news_article WHERE public_id=ANY($1) ORDER BY published_at,public_id COLLATE \"C\") n").bind(keys).fetch_all(&mut *tx).await?
            };
            if rows.len() != page.len() {
                return Err(missing());
            }
            tracing::debug!(input_unit=%unit.id,page_index,rows=rows.len(),elapsed_ms=page_started.elapsed().as_millis(),"source reference page read");
            for row in rows {
                raw_values.push(raw_row(row, &mut bytes)?);
            }
        }
        tx.commit().await?;
        tracing::debug!(input_unit=%unit.id,rows=raw_values.len(),"source reference SQL complete; validating projection");
        let observed = unit.capture.metadata.first_read_at;
        if is_market {
            let mut by_key = BTreeMap::new();
            for raw in raw_values {
                let key = market_capture::row_cursor(&raw)?;
                if by_key.insert(key, raw).is_some() {
                    return Err(changed());
                }
            }
            let mut records = Vec::new();
            for (index, reference) in unit.capture.members.iter().enumerate() {
                if index.is_multiple_of(128) {
                    tokio::task::yield_now().await;
                }
                let InputKey::Market(key) = &reference.key else {
                    return Err(changed());
                };
                let raw = by_key.remove(key).ok_or_else(missing)?;
                if raw_hash(raw.as_bytes()) != reference.source_content_hash {
                    return Err(changed());
                }
                let normalized = market_source::map_daily(&raw, observed)
                    .and_then(|r| decode_record(&r))
                    .and_then(|r| {
                        r.validate()?;
                        Ok(r)
                    });
                check_validation(
                    reference,
                    normalized.as_ref().map(|_| ()).map_err(Clone::clone),
                )?;
                if let Ok(record) = normalized {
                    records.push(AcceptedDaily {
                        reference: DailySourceRef {
                            key: key.clone(),
                            source_content_hash: reference.source_content_hash.clone(),
                        },
                        record,
                    });
                }
            }
            Ok(SourceValues::Market(records))
        } else {
            let mut by_id = BTreeMap::new();
            for raw in raw_values {
                let article: Article = serde_json::from_str(&raw).map_err(|_| changed())?;
                if by_id.insert(article.public_id.clone(), article).is_some() {
                    return Err(changed());
                }
            }
            let mut articles = Vec::new();
            for (index, reference) in unit.capture.members.iter().enumerate() {
                if index.is_multiple_of(128) {
                    tokio::task::yield_now().await;
                }
                let InputKey::News(key) = &reference.key else {
                    return Err(changed());
                };
                let article = by_id.remove(&key.public_id).ok_or_else(missing)?;
                if article.fingerprint()? != reference.source_content_hash {
                    return Err(changed());
                }
                check_validation(reference, article.validate())?;
                if reference.rejection.is_none() {
                    articles.push(NewsInput {
                        reference: NewsReference {
                            key: key.clone(),
                            source_content_hash: reference.source_content_hash.clone(),
                        },
                        article,
                    });
                }
            }
            Ok(SourceValues::News(articles))
        }
    }
}
