//! Read-only PostgreSQL query paths for daily briefs, rotation matrix, signal scorecard,
//! macro history, execution anchors, and 60-day recognition profiles.
mod brief_detail;
mod rotation;
mod rotation_legacy;
mod scorecard;
mod scorecard_bars;

#[cfg(test)]
pub(super) use rotation::compute_rotation_churn_metrics;

use super::{DailyBriefListItem, connect_readonly_pool};
use crate::{
    application::error::{AppError, Result},
    infrastructure::{
        ports::CapabilityId,
        source_database::{market_options_with_escape, resolve_source_env_file},
        store::PgStore,
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{PgPool, Row};

/// Maximum number of trading-day briefs returned by `GET /api/v2/daily-brief/list`
/// (covers ~10 years of A-share sessions, including full 2020-02+ backfilled archive).
pub const MAX_DAILY_BRIEF_LIST_LIMIT: usize = 2500;
/// Maximum rolling trading-day window evaluated by `GET /api/v2/daily-brief/scorecard`.
pub const MAX_SCORECARD_WINDOW_DAYS: usize = 2500;
/// Default full-history window pre-warmed at startup so Tab 5 & all sub-windows hit RAM.
pub const DEFAULT_FULL_SCORECARD_DAYS: usize = 2500;

/// Lightweight inline regime classification from `daily_brief.sentiment_summary` scalars
/// (zero TOAST decompression) for Tab 5 Scorecard regime slicing (RFC-0012 §2.3).
pub(super) fn classify_inline_session_regime(
    sentiment_stage: Option<&str>,
    broken_board_rate: Option<f64>,
    prev_lu_close: Option<f64>,
) -> &'static str {
    let stage = sentiment_stage.unwrap_or("");
    if stage.contains("冰点")
        || stage.contains("退潮")
        || broken_board_rate.is_some_and(|b| b >= 0.45)
        || prev_lu_close.is_some_and(|r| r <= -0.025)
    {
        "defense"
    } else if stage.contains("主升")
        || stage.contains("活跃")
        || stage.contains("破局")
        || stage.contains("强修复")
        || prev_lu_close.is_some_and(|r| r >= 0.025)
    {
        "attack"
    } else {
        "thermometer"
    }
}

/// Fast scalar cache-key probe for `/api/v2/daily-brief/latest` (zero TOAST decompression).
#[derive(Clone, Debug)]
pub struct DailyBriefCacheProbe {
    pub report_date: NaiveDate,
    pub market_session_date: NaiveDate,
    pub content_hash: String,
    pub prev_content_hash: Option<String>,
    pub max_ingested: Option<DateTime<Utc>>,
}

impl PgStore {
    pub fn has_market_source_configured(&self) -> bool {
        self.market_read_client.is_some() || resolve_source_env_file().is_some()
    }

    /// Lazily-initialized shared read-only pool to upstream `ifind_db` (always
    /// `default_transaction_read_only=on`), reused across all web API paths to eliminate
    /// per-request TLS handshakes and prevent single-connection fake parallelism.
    pub(crate) async fn get_market_readonly_pool(&self) -> Option<PgPool> {
        let mut guard = self.market_readonly_pool.lock().await;
        if let Some(p) = guard.as_ref()
            && !p.is_closed()
        {
            return Some(p.clone());
        }
        let env_file = resolve_source_env_file()?;
        let decode_dollar = self
            .deploy_config()
            .binding(CapabilityId::MarketDaily)
            .legacy_dollar_escape;
        let opts = market_options_with_escape(&env_file, decode_dollar).ok()?;
        let pool = connect_readonly_pool(opts, 8, "SET statement_timeout='25s'")
            .await
            .ok()?;
        *guard = Some(pool.clone());
        Some(pool)
    }

    /// Pure scalar cache-key probe for a requested or latest trading-day brief (~1-2ms, zero TOAST).
    pub async fn probe_daily_brief_cache_key(
        &self,
        date: Option<NaiveDate>,
    ) -> Result<DailyBriefCacheProbe> {
        let row = sqlx::query(
            "WITH cur AS (
                SELECT report_date, market_session_date, content_hash
                FROM daily_brief
                WHERE is_trading_day = true AND ($1::date IS NULL OR report_date = $1)
                ORDER BY report_date DESC, ingested_at DESC
                LIMIT 1
             ),
             prev AS (
                SELECT b.content_hash
                FROM daily_brief b, cur
                WHERE b.is_trading_day = true AND b.report_date < cur.report_date
                ORDER BY b.report_date DESC, b.ingested_at DESC
                LIMIT 1
             ),
             prior_meta AS (
                SELECT max(b.ingested_at) AS max_ingested
                FROM daily_brief b, cur
                WHERE b.is_trading_day = true AND b.market_session_date <= cur.market_session_date
             )
             SELECT cur.report_date,
                    cur.market_session_date,
                    cur.content_hash,
                    (SELECT content_hash FROM prev) AS prev_content_hash,
                    (SELECT max_ingested FROM prior_meta) AS max_ingested
             FROM cur",
        )
        .bind(date)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;

        Ok(DailyBriefCacheProbe {
            report_date: row.try_get("report_date")?,
            market_session_date: row.try_get("market_session_date")?,
            content_hash: row.try_get("content_hash")?,
            prev_content_hash: row.try_get("prev_content_hash")?,
            max_ingested: row.try_get("max_ingested")?,
        })
    }
    pub async fn list_daily_briefs(&self, limit: usize) -> Result<Vec<DailyBriefListItem>> {
        let cap = limit.clamp(1, MAX_DAILY_BRIEF_LIST_LIMIT) as i64;
        // Pure scalar scan on `daily_brief` — ZERO JSONB / TOAST decompression (< 2ms)!
        // Strictly returns real trading-day briefs (`is_trading_day = true`), hiding historical
        // weekend / pre-close placeholder rows while preserving append-only table immutability.
        let rows = sqlx::query(
            "SELECT DISTINCT ON (report_date)
                    report_date,
                    market_session_date,
                    is_trading_day,
                    as_of_shanghai,
                    up_count,
                    down_count,
                    limit_up_approx_count,
                    total_amount_billion_cny,
                    top_concept,
                    evening_news_total,
                    ingested_at
             FROM daily_brief
             WHERE is_trading_day = true
             ORDER BY report_date DESC, ingested_at DESC
             LIMIT $1",
        )
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(DailyBriefListItem {
                report_date: row.try_get("report_date")?,
                market_session_date: row.try_get("market_session_date")?,
                is_trading_day: row.try_get("is_trading_day")?,
                as_of_shanghai: row.try_get("as_of_shanghai")?,
                up_count: row.try_get::<i32, _>("up_count")?.max(0) as usize,
                down_count: row.try_get::<i32, _>("down_count")?.max(0) as usize,
                limit_up_approx_count: row.try_get::<i32, _>("limit_up_approx_count")?.max(0)
                    as usize,
                total_amount_billion_cny: row.try_get("total_amount_billion_cny")?,
                top_concept: row.try_get("top_concept")?,
                evening_news_total: row.try_get::<i32, _>("evening_news_total")?.max(0) as usize,
                generated_at: row.try_get("ingested_at")?,
            });
        }
        Ok(out)
    }
}
