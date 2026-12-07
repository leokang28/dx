//! One bounded source snapshot. This module never receives a target database.
use super::{calendar_source::CalendarWindow, market_capture, market_source};
use crate::{
    application::{
        decoding::decode_record,
        error::{AppError, Result},
    },
    domain::{error::DomainError, policy::raw_hash, source_read::*},
};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub struct ReadBudget {
    pub page_size: usize,
    pub max_rows: usize,
    pub max_raw_bytes: usize,
    pub timeout: Duration,
}
impl Default for ReadBudget {
    fn default() -> Self {
        Self {
            page_size: 1024,
            max_rows: 70_000,
            max_raw_bytes: 128 * 1024 * 1024,
            timeout: Duration::from_secs(30),
        }
    }
}
impl ReadBudget {
    fn validate(self) -> Result<()> {
        let max = Self::default();
        if self.page_size == 0
            || self.page_size > max.page_size
            || self.max_rows == 0
            || self.max_rows > max.max_rows
            || self.max_raw_bytes == 0
            || self.max_raw_bytes > max.max_raw_bytes
            || self.timeout.is_zero()
            || self.timeout > max.timeout
        {
            return Err(DomainError::invalid(
                "budget",
                "budget must be positive and within hard limits",
            )
            .into());
        }
        Ok(())
    }
}

pub fn validate_request(request: &DailyReadRequest) -> Result<()> {
    request.validate()?;
    CalendarWindow {
        from: request.from,
        to: request.to,
    }
    .validate()?;
    Ok(())
}

pub async fn read_window(pool: &PgPool, request: &DailyReadRequest) -> Result<DailyRead> {
    read_with_budget(pool, request, ReadBudget::default()).await
}

pub async fn read_with_budget(
    pool: &PgPool,
    request: &DailyReadRequest,
    budget: ReadBudget,
) -> Result<DailyRead> {
    validate_request(request)?;
    budget.validate()?;
    tokio::time::timeout(budget.timeout, scan(pool, request, budget))
        .await
        .map_err(|_| AppError::WorkTimeout)?
}

fn now() -> DateTime<Utc> {
    DateTime::from_timestamp_micros(Utc::now().timestamp_micros()).expect("current timestamp")
}

async fn scan(pool: &PgPool, request: &DailyReadRequest, budget: ReadBudget) -> Result<DailyRead> {
    let timer = Instant::now();
    let started_at = now();
    // A future requested cutoff must not admit an actually unfinished daily bar.
    DailyReadRequest {
        as_of: request.as_of.min(started_at),
        ..request.clone()
    }
    .validate()?;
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
    sqlx::query("SET LOCAL lock_timeout='1s'")
        .execute(&mut *tx)
        .await?;
    let securities = request
        .securities
        .as_ref()
        .map(|codes| codes.iter().cloned().collect::<Vec<_>>());
    let mut after = None;
    let mut raw_rows = Vec::new();
    let mut raw_bytes = 0;
    let mut pages = 0;
    loop {
        let rows = market_capture::query_page(
            &mut tx,
            request.from,
            request.to,
            after.as_ref(),
            budget.page_size as i32,
            securities.as_deref(),
        )
        .await?;
        pages += 1;
        let exhausted = rows.len() < budget.page_size;
        for row in rows {
            let raw: Option<String> = row.try_get("raw")?;
            let raw = raw.ok_or_else(|| {
                DomainError::new(
                    "capacity_exceeded",
                    "source_row",
                    "source row exceeds 1 MiB",
                )
            })?;
            let key = market_capture::row_cursor(&raw)?;
            if key.time.time() != chrono::NaiveTime::MIN
                || key.time.date() < request.from
                || key.time.date() >= request.to
                || after.as_ref().is_some_and(|previous| &key <= previous)
            {
                return Err(DomainError::invalid(
                    "source_key",
                    "invalid or non-advancing daily source key",
                )
                .into());
            }
            raw_bytes += raw.len();
            if raw_rows.len() >= budget.max_rows || raw_bytes > budget.max_raw_bytes {
                return Err(DomainError::new(
                    "capacity_exceeded",
                    "unit",
                    "source unit exceeds row or byte budget",
                )
                .into());
            }
            after = Some(key.clone());
            raw_rows.push((key, raw));
        }
        if exhausted {
            break;
        }
    }
    tx.commit().await?;
    let first_read_at = now();
    let scanned = raw_rows.len();
    let mut hash = Sha256::new();
    // Length-framed metadata and ordered source references exclude read time and pagination.
    let scope = serde_json::to_vec(&(
        market_source::SOURCE,
        market_capture::PROJECTION,
        market_source::PARSER,
        request.from,
        request.to,
        &request.securities,
    ))
    .map_err(|_| DomainError::invalid("scope", "cannot encode scope"))?;
    hash.update((scope.len() as u64).to_be_bytes());
    hash.update(scope);
    let mut accepted = Vec::new();
    let mut rejected = Vec::new();
    for (index, (key, raw)) in raw_rows.into_iter().enumerate() {
        // A full-market unit can spend seconds normalizing after SQL finishes.
        // Yield within this CPU loop so lease heartbeats and cancellation keep running.
        if index.is_multiple_of(128) {
            tokio::task::yield_now().await;
        }
        if timer.elapsed() >= budget.timeout {
            return Err(AppError::WorkTimeout);
        }
        let reference = DailySourceRef {
            key,
            source_content_hash: raw_hash(raw.as_bytes()),
        };
        let encoded = serde_json::to_vec(&reference)
            .map_err(|_| DomainError::invalid("source_key", "cannot encode key"))?;
        hash.update((encoded.len() as u64).to_be_bytes());
        hash.update(encoded);
        let mapped = market_source::map_daily(&raw, first_read_at)
            .and_then(|json| decode_record(&json))
            .and_then(|record| {
                record.validate()?;
                Ok(record)
            });
        match mapped {
            Ok(record) => accepted.push(AcceptedDaily { reference, record }),
            Err(error) => rejected.push(RejectedDaily { reference, error }),
        }
    }
    if timer.elapsed() >= budget.timeout {
        return Err(AppError::WorkTimeout);
    }
    let summary = DailyReadSummary {
        source: market_source::SOURCE.into(),
        projection_version: market_capture::PROJECTION.into(),
        parser_version: market_source::PARSER.into(),
        scope: request.clone(),
        started_at,
        first_read_at,
        scanned,
        accepted: accepted.len(),
        rejected: rejected.len(),
        pages,
        raw_bytes,
        elapsed_ms: timer.elapsed().as_millis(),
        content_hash: hex::encode(hash.finalize()),
        scan_complete: true,
        data_quality: if rejected.is_empty() {
            "no_rejections"
        } else {
            "has_rejections"
        }
        .into(),
        research_eligible: false,
    };
    Ok(DailyRead {
        summary,
        accepted,
        rejected,
    })
}
