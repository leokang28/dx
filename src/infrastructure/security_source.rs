//! Current security observations. No historical ST/suspension inference.
use crate::{
    application::{
        error::{AppError, Result},
        ingestion::{Cursor, ImportPage},
    },
    domain::{
        error::DomainError,
        policy::raw_hash,
        record::*,
        time::{TimeEvidence, VersionTimes},
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use sqlx::Row;

pub const SOURCE: &str = "security.postgres";
pub const PARSER: &str = "security-current-row-v1";
pub const COVERAGE_LIMITATION: &str = "current_security_only_history_and_suspension_unverified";

/// Current names are hints only; this read creates no historical name validity.
pub async fn current_dictionary(
    pool: &sqlx::PgPool,
) -> Result<crate::domain::news_entities::EntityDictionary> {
    use crate::domain::news_entities::{EntityDictionary, EntityName};
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let rows=sqlx::query("SELECT code,CASE WHEN octet_length(name)<=256 THEN name ELSE NULL END AS name FROM public.stock_info ORDER BY code COLLATE \"C\" LIMIT 20001").fetch_all(&mut *tx).await?;
    if rows.len() > 20000 {
        return Err(DomainError::new(
            "capacity_exceeded",
            "dictionary",
            "more than 20000 securities",
        )
        .into());
    }
    tx.commit().await?;
    let now = Utc::now();
    let observed_at =
        DateTime::from_timestamp_micros(now.timestamp_micros()).expect("representable clock");
    let mut entries = Vec::new();
    for row in rows {
        let code: String = row.try_get("code")?;
        // stock_info can contain other instrument classes; only supported equity identities qualify.
        if exchange_for_code(&code).is_err() {
            continue;
        }
        let name: Option<String> = row.try_get("name")?;
        let name = name.filter(|n| n.chars().count() >= 2).ok_or_else(|| {
            DomainError::invalid("dictionary.name", "missing or oversized equity name")
        })?;
        entries.push(EntityName {
            security_id: code,
            names: vec![name],
            known_at: observed_at,
            valid_from: None,
            valid_to: None,
            historical_verified: false,
            evidence: "current stock_info code/name; historical validity unavailable".into(),
        });
    }
    let dictionary = EntityDictionary {
        version: format!("stock-info-current-{}", observed_at.timestamp_micros()),
        observed_at,
        entries,
    };
    dictionary.validate()?;
    Ok(dictionary)
}

#[derive(Clone)]
pub struct SecurityPage {
    pub limit: u16,
    pub after: Option<Cursor>,
    pub capture_day: NaiveDate,
}
impl SecurityPage {
    pub fn validate(&self) -> Result<()> {
        if !(1..=32).contains(&self.limit) {
            return Err(DomainError::invalid("limit", "limit 1..32 required").into());
        }
        if let Some(cursor) = &self.after {
            if cursor.sequence != 0 {
                return Err(DomainError::invalid("cursor", "invalid security cursor").into());
            }
            exchange_for_code(&cursor.key)?;
        }
        Ok(())
    }
    pub fn empty_page(&self) -> ImportPage {
        let start = self
            .capture_day
            .and_hms_opt(0, 0, 0)
            .expect("valid midnight")
            .and_utc();
        ImportPage {
            coverage_limitation: Some(COVERAGE_LIMITATION.into()),
            observed_at: None,
            collection_error: None,
            source: SOURCE.into(),
            cursor: self.after.clone(),
            next_cursor: None,
            exhausted: true,
            coverage_start: start,
            coverage_end: start + chrono::Duration::days(1),
            records: vec![],
        }
    }
}

pub async fn resume(
    store: &super::facts::PgStore,
    batch: uuid::Uuid,
    request: &mut SecurityPage,
) -> Result<()> {
    let row =
        sqlx::query("SELECT source,coverage_start,cursor_after FROM ingestion_batch WHERE id=$1")
            .bind(batch)
            .fetch_optional(&store.pool)
            .await?
            .ok_or(AppError::NotFound)?;
    if row.try_get::<String, _>("source")? != SOURCE {
        return Err(DomainError::new(
            "context_conflict",
            "after_batch",
            "batch belongs to another source",
        )
        .into());
    }
    request.capture_day = row
        .try_get::<DateTime<Utc>, _>("coverage_start")?
        .date_naive();
    request.after = serde_json::from_value(row.try_get("cursor_after")?).map_err(|_| {
        DomainError::new(
            "invariant_violation",
            "cursor",
            "invalid stored source cursor",
        )
    })?;
    request.validate()
}

pub async fn fetch_page(pool: &sqlx::PgPool, request: &SecurityPage) -> Result<ImportPage> {
    request.validate()?;
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let observed_at: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *tx)
        .await?;
    let rows = sqlx::query("SELECT CASE WHEN octet_length(row_to_json(s)::text)<=1048576 THEN row_to_json(s)::text ELSE NULL END AS raw FROM (SELECT code,name,symbol,exchange,type,industry,status,list_date,delist_date,updated_at FROM public.stock_info WHERE ($1::text IS NULL OR code COLLATE \"C\" > $1 COLLATE \"C\") ORDER BY code COLLATE \"C\" LIMIT $2) s")
        .bind(request.after.as_ref().map(|c| &c.key)).bind(i32::from(request.limit)+1).fetch_all(&mut *tx).await?;
    let mut page = request.empty_page();
    page.exhausted = rows.len() <= usize::from(request.limit);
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
        let normalized = normalize_current(&raw, observed_at)?;
        let key = normalized.logical_fact_id.clone();
        let record = serde_json::to_value(normalized).map_err(|_| {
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
        page.next_cursor = Some(Cursor { sequence: 0, key });
    }
    tx.commit().await?;
    page.validate_bounds()?;
    page.validate_cursor()?;
    Ok(page)
}

pub use crate::domain::source_read::exchange_for_code;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceSecurity {
    code: String,
    #[serde(rename = "name")]
    _name: Option<String>,
    #[serde(rename = "symbol")]
    _symbol: Option<String>,
    exchange: Option<String>,
    #[serde(rename = "type")]
    security_type: Option<String>,
    #[serde(rename = "industry")]
    _industry: Option<String>,
    status: Option<String>,
    #[serde(rename = "list_date")]
    _list_date: Option<NaiveDate>,
    #[serde(rename = "delist_date")]
    _delist_date: Option<NaiveDate>,
    updated_at: Option<DateTime<Utc>>,
}

pub fn normalize_current(
    raw: &str,
    observed_at: DateTime<Utc>,
) -> crate::domain::error::Result<NormalizedRecord> {
    let row: SourceSecurity = serde_json::from_str(raw)
        .map_err(|_| DomainError::invalid("source_row", "invalid security row schema"))?;
    let exchange = exchange_for_code(&row.code)?;
    if row.exchange.as_deref() != row.code.split_once('.').map(|(_, suffix)| suffix)
        || row.security_type.as_deref() != Some("Stock")
    {
        return Err(DomainError::new(
            "capability_missing",
            "security_identity",
            "unsupported type or conflicting exchange",
        ));
    }
    let listed = match row.status.as_deref() {
        Some("在市" | "ST" | "*ST" | "退市整理") => Some(true),
        _ => None,
    };
    let st = match row.status.as_deref() {
        Some("ST" | "*ST") => Some(true),
        _ => None,
    };
    Ok(NormalizedRecord {
        validity_from_capture: true,
        schema_version: "normalized-0.1".into(),
        source: SOURCE.into(),
        logical_fact_id: row.code.clone(),
        source_revision_key: raw_hash(raw.as_bytes()),
        source_order: None,
        source_order_evidence: None,
        parser_version: PARSER.into(),
        operation: Operation::Upsert,
        retraction_reason: None,
        times: VersionTimes {
            version_published_at: match row.updated_at {
                Some(at) => TimeEvidence::Unverified {
                    at,
                    reason: "current table update is not verified status publication".into(),
                },
                None => TimeEvidence::Missing {
                    reason: "status publication absent".into(),
                },
            },
            version_first_seen_at: TimeEvidence::Missing {
                reason: "no per-version source first observation".into(),
            },
            ingested_at: observed_at,
        },
        raw_payload: RawPayload {
            media_type: "application/json".into(),
            text: raw.into(),
        },
        provenance_kind: Provenance::Source,
        fact: Payload::Security(Security {
            security_id: row.code.clone(),
            code: row.code,
            exchange: exchange.into(),
            security_type: "stock".into(),
            board: None,
            listed,
            st,
            suspended: None,
            regime_reference: None,
            validity: Validity {
                valid_from: observed_at,
                valid_to: None,
            },
        }),
    })
}
