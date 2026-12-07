//! Regular auction sessions for the user-confirmed daily market scope.
use crate::domain::{
    error::{DomainError, Result},
    policy::raw_hash,
    record::*,
    time::{TimeEvidence, VersionTimes},
};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde::Deserialize;

pub const SOURCE: &str = "calendar.postgres";
pub const PARSER: &str = "calendar-regular-row-v1";
pub const SESSION_CONTRACT: &str = "user-confirmed-regular-auction-v1:2026-11-18";
pub const LIMITATION: &str = "regular_calendar_publication_and_exception_history_unverified";

pub struct CalendarWindow {
    pub from: NaiveDate,
    pub to: NaiveDate,
}
impl CalendarWindow {
    pub fn validate(&self) -> Result<()> {
        if self.from >= self.to || (self.to - self.from).num_days() > 7 {
            return Err(DomainError::invalid(
                "window",
                "nonempty local date window <=7 days required",
            ));
        }
        validate_date(self.from)?;
        validate_date(
            self.to
                .pred_opt()
                .ok_or_else(|| DomainError::invalid("to", "invalid end date"))?,
        )
    }
    pub fn empty_page(&self) -> crate::application::ingestion::ImportPage {
        let midnight = |day: NaiveDate| {
            chrono_tz::Asia::Shanghai
                .from_local_datetime(&day.and_hms_opt(0, 0, 0).expect("midnight"))
                .single()
                .expect("validated modern Shanghai date")
                .with_timezone(&Utc)
        };
        crate::application::ingestion::ImportPage {
            coverage_limitation: Some(LIMITATION.into()),
            observed_at: None,
            collection_error: None,
            source: SOURCE.into(),
            cursor: None,
            next_cursor: None,
            exhausted: true,
            coverage_start: midnight(self.from),
            coverage_end: midnight(self.to),
            records: vec![],
        }
    }
}

pub async fn fetch_page(
    pool: &sqlx::PgPool,
    window: &CalendarWindow,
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
    let rows=sqlx::query("SELECT row_to_json(d)::text AS raw FROM (SELECT days,tradingdays,updated_at FROM public.tradingdays WHERE days >= $1 AND days < $2 ORDER BY days LIMIT 8) d").bind(window.from).bind(window.to).fetch_all(&mut *tx).await?;
    if rows.len() as i64 != (window.to - window.from).num_days() {
        return Err(DomainError::new(
            "capability_missing",
            "calendar_coverage",
            "source must explicitly cover every requested date, including closed days",
        )
        .into());
    }
    let mut page = window.empty_page();
    for (ordinal, row) in rows.iter().enumerate() {
        let raw: String = row.try_get("raw")?;
        let day: SourceDay = serde_json::from_str(&raw)
            .map_err(|_| DomainError::invalid("source_row", "invalid tradingdays schema"))?;
        if day.days != window.from + chrono::Duration::days(ordinal as i64) {
            return Err(DomainError::invalid(
                "calendar_coverage",
                "source dates contain gaps or duplicates",
            )
            .into());
        }
        for exchange in ["SSE", "SZSE", "BSE"] {
            page.records.push(
                serde_json::to_value(normalize_day(&raw, exchange, observed_at)?).map_err(
                    |_| DomainError::invalid("source_row", "calendar serialization failed"),
                )?,
            );
        }
    }
    tx.commit().await?;
    page.validate_bounds()?;
    Ok(page)
}

// Support multi-year A-share regular-session history (2020-01-01 through 2035-12-31).
fn validate_date(date: NaiveDate) -> Result<()> {
    if date < NaiveDate::from_ymd_opt(2020, 1, 1).expect("rule date")
        || date > NaiveDate::from_ymd_opt(2035, 12, 31).expect("source coverage")
    {
        return Err(DomainError::new(
            "capability_missing",
            "session_date",
            "supported regular-session range is 2020-01-01 through 2035-12-31",
        ));
    }
    Ok(())
}
fn rule_reference(exchange: &str) -> Result<&'static str> {
    match exchange {
        "SSE" => Ok(
            "https://www.sse.com.cn/lawandrules/sselawsrules2025/stocks/exchange/c/c_20260424_10816482.shtml#2.4.2",
        ),
        "SZSE" => Ok(
            "https://docs.static.szse.cn/www/lawrules/rule/trade/current/W020260424690713155663.pdf#page=6",
        ),
        "BSE" => Ok("https://www.bse.cn/jygl_list/200028217.html#2.3.2"),
        _ => Err(DomainError::invalid(
            "exchange",
            "expected SSE, SZSE or BSE",
        )),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceDay {
    days: NaiveDate,
    tradingdays: Option<NaiveDate>,
    updated_at: Option<DateTime<Utc>>,
}

pub fn normalize_day(
    raw: &str,
    exchange: &str,
    observed_at: DateTime<Utc>,
) -> Result<NormalizedRecord> {
    let row: SourceDay = serde_json::from_str(raw)
        .map_err(|_| DomainError::invalid("source_row", "invalid tradingdays schema"))?;
    validate_date(row.days)?;
    let rule = rule_reference(exchange)?;
    if row.tradingdays.is_some_and(|date| date != row.days) {
        return Err(DomainError::invalid(
            "tradingdays",
            "expected same date or null; cannot infer another trading date",
        ));
    }
    let sessions = if row.tradingdays.is_some() {
        regular_sessions(row.days, exchange)?
    } else {
        vec![]
    };
    let evidence=serde_json::json!({"source_row":raw,"session_contract":SESSION_CONTRACT,"rule_reference":rule,"rule_version":"2026-07-06","exchange":exchange,"scope":"regular_auction_only","shared_calendar":"user-confirmed-SSE-SZSE-BSE"}).to_string();
    let record = NormalizedRecord {
        validity_from_capture: false,
        schema_version: "normalized-0.1".into(),
        source: SOURCE.into(),
        logical_fact_id: format!("{exchange}:{}", row.days),
        source_revision_key: raw_hash(evidence.as_bytes()),
        source_order: None,
        source_order_evidence: None,
        parser_version: PARSER.into(),
        operation: Operation::Upsert,
        retraction_reason: None,
        times: VersionTimes {
            version_published_at: match row.updated_at {
                Some(at) => TimeEvidence::Unverified {
                    at,
                    reason: "table update does not prove calendar announcement time".into(),
                },
                None => TimeEvidence::Missing {
                    reason: "calendar announcement time absent".into(),
                },
            },
            version_first_seen_at: TimeEvidence::Missing {
                reason: "calendar source first observation absent".into(),
            },
            ingested_at: observed_at,
        },
        raw_payload: RawPayload {
            media_type: "application/json".into(),
            text: evidence,
        },
        provenance_kind: Provenance::Source,
        fact: Payload::Calendar(Calendar {
            exchange: exchange.into(),
            session_date: row.days,
            timezone: "Asia/Shanghai".into(),
            is_open: row.tradingdays.is_some(),
            sessions,
        }),
    };
    record.validate()?;
    Ok(record)
}

/// Defines bounds only; whether this date is open must come from tradingdays.
pub(super) fn regular_sessions(date: NaiveDate, exchange: &str) -> Result<Vec<Session>> {
    validate_date(date)?;
    rule_reference(exchange)?;
    [
        (9, 15, 9, 25),
        (9, 30, 11, 30),
        (13, 0, 14, 57),
        (14, 57, 15, 0),
    ]
    .into_iter()
    .map(|(sh, sm, eh, em)| {
        let at = |h, m| {
            chrono_tz::Asia::Shanghai
                .from_local_datetime(&date.and_hms_opt(h, m, 0).expect("fixed session clock"))
                .single()
                .map(|v| v.with_timezone(&Utc))
                .ok_or_else(|| DomainError::invalid("session", "ambiguous local session time"))
        };
        Ok(Session {
            start: at(sh, sm)?,
            end: at(eh, em)?,
        })
    })
    .collect()
}

/// Freeze the complete natural-date calendar surrounding the required prices.
/// The SQL is bounded even when the requested calendar coverage is unavailable.
pub async fn market_calendar(
    pool: &sqlx::PgPool,
    date: NaiveDate,
    prices: usize,
) -> crate::application::error::Result<crate::domain::market_rules::CalendarSnapshot> {
    use crate::domain::{market_rules::CalendarSnapshot, policy::content_hash};
    use sqlx::Row;
    if !(4..=261).contains(&prices) {
        return Err(
            DomainError::invalid("prices", "expected 4..261 calendar trading dates").into(),
        );
    }
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let rows=sqlx::query("SELECT days,tradingdays FROM public.tradingdays WHERE days<=$1 AND days>$1::date-400 ORDER BY days DESC LIMIT 401").bind(date).fetch_all(&mut *tx).await?;
    let mut all = std::collections::BTreeMap::new();
    for row in rows {
        let day: NaiveDate = row.try_get("days")?;
        let trading: Option<NaiveDate> = row.try_get("tradingdays")?;
        if trading.is_some_and(|d| d != day) || all.insert(day, trading.is_some()).is_some() {
            return Err(DomainError::invalid("calendar", "invalid shared trading date").into());
        }
    }
    tx.commit().await?;
    let now = Utc::now();
    let observed_at = DateTime::from_timestamp_micros(now.timestamp_micros()).unwrap();
    if all.get(&date) != Some(&true) {
        return Err(
            DomainError::invalid("date", "requested session is not a known open day").into(),
        );
    }
    let from = all
        .iter()
        .rev()
        .filter(|(_, open)| **open)
        .nth(prices - 1)
        .map(|(d, _)| *d)
        .ok_or_else(|| {
            DomainError::new(
                "insufficient_history",
                "calendar",
                "source calendar does not contain the required trading dates",
            )
        })?;
    let days = all
        .into_iter()
        .filter(|(d, _)| *d >= from)
        .collect::<std::collections::BTreeMap<_, _>>();
    let snapshot = CalendarSnapshot {
        version: format!("shared-calendar-{}", observed_at.timestamp_micros()),
        source: "market.postgres.tradingdays".into(),
        observed_at,
        from,
        to: date
            .succ_opt()
            .ok_or_else(|| DomainError::invalid("date", "date overflow"))?,
        source_content_hash: content_hash(&days)?,
        days,
    };
    snapshot.validate()?;
    Ok(snapshot)
}
