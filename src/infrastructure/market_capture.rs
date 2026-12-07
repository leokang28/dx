//! Bounded immutable capture of source text and binary floating-point evidence.
use crate::{
    application::error::{AppError, Result},
    domain::{error::DomainError, policy::raw_hash},
};
use chrono::NaiveDate;
use serde::Serialize;
use sqlx::{PgPool, Row};
use uuid::Uuid;

const SOURCE: &str = "market.postgres.stock_daily";
pub(crate) const PROJECTION: &str = "stock-daily-text-bits-v1";
pub const LIMITATION: &str = "raw_only_final_daily_window_coverage_unverified";

pub use crate::domain::source_read::DailySourceKey as RawCursor;

#[derive(Clone)]
pub struct CaptureRequest {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub limit: u16,
    pub after: Option<RawCursor>,
}
impl CaptureRequest {
    pub fn validate(&self) -> Result<()> {
        if self.from >= self.to
            || (self.to - self.from).num_days() > 7
            || !(1..=32).contains(&self.limit)
        {
            return Err(DomainError::invalid(
                "window",
                "nonempty date window <=7 days and limit 1..32 required",
            )
            .into());
        }
        if let Some(cursor) = &self.after {
            if cursor.time.date() < self.from || cursor.time.date() >= self.to {
                return Err(DomainError::invalid("cursor", "cursor outside window").into());
            }
            super::security_source::exchange_for_code(&cursor.code)?;
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct RawPage {
    pub(super) rows: Vec<String>,
    pub(super) exhausted: bool,
}

#[derive(Debug, Serialize)]
pub struct CaptureResult {
    pub batch_id: Uuid,
    pub capture_ids: Vec<Uuid>,
    pub accepted: usize,
    pub duplicate: usize,
    pub checkpoint: Option<RawCursor>,
    pub exhausted: bool,
    pub status: String,
    pub coverage_limitation: String,
    pub error_code: Option<String>,
}

pub async fn resume(pool: &PgPool, batch: Uuid, request: &mut CaptureRequest) -> Result<()> {
    let row = sqlx::query(
        "SELECT source,window_start,window_end,cursor_after FROM raw_market_batch WHERE id=$1",
    )
    .bind(batch)
    .fetch_optional(pool)
    .await?
    .ok_or(AppError::NotFound)?;
    if row.try_get::<String, _>("source")? != SOURCE
        || row.try_get::<NaiveDate, _>("window_start")? != request.from
        || row.try_get::<NaiveDate, _>("window_end")? != request.to
    {
        return Err(DomainError::new(
            "context_conflict",
            "after_batch",
            "batch belongs to another window",
        )
        .into());
    }
    request.after = serde_json::from_value(row.try_get("cursor_after")?)
        .map_err(|_| DomainError::new("invariant_violation", "cursor", "invalid stored cursor"))?;
    request.validate()
}

/// Exact shared source projection, also used by the read-only plan diagnostic.
macro_rules! market_query { ($relation:literal,$predicate:literal) => { concat!(r#"SELECT CASE WHEN octet_length(row_to_json(d)::text)<=1048576 THEN row_to_json(d)::text ELSE NULL END AS raw FROM (
        SELECT time,code,open::text AS open,high::text AS high,low::text AS low,close::text AS close,volume::text AS volume,openinterest::text AS openinterest,amount::text AS amount,adj_factor::text AS adj_factor,turnover::text AS turnover,totalcapital::text AS totalcapital,floatcapital::text AS floatcapital,pe_ttm::text AS pe_ttm,pe::text AS pe,pb::text AS pb,
        json_build_object('open',encode(float8send(open),'hex'),'high',encode(float8send(high),'hex'),'low',encode(float8send(low),'hex'),'close',encode(float8send(close),'hex'),'amount',encode(float8send(amount),'hex'),'adj_factor',encode(float8send(adj_factor),'hex'),'turnover',encode(float8send(turnover),'hex'),'totalcapital',encode(float8send(totalcapital),'hex'),'floatcapital',encode(float8send(floatcapital),'hex'),'pe_ttm',encode(float8send(pe_ttm),'hex'),'pe',encode(float8send(pe),'hex'),'pb',encode(float8send(pb),'hex')) AS float8_bits
        FROM "#, $relation, $predicate, r#") d"#) }; }

pub const DAILY_QUERY: &str = market_query!(
    "public.stock_daily",
    r#" WHERE time >= $1 AND time < $2 AND ($3::timestamp IS NULL OR (time,code COLLATE "C")>($3,$4 COLLATE "C")) AND ($6::text[] IS NULL OR code=ANY($6)) ORDER BY time,code COLLATE "C" LIMIT $5
    "#
);
pub const DAILY_KEYS_QUERY: &str = concat!(
    // Range materialization avoids thousands of random code-index probes per page.
    // Membership is still exclusively the frozen keys; new source rows are excluded.
    "WITH bounded AS MATERIALIZED (SELECT time,code,open,high,low,close,volume,openinterest,amount,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM public.stock_daily WHERE time >= $3 AND time <= $4) ",
    market_query!(
        "bounded",
        r#" WHERE (time,code) IN (SELECT * FROM unnest($1::timestamp[],$2::text[])) ORDER BY time,code COLLATE "C" "#
    )
);

pub(crate) async fn query_page(
    connection: &mut sqlx::PgConnection,
    from: NaiveDate,
    to: NaiveDate,
    after: Option<&RawCursor>,
    limit: i32,
    securities: Option<&[String]>,
) -> Result<Vec<sqlx::postgres::PgRow>> {
    Ok(sqlx::query(DAILY_QUERY)
        .bind(from.and_hms_opt(0, 0, 0))
        .bind(to.and_hms_opt(0, 0, 0))
        .bind(after.map(|c| c.time))
        .bind(after.map(|c| c.code.as_str()))
        .bind(limit)
        .bind(securities)
        .fetch_all(connection)
        .await?)
}

pub async fn fetch_page(pool: &PgPool, request: &CaptureRequest) -> Result<RawPage> {
    request.validate()?;
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    // PostgreSQL emits round-trip float text; network-order IEEE bytes preserve
    // the exact stored source values. Rust never parses these values as f64.
    sqlx::query("SET LOCAL extra_float_digits=3")
        .execute(&mut *tx)
        .await?;
    let rows = query_page(
        &mut tx,
        request.from,
        request.to,
        request.after.as_ref(),
        i32::from(request.limit) + 1,
        None,
    )
    .await?;
    let mut page = RawPage {
        rows: vec![],
        exhausted: rows.len() <= usize::from(request.limit),
    };
    let mut bytes = 0;
    for row in rows.into_iter().take(usize::from(request.limit)) {
        let raw: Option<String> = row.try_get("raw")?;
        let raw = raw.ok_or_else(|| {
            DomainError::new(
                "capacity_exceeded",
                "source_row",
                "source row exceeds 1 MiB",
            )
        })?;
        if bytes + raw.len() > 7 * 1024 * 1024 {
            page.exhausted = false;
            break;
        }
        bytes += raw.len();
        page.rows.push(raw);
    }
    tx.commit().await?;
    validate_page(request, &page)?;
    Ok(page)
}

pub(super) fn row_cursor(raw: &str) -> Result<RawCursor> {
    // Other fields remain opaque evidence; no decimal, unit or price conversion.
    #[derive(serde::Deserialize)]
    struct Key {
        time: chrono::NaiveDateTime,
        code: String,
    }
    let key: Key = serde_json::from_str(raw)
        .map_err(|_| DomainError::new("invalid_schema", "source_row", "invalid source identity"))?;
    super::security_source::exchange_for_code(&key.code)?;
    Ok(RawCursor {
        time: key.time,
        code: key.code,
    })
}
fn validate_page(request: &CaptureRequest, page: &RawPage) -> Result<()> {
    request.validate()?;
    if page.rows.len() > usize::from(request.limit)
        || page.rows.iter().map(|r| r.len()).sum::<usize>() > 7 * 1024 * 1024
        || (!page.exhausted && page.rows.is_empty())
    {
        return Err(
            DomainError::new("capacity_exceeded", "page", "invalid bounded capture page").into(),
        );
    }
    let mut previous = request.after.clone();
    for raw in &page.rows {
        let current = row_cursor(raw)?;
        if raw.len() > 1024 * 1024
            || current.time.date() < request.from
            || current.time.date() >= request.to
            || previous.as_ref().is_some_and(|p| &current <= p)
        {
            return Err(DomainError::invalid(
                "page",
                "source identity outside window or non-advancing cursor",
            )
            .into());
        }
        previous = Some(current);
    }
    Ok(())
}

pub async fn persist(
    pool: &PgPool,
    request: &CaptureRequest,
    fetched: Result<RawPage>,
) -> Result<CaptureResult> {
    request.validate()?;
    let mut result = CaptureResult {
        batch_id: Uuid::new_v4(),
        capture_ids: vec![],
        accepted: 0,
        duplicate: 0,
        checkpoint: request.after.clone(),
        exhausted: false,
        status: "partial".into(),
        coverage_limitation: LIMITATION.into(),
        error_code: None,
    };
    let page = match fetched.and_then(|page| {
        validate_page(request, &page)?;
        Ok(page)
    }) {
        Ok(page) => Some(page),
        Err(error) => {
            result.status = "failed".into();
            result.error_code = Some(
                if error.retryable() {
                    "transport"
                } else {
                    match error.code() {
                        "capacity_exceeded" => "capacity_exceeded",
                        "invalid_schema" => "invalid_schema",
                        _ => "capability_missing",
                    }
                }
                .into(),
            );
            None
        }
    };
    let mut tx = pool.begin().await?;
    if let Some(page) = page {
        result.exhausted = page.exhausted;
        for (ordinal, raw) in page.rows.iter().enumerate() {
            let cursor = row_cursor(raw)?;
            let hash = raw_hash(raw.as_bytes());
            let inserted:Option<Uuid>=sqlx::query_scalar("INSERT INTO raw_market_capture(id,source,source_time,code,projection_version,raw_payload,raw_hash) VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT (source,source_time,code,projection_version,raw_hash) DO NOTHING RETURNING id")
                .bind(Uuid::new_v4()).bind(SOURCE).bind(cursor.time).bind(&cursor.code).bind(PROJECTION).bind(raw).bind(&hash).fetch_optional(&mut *tx).await?;
            let id = if let Some(id) = inserted {
                result.accepted += 1;
                id
            } else {
                result.duplicate += 1;
                let (id,original):(Uuid,String)=sqlx::query_as("SELECT id,raw_payload FROM raw_market_capture WHERE source=$1 AND source_time=$2 AND code=$3 AND projection_version=$4 AND raw_hash=$5")
                    .bind(SOURCE).bind(cursor.time).bind(&cursor.code).bind(PROJECTION).bind(&hash).fetch_one(&mut *tx).await?;
                if original != *raw {
                    return Err(DomainError::new(
                        "revision_conflict",
                        "raw_hash",
                        "raw capture hash collision",
                    )
                    .into());
                }
                id
            };
            sqlx::query("INSERT INTO raw_market_batch_member(batch_id,ordinal,capture_id) VALUES ($1,$2,$3)").bind(result.batch_id).bind(ordinal as i32).bind(id).execute(&mut *tx).await?;
            result.capture_ids.push(id);
            result.checkpoint = Some(cursor);
        }
    }
    sqlx::query("INSERT INTO raw_market_batch(id,source,window_start,window_end,cursor_before,cursor_after,exhausted,status,accepted,duplicate,error_code,coverage_limitation) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)")
        .bind(result.batch_id).bind(SOURCE).bind(request.from).bind(request.to).bind(serde_json::json!(request.after)).bind(serde_json::json!(result.checkpoint)).bind(result.exhausted).bind(&result.status).bind(result.accepted as i32).bind(result.duplicate as i32).bind(&result.error_code).bind(LIMITATION).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(result)
}
