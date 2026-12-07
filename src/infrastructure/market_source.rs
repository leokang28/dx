//! User-confirmed unadjusted daily prices; no local adjustment.
use super::{
    calendar_source::CalendarWindow,
    market_capture::{self, CaptureRequest, RawCursor},
};
use crate::{
    application::{
        error::{AppError, Result},
        ingestion::{Cursor, ImportPage},
    },
    domain::{
        error::DomainError,
        policy::raw_hash,
        record::PriceBasis,
        time::{TimeEvidence, VersionTimes},
    },
};
use chrono::{DateTime, TimeZone, Utc};
use serde::Deserialize;
use sqlx::{PgPool, Row};

pub const SOURCE: &str = "market.postgres.stock_daily";
pub const PARSER: &str = "stock-daily-final-row-v2";
pub const PRICE_CONTRACT: &str = "user-confirmed-unadjusted-v1:2026-11-18";
pub const FINAL_DAILY_CONTRACT: &str = "user-confirmed-final-daily-v1:2026-11-18";
pub const LIMITATION: &str = "final_daily_publication_time_and_window_coverage_unverified";

fn to_cursor(raw: &RawCursor) -> Cursor {
    Cursor {
        sequence: chrono_tz::Asia::Shanghai
            .from_local_datetime(&raw.time)
            .single()
            .expect("validated modern Shanghai date")
            .timestamp_micros(),
        key: raw.code.clone(),
    }
}

pub fn empty_page(request: &CaptureRequest) -> Result<ImportPage> {
    request.validate()?;
    let calendar = CalendarWindow {
        from: request.from,
        to: request.to,
    };
    calendar.validate()?;
    let mut page = calendar.empty_page();
    page.source = SOURCE.into();
    page.coverage_limitation = Some(LIMITATION.into());
    page.cursor = request.after.as_ref().map(to_cursor);
    Ok(page)
}

pub async fn resume(pool: &PgPool, batch: uuid::Uuid, request: &mut CaptureRequest) -> Result<()> {
    let empty = empty_page(request)?;
    let row = sqlx::query(
        "SELECT source,coverage_start,coverage_end,cursor_after FROM ingestion_batch WHERE id=$1",
    )
    .bind(batch)
    .fetch_optional(pool)
    .await?
    .ok_or(AppError::NotFound)?;
    if row.try_get::<String, _>("source")? != SOURCE
        || row.try_get::<DateTime<Utc>, _>("coverage_start")? != empty.coverage_start
        || row.try_get::<DateTime<Utc>, _>("coverage_end")? != empty.coverage_end
    {
        return Err(DomainError::new(
            "context_conflict",
            "after_batch",
            "batch belongs to another source window",
        )
        .into());
    }
    let cursor: Option<Cursor> = serde_json::from_value(row.try_get("cursor_after")?)
        .map_err(|_| DomainError::new("invariant_violation", "cursor", "invalid stored cursor"))?;
    request.after = cursor
        .map(|c| {
            let at = DateTime::from_timestamp_micros(c.sequence)
                .ok_or_else(|| DomainError::invalid("cursor", "invalid timestamp cursor"))?;
            Ok::<_, DomainError>(RawCursor {
                time: at.with_timezone(&chrono_tz::Asia::Shanghai).naive_local(),
                code: c.key,
            })
        })
        .transpose()?;
    empty_page(request)?;
    Ok(())
}

pub async fn fetch_page(pool: &PgPool, request: &CaptureRequest) -> Result<ImportPage> {
    let mut page = empty_page(request)?;
    // Reuse the audited, read-only text/bits projection and source cursor.
    let fetched = market_capture::fetch_page(pool, request).await?;
    page.exhausted = fetched.exhausted;
    // Local envelope placeholder at the supported clock precision. The target DB
    // assigns actual first durable capture; source timestamps are never truncated.
    let observed = DateTime::from_timestamp_micros(Utc::now().timestamp_micros())
        .expect("current UTC clock within timestamp range");
    let mut bytes = 0;
    for raw in fetched.rows {
        let cursor = market_capture::row_cursor(&raw)?;
        let record = map_daily(&raw, observed)?;
        let size = serde_json::to_vec(&record)
            .map_err(|_| DomainError::invalid("source_row", "serialization failed"))?
            .len();
        if bytes + size > 7 * 1024 * 1024 {
            page.exhausted = false;
            break;
        }
        bytes += size;
        page.records.push(record);
        page.next_cursor = Some(to_cursor(&cursor));
    }
    page.validate_bounds()?;
    page.validate_cursor()?;
    Ok(page)
}

#[derive(Deserialize)]
struct SourceDaily {
    time: chrono::NaiveDateTime,
    code: String,
    open: Option<String>,
    high: Option<String>,
    low: Option<String>,
    close: Option<String>,
    volume: Option<String>,
    amount: Option<String>,
}

/// Expand PostgreSQL `float8::text` scientific notation (e.g. `5e-05`, `1.2e+06`)
/// into exact plain decimal text without routing through `f64`. Any string with
/// invalid syntax, NaN/Inf, or out-of-range precision is returned unchanged so
/// `Exact::parse` quarantines it with its full raw evidence.
fn normalize_pg_scientific(value: Option<String>) -> Option<String> {
    let raw = value?;
    let Some(e_pos) = raw.find(['e', 'E']) else {
        return Some(raw);
    };
    let (mantissa, exp_part) = raw.split_at(e_pos);
    let exp: i32 = exp_part[1..].parse().ok()?;
    if !(-10..=20).contains(&exp) {
        return Some(raw);
    }
    let (neg, unsigned) = match mantissa.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, mantissa.strip_prefix('+').unwrap_or(mantissa)),
    };
    let (int_part, frac_part) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if int_part.is_empty()
        || !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return Some(raw);
    }
    let digits = format!("{int_part}{frac_part}");
    let decimal_pos = int_part.len() as i32 + exp;
    let plain = if decimal_pos <= 0 {
        let zeros = "0".repeat((-decimal_pos) as usize);
        let frac = format!("{zeros}{digits}");
        let trimmed = frac.trim_end_matches('0');
        if trimmed.is_empty() {
            "0".to_string()
        } else {
            format!("0.{trimmed}")
        }
    } else if (decimal_pos as usize) >= digits.len() {
        let zeros = "0".repeat(decimal_pos as usize - digits.len());
        let int_str = format!("{digits}{zeros}");
        let trimmed = int_str.trim_start_matches('0');
        if trimmed.is_empty() {
            "0".to_string()
        } else {
            trimmed.to_string()
        }
    } else {
        let split = decimal_pos as usize;
        let int_str = digits[..split].trim_start_matches('0');
        let int_str = if int_str.is_empty() { "0" } else { int_str };
        let frac_str = digits[split..].trim_end_matches('0');
        if frac_str.is_empty() {
            int_str.to_string()
        } else {
            format!("{int_str}.{frac_str}")
        }
    };
    if neg && plain != "0" {
        Some(format!("-{plain}"))
    } else {
        Some(plain)
    }
}

/// Preserve nullable/invalid decimals in the normalized envelope so the existing
/// importer quarantines them together with full raw evidence, never as zero.
pub fn map_daily(
    raw: &str,
    observed_at: DateTime<Utc>,
) -> crate::domain::error::Result<serde_json::Value> {
    let row: SourceDaily = serde_json::from_str(raw)
        .map_err(|_| DomainError::invalid("source_row", "invalid daily projection"))?;
    let date = row.time.date();
    if row.time.time() != chrono::NaiveTime::MIN {
        return Err(DomainError::invalid(
            "time",
            "expected a local daily date at midnight",
        ));
    }
    let exchange = super::security_source::exchange_for_code(&row.code)?;
    let sessions = super::calendar_source::regular_sessions(date, exchange)?;
    let close = sessions.last().expect("fixed sessions").end;
    let hash = raw_hash(raw.as_bytes());
    let times = VersionTimes {
        version_published_at: TimeEvidence::Unverified {
            at: close,
            reason: format!(
                "{FINAL_DAILY_CONTRACT}; exploratory session-close anchor only; actual publication time after close is unknown"
            ),
        },
        version_first_seen_at: TimeEvidence::Missing {
            reason: "source first observation absent".into(),
        },
        ingested_at: observed_at,
    };
    Ok(serde_json::json!({
        "schema_version":"normalized-0.1", "source":SOURCE,
        "logical_fact_id":format!("{}:daily:{date}:raw:regular_auction",row.code),
        "source_revision_key":hash,"source_order":null,"source_order_evidence":null,
        "parser_version":PARSER,"operation":"upsert","retraction_reason":null,
        "times":times,"raw_payload":{"media_type":"application/json","text":raw},
        "provenance_kind":"source","fact_kind":"market_bar",
        "payload":{
            "security_id":row.code,"exchange":exchange,"session_date":date,
            "interval_kind":"daily","interval_start":sessions[0].start,"interval_end":close,
            "price_basis":PriceBasis::Raw,
            "open":normalize_pg_scientific(row.open),
            "high":normalize_pg_scientific(row.high),
            "low":normalize_pg_scientific(row.low),
            "close":normalize_pg_scientific(row.close),
            "volume":normalize_pg_scientific(row.volume),
            "volume_unit":"share",
            "amount":normalize_pg_scientific(row.amount),
            "amount_unit":{"currency":"CNY","multiplier":"1"}
        }
    }))
}
