//! Read-only PostgreSQL query paths for daily briefs, rotation matrix, signal scorecard,
//! macro history, execution anchors, and 60-day recognition profiles.
use super::{
    DailyBriefListItem, MainlineRotationResponse, RotationBoardRow, RotationDayCell,
    RotationDayPulse, RotationLeaderChip, connect_readonly_pool,
};
use crate::{
    application::error::{AppError, Result},
    domain::{
        daily_brief::{
            DailyLinkageBrief, MacroHistorySample, compute_brief_hash, decode_stored_brief_json,
            render_daily_brief_markdown,
        },
        error::DomainError,
        scorecard::{
            ScorecardBar, ScorecardDaySummary, ScorecardRegimeFilter, SignalScorecardResponse,
            collect_scorecard_bar_keys, compute_signal_scorecard_from_days_with_regime,
            extract_scorecard_day_summary,
        },
    },
    infrastructure::{
        cache::CachedHttpBody,
        ports::CapabilityId,
        source_database::{market_options_with_escape, resolve_source_env_file},
        store::{CachedScorecardDay, LegacyRotationBoardExtra, LegacyRotationExtras, PgStore},
    },
};
use axum::body::Bytes;
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::Deserialize;
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use uuid::Uuid;

/// Maximum number of trading-day briefs returned by `GET /api/v2/daily-brief/list`
/// (covers ~10 years of A-share sessions, including full 2020-02+ backfilled archive).
pub const MAX_DAILY_BRIEF_LIST_LIMIT: usize = 2500;
/// Maximum rolling trading-day window evaluated by `GET /api/v2/daily-brief/scorecard`.
pub const MAX_SCORECARD_WINDOW_DAYS: usize = 2500;
/// Default full-history window pre-warmed at startup so Tab 5 & all sub-windows hit RAM.
pub const DEFAULT_FULL_SCORECARD_DAYS: usize = 2500;

/// Lightweight inline regime classification from `daily_brief.sentiment_summary` scalars
/// (zero TOAST decompression) for Tab 5 Scorecard regime slicing (RFC-0012 §2.3).
fn classify_inline_session_regime(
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

    /// Build a compact multi-day Mainline Rotation matrix across recent sealed trading sessions.
    /// Deduplicates strictly by `market_session_date` (`is_trading_day = true`) so weekend/holiday
    /// briefs never double-count Friday or corrupt `one_day_trip_rate`.
    pub async fn get_mainline_rotation(&self, days: usize) -> Result<MainlineRotationResponse> {
        self.get_mainline_rotation_as_of(days, None).await
    }

    /// Load and permanently cache compact fallback extras (`limit_down_count` + ~25 board stats)
    /// for immutable legacy `daily_brief` rows (`daily_brief_append_only` guarantees immutability).
    async fn ensure_legacy_rotation_extras(&self, missing_ids: &[Uuid]) -> Result<()> {
        if missing_ids.is_empty() {
            return Ok(());
        }
        #[derive(Deserialize)]
        struct RawFallbackBoardExtra {
            board_code: String,
            #[serde(default)]
            broken_limit_up_count: Option<usize>,
            #[serde(default)]
            broken_board_rate: Option<f64>,
            #[serde(default)]
            max_streak: Option<usize>,
            #[serde(default)]
            up_count: Option<usize>,
            #[serde(default)]
            traded_members: Option<usize>,
        }

        // Fetch in bounded chunks of 30 rows to keep Postgres TOAST memory smooth.
        for chunk in missing_ids.chunks(30) {
            let rows = sqlx::query(
                "SELECT d.id,
                        (d.brief_json->'market_pulse'->>'limit_down_approx_count')::int AS limit_down_count,
                        (
                            SELECT jsonb_agg(jsonb_build_object(
                                'board_code', e->>'board_code',
                                'broken_limit_up_count', (e->'trap'->>'broken_limit_up_count')::int,
                                'broken_board_rate', (e->'trap'->>'broken_board_rate')::float8,
                                'max_streak', (e->'trap'->>'max_streak_in_board')::int,
                                'up_count', (e->>'up_count')::int,
                                'traded_members', (e->>'traded_members')::int
                            ))
                            FROM jsonb_array_elements(d.brief_json->'top_hot_concepts') e
                        ) AS fallback_board_extras
                 FROM daily_brief d
                 WHERE d.id = ANY($1)",
            )
            .bind(chunk)
            .fetch_all(&self.pool)
            .await?;

            let mut parsed_batch = Vec::with_capacity(rows.len());
            for row in rows {
                let id: Uuid = row.try_get("id")?;
                let limit_down_count = row
                    .try_get::<Option<i32>, _>("limit_down_count")?
                    .map(|v| v.max(0) as usize);
                let boards: HashMap<String, LegacyRotationBoardExtra> = row
                    .try_get::<Option<serde_json::Value>, _>("fallback_board_extras")?
                    .and_then(|v| serde_json::from_value::<Vec<RawFallbackBoardExtra>>(v).ok())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|e| {
                        (
                            e.board_code,
                            LegacyRotationBoardExtra {
                                broken_limit_up_count: e.broken_limit_up_count,
                                broken_board_rate: e.broken_board_rate,
                                max_streak: e.max_streak,
                                up_count: e.up_count,
                                traded_members: e.traded_members,
                            },
                        )
                    })
                    .collect();
                parsed_batch.push((
                    id,
                    LegacyRotationExtras {
                        limit_down_count,
                        boards,
                    },
                ));
            }
            for (id, extras) in parsed_batch {
                self.legacy_rot_meta_cache.insert(id, extras);
            }
        }
        Ok(())
    }

    /// Background startup helper: pre-populate `legacy_rot_meta_cache` for the most recent `days`
    /// immutable legacy rows so even cold `rotation?days=60` queries finish in ~4ms.
    pub async fn warm_legacy_rotation_meta(&self, days: usize) -> Result<usize> {
        let cap = days.clamp(5, 250) as i64;
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "WITH top_ids AS (
                SELECT DISTINCT ON (market_session_date) id, market_session_date
                FROM daily_brief
                WHERE is_trading_day = true
                ORDER BY market_session_date DESC, ingested_at DESC
                LIMIT $1
             )
             SELECT d.id
             FROM top_ids t
             JOIN daily_brief d ON d.id = t.id
             WHERE NOT (
                 (d.sentiment_summary ? 'limit_down_count')
                 AND (
                     jsonb_array_length(d.rotation_summary) = 0
                     OR (d.rotation_summary->0 ? 'broken_limit_up_count')
                 )
             )",
        )
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;
        let missing: Vec<Uuid> = ids
            .into_iter()
            .filter(|id| self.legacy_rot_meta_cache.get(id).is_none())
            .collect();
        let count = missing.len();
        self.ensure_legacy_rotation_extras(&missing).await?;
        Ok(count)
    }

    /// Cached & pre-compressed HTTP payload for `/api/v2/daily-brief/rotation`.
    pub async fn get_mainline_rotation_cached_body(
        &self,
        days: usize,
        end_date: Option<NaiveDate>,
    ) -> Result<CachedHttpBody> {
        let cap = days.clamp(5, 120);
        let latest_ingested: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT max(ingested_at)
             FROM daily_brief
             WHERE is_trading_day = true
               AND ($1::date IS NULL OR market_session_date <= $1)",
        )
        .bind(end_date)
        .fetch_one(&self.pool)
        .await?;
        let cache_key = (cap, end_date, latest_ingested);
        if let Some(hit) = self.rotation_body_cache.get(&cache_key) {
            return Ok(hit);
        }
        let flight_key = format!("rot-body:{cap}:{end_date:?}:{latest_ingested:?}");
        let _flight = self.singleflight.lock(&flight_key).await;
        if let Some(hit) = self.rotation_body_cache.get(&cache_key) {
            return Ok(hit);
        }
        let resp = self.get_mainline_rotation_as_of(cap, end_date).await?;
        let body = tokio::task::spawn_blocking(move || {
            let plain = Bytes::from(serde_json::to_vec(&resp).unwrap_or_default());
            CachedHttpBody::from_bytes(plain)
        })
        .await
        .map_err(|_| DomainError::new("internal", "rotation", "rotation encode task failed"))?;
        self.rotation_body_cache.insert(cache_key, body.clone());
        Ok(body)
    }

    /// Point-in-time mainline rotation & multi-day timeline ending at `end_date` (or latest session).
    /// Uses a 2-phase inline scan + immutable `legacy_rot_meta_cache` + true-LRU caching keyed on
    /// `(days, end_date, max_ingested_at)` so queries run in ~4ms cold / <1ms warm.
    pub async fn get_mainline_rotation_as_of(
        &self,
        days: usize,
        end_date: Option<NaiveDate>,
    ) -> Result<MainlineRotationResponse> {
        let cap = days.clamp(5, 120) as i64;
        let latest_ingested: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT max(ingested_at)
             FROM daily_brief
             WHERE is_trading_day = true
               AND ($1::date IS NULL OR market_session_date <= $1)",
        )
        .bind(end_date)
        .fetch_one(&self.pool)
        .await?;

        let cache_key = (cap as usize, end_date, latest_ingested);
        if let Some(cached) = self.rotation_cache.get(&cache_key) {
            return Ok(cached);
        }
        let flight_key = format!("rot:{cap}:{end_date:?}:{latest_ingested:?}");
        let _flight = self.singleflight.lock(&flight_key).await;
        if let Some(cached) = self.rotation_cache.get(&cache_key) {
            return Ok(cached);
        }

        // Phase 1: Pure inline query — NEVER touches `brief_json` TOAST (~4ms for 60 days!).
        let rows = sqlx::query(
            "WITH top_ids AS (
                SELECT DISTINCT ON (market_session_date) id, market_session_date
                FROM daily_brief
                WHERE is_trading_day = true
                  AND ($2::date IS NULL OR market_session_date <= $2)
                ORDER BY market_session_date DESC, ingested_at DESC
                LIMIT $1
             )
             SELECT d.id,
                    d.market_session_date AS report_date,
                    d.up_count,
                    d.down_count,
                    d.limit_up_approx_count AS limit_up_count,
                    (d.sentiment_summary->>'limit_down_count')::int AS inline_limit_down,
                    d.equal_weight_mean_ret AS eq_ret,
                    d.total_amount_billion_cny AS total_amt,
                    d.top_concept,
                    d.rotation_summary AS compact_hots,
                    (d.sentiment_summary - 'scorecard') AS sentiment_summary,
                    (
                        (d.sentiment_summary ? 'limit_down_count')
                        AND (
                            jsonb_array_length(d.rotation_summary) = 0
                            OR (d.rotation_summary->0 ? 'broken_limit_up_count')
                        )
                    ) AS has_inline_extras
             FROM top_ids t
             JOIN daily_brief d ON d.id = t.id
             ORDER BY d.market_session_date ASC",
        )
        .bind(cap)
        .bind(end_date)
        .fetch_all(&self.pool)
        .await?;

        // Phase 2: Populate immutable legacy extras ONLY for row IDs not already cached in RAM.
        let missing_ids: Vec<Uuid> = {
            let mut miss = Vec::new();
            for row in &rows {
                let has_inline: bool = row.try_get("has_inline_extras")?;
                if !has_inline {
                    let id: Uuid = row.try_get("id")?;
                    if self.legacy_rot_meta_cache.get(&id).is_none() {
                        miss.push(id);
                    }
                }
            }
            miss
        };
        if !missing_ids.is_empty() {
            self.ensure_legacy_rotation_extras(&missing_ids).await?;
        }

        #[derive(Deserialize)]
        struct RawCompactBoard {
            board_code: String,
            board_name: String,
            rank: usize,
            heat_score: f64,
            weighted_excess_ret: Option<f64>,
            board_ret: Option<f64>,
            amount_billion_cny: f64,
            amount_ratio_20d: Option<f64>,
            limit_up_count: usize,
            #[serde(default)]
            broken_limit_up_count: Option<usize>,
            #[serde(default)]
            broken_board_rate: Option<f64>,
            #[serde(default)]
            max_streak: Option<usize>,
            #[serde(default)]
            up_count: Option<usize>,
            #[serde(default)]
            traded_members: Option<usize>,
            news_count: usize,
            top3_ret_5d: Option<f64>,
            #[serde(default)]
            trap_verdict: Option<String>,
            #[serde(default)]
            trap_label: Option<String>,
            #[serde(default)]
            leaders: Vec<RotationLeaderChip>,
        }

        #[derive(Deserialize, Default)]
        struct RawSentimentSummary {
            max_limit_up_streak: Option<usize>,
            broken_limit_up_count: Option<usize>,
            broken_board_rate: Option<f64>,
            big_loss_count: Option<usize>,
            prev_limit_up_open_premium: Option<f64>,
            prev_limit_up_close_ret: Option<f64>,
            prev_continuous_close_ret: Option<f64>,
            first_to_second_rate: Option<f64>,
            top30_amount_avg_ret: Option<f64>,
            sentiment_stage: Option<String>,
            inflection_node: Option<String>,
            style_regime: Option<String>,
        }

        let n_days = rows.len();
        let mut dates = Vec::with_capacity(n_days);
        let mut board_map: HashMap<String, (String, Vec<Option<RotationDayCell>>)> = HashMap::new();
        let legacy_snap: HashMap<Uuid, LegacyRotationExtras> = {
            let mut mp = HashMap::new();
            for row in &rows {
                if let Ok(id) = row.try_get::<Uuid, _>("id")
                    && let Some(ex) = self.legacy_rot_meta_cache.get(&id)
                {
                    mp.insert(id, ex);
                }
            }
            mp
        };

        for (day_idx, row) in rows.into_iter().enumerate() {
            let id: Uuid = row.try_get("id")?;
            let date: NaiveDate = row.try_get("report_date")?;
            let sent_val: serde_json::Value = row.try_get("sentiment_summary")?;
            let sent: RawSentimentSummary = serde_json::from_value(sent_val).unwrap_or_default();
            let legacy_ex = legacy_snap.get(&id);
            let limit_down_count = row
                .try_get::<Option<i32>, _>("inline_limit_down")?
                .map(|v| v.max(0) as usize)
                .or_else(|| legacy_ex.and_then(|ex| ex.limit_down_count));
            dates.push(RotationDayPulse {
                date,
                up_count: row.try_get::<i32, _>("up_count")?.max(0) as usize,
                down_count: row.try_get::<i32, _>("down_count")?.max(0) as usize,
                limit_up_count: row.try_get::<i32, _>("limit_up_count")?.max(0) as usize,
                limit_down_count,
                equal_weight_ret: row.try_get("eq_ret")?,
                total_amount_billion_cny: row.try_get("total_amt")?,
                top_concept: row.try_get("top_concept")?,
                max_limit_up_streak: sent.max_limit_up_streak,
                broken_limit_up_count: sent.broken_limit_up_count,
                broken_board_rate: sent.broken_board_rate,
                big_loss_count: sent.big_loss_count,
                prev_limit_up_open_premium: sent.prev_limit_up_open_premium,
                prev_limit_up_close_ret: sent.prev_limit_up_close_ret,
                prev_continuous_close_ret: sent.prev_continuous_close_ret,
                first_to_second_rate: sent.first_to_second_rate,
                top30_amount_avg_ret: sent.top30_amount_avg_ret,
                sentiment_stage: sent.sentiment_stage,
                inflection_node: sent.inflection_node,
                style_regime: sent.style_regime,
            });
            let compact_val: serde_json::Value = row.try_get("compact_hots")?;
            let hots: Vec<RawCompactBoard> =
                serde_json::from_value(compact_val).unwrap_or_default();
            for b in hots {
                let fb = legacy_ex.and_then(|ex| ex.boards.get(&b.board_code));
                let entry = board_map
                    .entry(b.board_code.clone())
                    .or_insert_with(|| (b.board_name.clone(), vec![None; n_days]));
                entry.1[day_idx] = Some(RotationDayCell {
                    rank: b.rank,
                    heat_score: b.heat_score,
                    weighted_excess_ret: b.weighted_excess_ret,
                    board_ret: b.board_ret,
                    amount_billion_cny: b.amount_billion_cny,
                    amount_ratio_20d: b.amount_ratio_20d,
                    limit_up_count: b.limit_up_count,
                    broken_limit_up_count: b
                        .broken_limit_up_count
                        .or_else(|| fb.and_then(|x| x.broken_limit_up_count)),
                    broken_board_rate: b
                        .broken_board_rate
                        .or_else(|| fb.and_then(|x| x.broken_board_rate)),
                    max_streak: b.max_streak.or_else(|| fb.and_then(|x| x.max_streak)),
                    up_count: b.up_count.or_else(|| fb.and_then(|x| x.up_count)),
                    traded_members: b
                        .traded_members
                        .or_else(|| fb.and_then(|x| x.traded_members)),
                    news_count: b.news_count,
                    top3_ret_5d: b.top3_ret_5d,
                    trap_verdict: b.trap_verdict,
                    trap_label: b.trap_label,
                    leaders: b.leaders,
                });
            }
        }

        let mut boards: Vec<RotationBoardRow> = board_map
            .into_iter()
            .map(|(board_code, (board_name, cells))| {
                let mut active_days = 0usize;
                let mut top10_days = 0usize;
                let mut top3_days = 0usize;
                let mut trap_days = 0usize;
                let mut sum_heat = 0.0;
                let mut peak_heat = 0.0_f64;
                for c in cells.iter().flatten() {
                    active_days += 1;
                    if c.rank > 0 && c.rank <= 10 {
                        top10_days += 1;
                    }
                    if c.rank > 0 && c.rank <= 3 {
                        top3_days += 1;
                    }
                    if c.trap_verdict.as_deref() == Some("trap_warning") {
                        trap_days += 1;
                    }
                    sum_heat += c.heat_score;
                    if c.heat_score > peak_heat {
                        peak_heat = c.heat_score;
                    }
                }
                let (
                    one_day_trip_count,
                    one_day_trip_rate,
                    max_consecutive_days,
                    current_streak_days,
                    is_fan_churn,
                ) = compute_rotation_churn_metrics(&cells);
                let avg_heat = if active_days > 0 {
                    ((sum_heat / active_days as f64) * 100.0).round() / 100.0
                } else {
                    0.0
                };
                let latest = cells.last().and_then(|c| c.as_ref());
                RotationBoardRow {
                    board_code,
                    board_name,
                    active_days,
                    top10_days,
                    top3_days,
                    max_consecutive_days,
                    current_streak_days,
                    is_fan_churn,
                    one_day_trip_count,
                    one_day_trip_rate,
                    trap_days,
                    latest_rank: latest.map(|c| c.rank),
                    latest_heat: latest.map(|c| c.heat_score),
                    peak_heat: (peak_heat * 100.0).round() / 100.0,
                    avg_heat,
                    cells,
                }
            })
            .collect();

        // Rank persistent mainlines: recent/multi-day Top10 residency + total active days + heat intensity.
        boards.sort_by(|a, b| {
            let recency_a = if a.latest_rank.is_some_and(|r| r <= 10) {
                18.0
            } else if a.latest_rank.is_some() {
                8.0
            } else {
                0.0
            };
            let recency_b = if b.latest_rank.is_some_and(|r| r <= 10) {
                18.0
            } else if b.latest_rank.is_some() {
                8.0
            } else {
                0.0
            };
            let score_a = (a.top3_days as f64) * 14.0
                + (a.top10_days as f64) * 10.0
                + (a.active_days as f64) * 4.5
                + recency_a
                + a.avg_heat * 0.25;
            let score_b = (b.top3_days as f64) * 14.0
                + (b.top10_days as f64) * 10.0
                + (b.active_days as f64) * 4.5
                + recency_b
                + b.avg_heat * 0.25;
            score_b
                .total_cmp(&score_a)
                .then_with(|| b.peak_heat.total_cmp(&a.peak_heat))
                .then_with(|| a.board_code.cmp(&b.board_code))
        });
        // Keep all boards active on the latest session (<=25) plus top historical persistent leaders (cap 36)
        // so selecting any Top-25 board in Tab 1 always finds its full multi-day timeline.
        let mut kept: Vec<RotationBoardRow> = Vec::with_capacity(36);
        let mut overflow_latest: Vec<RotationBoardRow> = Vec::new();
        for b in boards {
            if kept.len() < 28 {
                kept.push(b);
            } else if b.latest_rank.is_some() && kept.len() + overflow_latest.len() < 38 {
                overflow_latest.push(b);
            }
        }
        kept.extend(overflow_latest);

        let resp = MainlineRotationResponse {
            days_requested: cap as usize,
            dates,
            boards: kept,
        };
        self.rotation_cache.insert(cache_key, resp.clone());
        Ok(resp)
    }

    /// Cached & pre-compressed HTTP payload for `/api/v2/daily-brief/scorecard`.
    pub async fn get_signal_scorecard_cached_body(&self, days: usize) -> Result<CachedHttpBody> {
        self.get_signal_scorecard_cached_body_with_regime(days, ScorecardRegimeFilter::All)
            .await
    }

    pub async fn get_signal_scorecard_cached_body_with_regime(
        &self,
        days: usize,
        regime: ScorecardRegimeFilter,
    ) -> Result<CachedHttpBody> {
        let cap = days.clamp(5, MAX_SCORECARD_WINDOW_DAYS);
        let latest_ingested: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT max(ingested_at) FROM daily_brief WHERE is_trading_day = true",
        )
        .fetch_one(&self.pool)
        .await?;
        let reg_str = regime.as_str().to_string();
        let cache_key = (cap, reg_str.clone(), latest_ingested);
        if let Some(hit) = self.scorecard_body_cache.get(&cache_key) {
            return Ok(hit);
        }
        let flight_key = format!("sc-body:{cap}:{reg_str}:{latest_ingested:?}");
        let _flight = self.singleflight.lock(&flight_key).await;
        if let Some(hit) = self.scorecard_body_cache.get(&cache_key) {
            return Ok(hit);
        }
        let (resp, cacheable) = self
            .get_signal_scorecard_with_regime_inner(cap, regime)
            .await?;
        let body = tokio::task::spawn_blocking(move || {
            let plain = Bytes::from(serde_json::to_vec(&resp).unwrap_or_default());
            CachedHttpBody::from_bytes(plain)
        })
        .await
        .map_err(|_| DomainError::new("internal", "scorecard", "scorecard encode task failed"))?;
        if cacheable {
            self.scorecard_body_cache.insert(cache_key, body.clone());
        }
        Ok(body)
    }

    /// P1-5: Rolling strictly-PIT out-of-sample post-hoc scorecard across recent trading-day briefs.
    /// Reads compact inline `sentiment_summary->'scorecard'` via immutable `id` cache,
    /// fetches exact `(date, code)` outcomes via bounded-concurrency read-only RDS pool, offloads
    /// aggregation to `spawn_blocking`, and caches by `(days, regime, max_ingested_at)`.
    pub async fn get_signal_scorecard(&self, days: usize) -> Result<SignalScorecardResponse> {
        self.get_signal_scorecard_with_regime(days, ScorecardRegimeFilter::All)
            .await
    }

    pub async fn get_signal_scorecard_with_regime(
        &self,
        days: usize,
        regime: ScorecardRegimeFilter,
    ) -> Result<SignalScorecardResponse> {
        self.get_signal_scorecard_with_regime_inner(days, regime)
            .await
            .map(|(resp, _)| resp)
    }

    async fn get_signal_scorecard_with_regime_inner(
        &self,
        days: usize,
        regime: ScorecardRegimeFilter,
    ) -> Result<(SignalScorecardResponse, bool)> {
        let cap = days.clamp(5, MAX_SCORECARD_WINDOW_DAYS);
        let latest_ingested: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT max(ingested_at) FROM daily_brief WHERE is_trading_day = true",
        )
        .fetch_one(&self.pool)
        .await?;
        let reg_str = regime.as_str().to_string();
        let cache_key = (cap, reg_str.clone(), latest_ingested);
        if let Some(hit) = self.scorecard_cache.get(&cache_key) {
            return Ok((hit, true));
        }
        let flight_key = format!("sc:{cap}:{reg_str}:{latest_ingested:?}");
        let _flight = self.singleflight.lock(&flight_key).await;
        if let Some(hit) = self.scorecard_cache.get(&cache_key) {
            return Ok((hit, true));
        }

        // Stage 1: Pure scalar scan (id, market_session_date, content_hash) — ZERO JSONB/TOAST
        // reads and ZERO temp disk spill (~1.5ms even for 1,674+ sessions).
        let id_rows = sqlx::query(
            "WITH latest AS (
                SELECT DISTINCT ON (market_session_date)
                       id,
                       market_session_date,
                       content_hash
                FROM daily_brief
                WHERE is_trading_day = true
                ORDER BY market_session_date DESC, ingested_at DESC
                LIMIT $1
             )
             SELECT id, market_session_date, content_hash
             FROM latest
             ORDER BY market_session_date ASC",
        )
        .bind(cap as i64)
        .fetch_all(&self.pool)
        .await?;

        let mut day_regimes: HashMap<NaiveDate, String> = HashMap::with_capacity(id_rows.len());
        let mut resolved_days: Vec<Option<ScorecardDaySummary>> = vec![None; id_rows.len()];
        let mut uncached: Vec<(usize, Uuid, NaiveDate, String)> = Vec::new();
        for (idx, row) in id_rows.into_iter().enumerate() {
            let id: Uuid = row.try_get("id")?;
            let sess_date: NaiveDate = row.try_get("market_session_date")?;
            if let Some(cached) = self.scorecard_day_cache.get(&id) {
                day_regimes.insert(sess_date, cached.regime.to_string());
                resolved_days[idx] = Some(cached.summary);
                continue;
            }
            let stored_hash: String = row.try_get("content_hash")?;
            uncached.push((idx, id, sess_date, stored_hash));
        }

        // Stage 2: Load `sentiment_summary->'scorecard'` ONLY for immutable `id`s not yet cached
        // in RAM via PK lookup (`WHERE id = ANY($1)`), eliminating PG sort disk spills and
        // ensuring subsequent window/regime switches or incremental daily updates touch 0–1 rows.
        let mut missing_legacy: Vec<(usize, Uuid, NaiveDate, String, &'static str)> = Vec::new();
        if !uncached.is_empty() {
            let meta_by_id: HashMap<Uuid, (usize, NaiveDate, String)> = uncached
                .iter()
                .map(|(idx, id, d, h)| (*id, (*idx, *d, h.clone())))
                .collect();
            let miss_ids: Vec<Uuid> = uncached.iter().map(|(_, id, _, _)| *id).collect();
            for chunk in miss_ids.chunks(250) {
                let sc_rows = sqlx::query(
                    "SELECT id,
                            sentiment_summary->'scorecard' AS sc_json,
                            (sentiment_summary->>'sentiment_stage')::text AS sentiment_stage,
                            (sentiment_summary->>'broken_board_rate')::float8 AS broken_board_rate,
                            (sentiment_summary->>'prev_limit_up_close_ret')::float8 AS prev_lu_close
                     FROM daily_brief
                     WHERE id = ANY($1)",
                )
                .bind(chunk)
                .fetch_all(&self.pool)
                .await?;
                for r in sc_rows {
                    let id: Uuid = r.try_get("id")?;
                    let Some((idx, sess_date, stored_hash)) = meta_by_id.get(&id) else {
                        continue;
                    };
                    let stage: Option<String> = r.try_get("sentiment_stage").ok().flatten();
                    let brk: Option<f64> = r.try_get("broken_board_rate").ok().flatten();
                    let plu: Option<f64> = r.try_get("prev_lu_close").ok().flatten();
                    let derived_regime = classify_inline_session_regime(stage.as_deref(), brk, plu);
                    let sc_opt: Option<serde_json::Value> = r.try_get("sc_json")?;
                    if let Some(sc_val) = sc_opt
                        && let Ok(summary) = serde_json::from_value::<ScorecardDaySummary>(sc_val)
                    {
                        self.scorecard_day_cache.insert(
                            id,
                            CachedScorecardDay {
                                summary: summary.clone(),
                                regime: derived_regime,
                            },
                        );
                        day_regimes.insert(*sess_date, derived_regime.to_string());
                        resolved_days[*idx] = Some(summary);
                    } else {
                        missing_legacy.push((
                            *idx,
                            id,
                            *sess_date,
                            stored_hash.clone(),
                            derived_regime,
                        ));
                    }
                }
            }
        }

        // Stage 2b: Rare legacy fallback — decode immutable `brief_json` rows lacking
        // `sentiment_summary->'scorecard'` once per process lifetime on blocking workers.
        if !missing_legacy.is_empty() {
            struct LegacyRawRow {
                idx: usize,
                id: Uuid,
                sess_date: NaiveDate,
                stored_hash: String,
                regime: &'static str,
                fb_val: serde_json::Value,
            }
            struct LegacyDecodedRow {
                idx: usize,
                id: Uuid,
                sess_date: NaiveDate,
                regime: &'static str,
                summary: ScorecardDaySummary,
            }
            let idx_by_id: HashMap<Uuid, (usize, NaiveDate, String, &'static str)> = missing_legacy
                .iter()
                .map(|(idx, id, d, h, reg)| (*id, (*idx, *d, h.clone(), *reg)))
                .collect();
            let missing_ids: Vec<Uuid> =
                missing_legacy.iter().map(|(_, id, _, _, _)| *id).collect();
            for chunk in missing_ids.chunks(25) {
                let fb_rows =
                    sqlx::query("SELECT id, brief_json FROM daily_brief WHERE id = ANY($1)")
                        .bind(chunk)
                        .fetch_all(&self.pool)
                        .await?;
                let mut raw_batch = Vec::with_capacity(fb_rows.len());
                for r in fb_rows {
                    let id: Uuid = r.try_get("id")?;
                    if let Some((idx, sess_date, expected_hash, reg)) = idx_by_id.get(&id) {
                        let fb_val: serde_json::Value = r.try_get("brief_json")?;
                        raw_batch.push(LegacyRawRow {
                            idx: *idx,
                            id,
                            sess_date: *sess_date,
                            stored_hash: expected_hash.clone(),
                            regime: reg,
                            fb_val,
                        });
                    }
                }
                let decoded =
                    tokio::task::spawn_blocking(move || -> Result<Vec<LegacyDecodedRow>> {
                        let mut out = Vec::with_capacity(raw_batch.len());
                        for item in raw_batch {
                            let brief: DailyLinkageBrief = decode_stored_brief_json(item.fb_val)
                                .map_err(|_| {
                                    DomainError::new(
                                        "invariant_violation",
                                        "daily_brief",
                                        "invalid stored brief JSON",
                                    )
                                })?;
                            if brief.content_hash != item.stored_hash
                                || compute_brief_hash(&brief)? != item.stored_hash
                            {
                                return Err(AppError::from(DomainError::new(
                                    "invariant_violation",
                                    "daily_brief",
                                    "stored daily brief content_hash mismatch",
                                )));
                            }
                            out.push(LegacyDecodedRow {
                                idx: item.idx,
                                id: item.id,
                                sess_date: item.sess_date,
                                regime: item.regime,
                                summary: extract_scorecard_day_summary(&brief),
                            });
                        }
                        Ok(out)
                    })
                    .await
                    .map_err(|_| {
                        DomainError::new(
                            "internal",
                            "scorecard",
                            "legacy scorecard decode task failed",
                        )
                    })??;
                for item in decoded {
                    self.scorecard_day_cache.insert(
                        item.id,
                        CachedScorecardDay {
                            summary: item.summary.clone(),
                            regime: item.regime,
                        },
                    );
                    day_regimes.insert(item.sess_date, item.regime.to_string());
                    resolved_days[item.idx] = Some(item.summary);
                }
            }
        }

        let mut days_asc: Vec<ScorecardDaySummary> = Vec::with_capacity(resolved_days.len());
        for opt in resolved_days {
            let summary = opt.ok_or_else(|| {
                DomainError::new(
                    "invariant_violation",
                    "daily_brief",
                    "missing stored brief JSON for legacy scorecard fallback",
                )
            })?;
            days_asc.push(summary);
        }

        let mut had_error = false;
        let has_mkt = self.has_market_source_configured();
        let bars_cache_key = (cap, latest_ingested);
        // Reuse exact window bars OR pre-warmed full-history superset bars for the same snapshot,
        // eliminating redundant upstream RDS queries across all sub-windows & regime switches.
        let bars_arc = if let Some(hit) =
            self.scorecard_bars_cache.get(&bars_cache_key).or_else(|| {
                self.scorecard_bars_cache
                    .get(&(MAX_SCORECARD_WINDOW_DAYS, latest_ingested))
            }) {
            hit
        } else {
            let mut bars_by_sec: HashMap<String, HashMap<NaiveDate, ScorecardBar>> = HashMap::new();
            if days_asc.len() >= 2 && has_mkt {
                if let Some(http) = self.market_read_http_client() {
                    let bar_keys = collect_scorecard_bar_keys(&days_asc);
                    if !bar_keys.is_empty() {
                        let d_min = bar_keys.iter().map(|(d, _)| *d).min().expect("nonempty");
                        let d_max = bar_keys.iter().map(|(d, _)| *d).max().expect("nonempty");
                        let uniq_codes: Vec<String> = bar_keys
                            .iter()
                            .map(|(_, c)| c.clone())
                            .collect::<std::collections::BTreeSet<_>>()
                            .into_iter()
                            .collect();
                        let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(4));
                        let mut join_set = tokio::task::JoinSet::new();
                        for chunk in uniq_codes.chunks(120) {
                            let http_c = http.clone();
                            let sem_c = sem.clone();
                            let codes_v: Vec<String> = chunk.to_vec();
                            join_set.spawn(async move {
                                let _permit = sem_c.acquire_owned().await;
                                http_c.fetch_daily_bars(&codes_v, d_min, d_max).await
                            });
                        }
                        while let Some(res) = join_set.join_next().await {
                            match res {
                                Ok(Ok(batch_map)) => {
                                    for (code, day_map) in batch_map {
                                        let dst = bars_by_sec.entry(code).or_default();
                                        for (d, b) in day_map {
                                            if b.close > 0.0 {
                                                dst.insert(
                                                    d,
                                                    ScorecardBar {
                                                        open: b.open,
                                                        high: b.high,
                                                        close: b.close,
                                                        adj_factor: if b.adj_factor.is_finite()
                                                            && b.adj_factor > 0.0
                                                        {
                                                            b.adj_factor
                                                        } else {
                                                            1.0
                                                        },
                                                    },
                                                );
                                            }
                                        }
                                    }
                                }
                                Ok(Err(e)) => {
                                    had_error = true;
                                    tracing::warn!(
                                        error = %e,
                                        "scorecard HTTP MarketRead v1 batch read failed"
                                    );
                                }
                                Err(e) => {
                                    had_error = true;
                                    tracing::warn!(
                                        error = %e,
                                        "scorecard HTTP MarketRead v1 batch task failed"
                                    );
                                }
                            }
                        }
                    }
                } else if let Some(mkt_pool) = self.get_market_readonly_pool().await {
                    let bar_keys = collect_scorecard_bar_keys(&days_asc);
                    if !bar_keys.is_empty() {
                        let batch_sql = self.market_sql_profile().scorecard_daily_batch_sql();
                        // Bound SQL batch concurrency to 4 (< pool max_connections = 8) so
                        // multi-year windows (1,674+ days / ~14 batches) never starve the pool
                        // or trigger `acquire_timeout` while leaving half the pool free for live API.
                        let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(4));
                        let mut join_set = tokio::task::JoinSet::new();
                        for chunk in bar_keys.chunks(50_000) {
                            let pool_c = mkt_pool.clone();
                            let sem_c = sem.clone();
                            let d_min = chunk.first().expect("nonempty").0;
                            let d_max = chunk.last().expect("nonempty").0;
                            let dates: Vec<NaiveDate> = chunk.iter().map(|(d, _)| *d).collect();
                            let codes: Vec<String> = chunk.iter().map(|(_, c)| c.clone()).collect();
                            join_set.spawn(async move {
                                let _permit = sem_c.acquire_owned().await;
                                sqlx::query(batch_sql)
                                    .bind(dates)
                                    .bind(codes)
                                    .bind(d_min)
                                    .bind(d_max)
                                    .fetch_all(&pool_c)
                                    .await
                            });
                        }

                        while let Some(res) = join_set.join_next().await {
                            match res {
                                Ok(Ok(bar_rows)) => {
                                    for r in bar_rows {
                                        if let (
                                            Ok(code),
                                            Ok(d),
                                            Ok(open),
                                            Ok(high),
                                            Ok(close),
                                            Ok(adj),
                                        ) = (
                                            r.try_get::<String, _>("code"),
                                            r.try_get::<NaiveDate, _>("d"),
                                            r.try_get::<f64, _>("open"),
                                            r.try_get::<f64, _>("high"),
                                            r.try_get::<f64, _>("close"),
                                            r.try_get::<f64, _>("adj_factor"),
                                        ) && close > 0.0
                                        {
                                            bars_by_sec.entry(code).or_default().insert(
                                                d,
                                                ScorecardBar {
                                                    open,
                                                    high,
                                                    close,
                                                    adj_factor: if adj.is_finite() && adj > 0.0 {
                                                        adj
                                                    } else {
                                                        1.0
                                                    },
                                                },
                                            );
                                        }
                                    }
                                }
                                Ok(Err(e)) => {
                                    had_error = true;
                                    tracing::warn!(
                                        error = %e,
                                        "scorecard upstream stock_daily batch read failed"
                                    );
                                }
                                Err(e) => {
                                    had_error = true;
                                    tracing::warn!(
                                        error = %e,
                                        "scorecard upstream stock_daily batch task failed"
                                    );
                                }
                            }
                        }
                        if had_error && bars_by_sec.is_empty() {
                            tracing::warn!(
                                "all scorecard stock_daily batches failed; returning retention-only scorecard"
                            );
                        }
                    }
                }
            }
            let arc = std::sync::Arc::new(bars_by_sec);
            if !had_error && (!arc.is_empty() || !has_mkt || days_asc.len() < 2) {
                self.scorecard_bars_cache
                    .insert(bars_cache_key, arc.clone());
            }
            arc
        };

        let days_len = days_asc.len();
        let resp = tokio::task::spawn_blocking(move || {
            compute_signal_scorecard_from_days_with_regime(
                &days_asc,
                &bars_arc,
                cap,
                regime,
                Some(&day_regimes),
            )
        })
        .await
        .map_err(|_| DomainError::new("internal", "scorecard", "scorecard compute task failed"))?;
        let should_cache =
            !had_error && (days_len < 2 || resp.price_outcomes_available || !has_mkt);
        if should_cache {
            self.scorecard_cache.insert(cache_key, resp.clone());
        }
        Ok((resp, should_cache))
    }

    /// Cached & pre-compressed Markdown payload for `/api/v2/daily-brief/markdown` (<1ms warm).
    pub async fn get_daily_brief_markdown_cached_body(
        &self,
        date: Option<NaiveDate>,
    ) -> Result<CachedHttpBody> {
        let probe = self.probe_daily_brief_cache_key(date).await?;
        if let Some(hit) = self.markdown_cache.get(&probe.content_hash) {
            return Ok(hit);
        }
        let flight_key = format!("md:{}", probe.content_hash);
        let _flight = self.singleflight.lock(&flight_key).await;
        if let Some(hit) = self.markdown_cache.get(&probe.content_hash) {
            return Ok(hit);
        }
        let brief = self.get_daily_brief(Some(probe.report_date)).await?;
        let body = tokio::task::spawn_blocking(move || {
            let md = render_daily_brief_markdown(&brief);
            CachedHttpBody::from_bytes(Bytes::from(md))
        })
        .await
        .map_err(|_| DomainError::new("internal", "markdown", "markdown render task failed"))?;
        self.markdown_cache.insert(probe.content_hash, body.clone());
        Ok(body)
    }

    pub async fn get_daily_brief(&self, date: Option<NaiveDate>) -> Result<DailyLinkageBrief> {
        let row = if let Some(d) = date {
            sqlx::query(
                "SELECT content_hash, brief_json FROM daily_brief
                 WHERE report_date = $1 AND is_trading_day = true
                 ORDER BY ingested_at DESC LIMIT 1",
            )
            .bind(d)
            .fetch_optional(&self.pool)
            .await?
        } else {
            sqlx::query(
                "SELECT content_hash, brief_json FROM daily_brief
                 WHERE is_trading_day = true
                 ORDER BY report_date DESC, ingested_at DESC LIMIT 1",
            )
            .fetch_optional(&self.pool)
            .await?
        }
        .ok_or(AppError::NotFound)?;

        let stored_hash: String = row.try_get("content_hash")?;
        let brief_val: serde_json::Value = row.try_get("brief_json")?;
        // Offload 3 MB JSON deserialization + SHA-256 hash verification off Tokio async worker threads.
        tokio::task::spawn_blocking(move || -> Result<DailyLinkageBrief> {
            let brief: DailyLinkageBrief = decode_stored_brief_json(brief_val).map_err(|_| {
                DomainError::new("invariant_violation", "daily_brief", "invalid stored brief")
            })?;
            let expected = compute_brief_hash(&brief)?;
            if brief.content_hash != stored_hash || expected != stored_hash {
                return Err(DomainError::new(
                    "invariant_violation",
                    "daily_brief.content_hash",
                    "stored daily brief content_hash mismatch",
                )
                .into());
            }
            Ok(brief)
        })
        .await
        .map_err(|_| DomainError::new("internal", "daily_brief", "brief decode task failed"))?
    }

    pub async fn get_prev_daily_brief(
        &self,
        before_date: NaiveDate,
    ) -> Result<Option<DailyLinkageBrief>> {
        let Some(row) = sqlx::query(
            "SELECT content_hash, brief_json FROM daily_brief
             WHERE report_date < $1 AND is_trading_day = true
             ORDER BY report_date DESC, ingested_at DESC LIMIT 1",
        )
        .bind(before_date)
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(None);
        };
        let stored_hash: String = row.try_get("content_hash")?;
        let brief_val: serde_json::Value = row.try_get("brief_json")?;
        let brief = tokio::task::spawn_blocking(move || -> Result<DailyLinkageBrief> {
            let brief: DailyLinkageBrief = decode_stored_brief_json(brief_val).map_err(|_| {
                DomainError::new("invariant_violation", "daily_brief", "invalid stored brief")
            })?;
            let expected = compute_brief_hash(&brief)?;
            if brief.content_hash != stored_hash || expected != stored_hash {
                return Err(DomainError::new(
                    "invariant_violation",
                    "daily_brief.content_hash",
                    "stored previous daily brief content_hash mismatch",
                )
                .into());
            }
            Ok(brief)
        })
        .await
        .map_err(|_| {
            DomainError::new("internal", "daily_brief", "prev brief decode task failed")
        })??;
        Ok(Some(brief))
    }

    /// Lightweight inline scalar lookup of prior trading sessions (strictly excluding
    /// `before_session`) for the 3 regime-adaptive macro lights (zero TOAST decompression).
    /// Returns samples ordered oldest -> newest.
    pub async fn load_recent_macro_history(
        &self,
        before_session: NaiveDate,
        limit: usize,
    ) -> Vec<MacroHistorySample> {
        let rows = sqlx::query(
            "SELECT market_session_date,
                    total_amount_billion_cny::float8 AS amt,
                    limit_up_approx_count AS lu_approx,
                    (sentiment_summary->>'first_board_count')::int AS fb,
                    (sentiment_summary->>'continuous_board_count')::int AS cb,
                    (sentiment_summary->>'prev_limit_up_close_ret')::float8 AS plu_close,
                    (sentiment_summary->>'prev_limit_up_open_premium')::float8 AS plu_open,
                    (sentiment_summary->>'broken_board_rate')::float8 AS brk,
                    (sentiment_summary->>'sentiment_stage')::text AS sentiment_stage
             FROM (
                SELECT DISTINCT ON (market_session_date)
                       market_session_date, total_amount_billion_cny,
                       limit_up_approx_count, sentiment_summary
                FROM daily_brief
                WHERE is_trading_day = true AND market_session_date < $1
                ORDER BY market_session_date DESC, ingested_at DESC
             ) t
             ORDER BY market_session_date DESC
             LIMIT $2",
        )
        .bind(before_session)
        .bind(limit.clamp(1, 260) as i64)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        let mut out: Vec<MacroHistorySample> = rows
            .into_iter()
            .filter_map(|row| {
                let d: NaiveDate = row.try_get("market_session_date").ok()?;
                let amt: f64 = row.try_get("amt").ok().unwrap_or(0.0);
                let lu_approx: Option<i32> = row.try_get("lu_approx").ok().flatten();
                let fb: Option<i32> = row.try_get("fb").ok().flatten();
                let cb: Option<i32> = row.try_get("cb").ok().flatten();
                let non_st_lu = match (fb, cb) {
                    (Some(a), Some(b)) => Some((a.max(0) + b.max(0)) as usize),
                    (Some(a), None) => Some(a.max(0) as usize),
                    (None, Some(b)) => Some(b.max(0) as usize),
                    (None, None) => lu_approx.map(|v| v.max(0) as usize),
                };
                Some(MacroHistorySample {
                    market_session_date: d,
                    total_amount_billion_cny: if amt.is_finite() { amt } else { 0.0 },
                    non_st_limit_up_count: non_st_lu,
                    prev_limit_up_close_ret: row
                        .try_get::<Option<f64>, _>("plu_close")
                        .ok()
                        .flatten()
                        .filter(|v| v.is_finite()),
                    prev_limit_up_open_premium: row
                        .try_get::<Option<f64>, _>("plu_open")
                        .ok()
                        .flatten()
                        .filter(|v| v.is_finite()),
                    broken_board_rate: row
                        .try_get::<Option<f64>, _>("brk")
                        .ok()
                        .flatten()
                        .filter(|v| v.is_finite()),
                    sentiment_stage: row
                        .try_get::<Option<String>, _>("sentiment_stage")
                        .ok()
                        .flatten()
                        .filter(|s| !s.trim().is_empty()),
                })
            })
            .collect();
        out.reverse();
        out
    }

    /// Lightweight single-session quote lookup for yesterday's watchlist reconciliation
    /// (returns `code -> (open_ret, close_ret)` using adjusted prices). Degrades gracefully on error.
    pub async fn load_session_quotes_for_codes(
        &self,
        session_date: NaiveDate,
        codes: &[String],
    ) -> HashMap<String, (Option<f64>, Option<f64>)> {
        let mut out = HashMap::new();
        if codes.is_empty() {
            return out;
        }
        let start_d = session_date - Duration::days(15);
        let end_d = session_date + Duration::days(1);
        let mut by_code: HashMap<String, Vec<(NaiveDate, f64, f64, f64)>> = HashMap::new();
        if let Some(http) = self.market_read_http_client() {
            if let Ok(bars_map) = http.fetch_daily_bars(codes, start_d, session_date).await {
                for (code, day_map) in bars_map {
                    let mut v: Vec<(NaiveDate, f64, f64, f64)> = day_map
                        .into_iter()
                        .filter(|(_, b)| b.close > 0.0)
                        .map(|(d, b)| {
                            let af = if b.adj_factor.is_finite() && b.adj_factor > 0.0 {
                                b.adj_factor
                            } else {
                                1.0
                            };
                            (d, b.open, b.close, af)
                        })
                        .collect();
                    v.sort_by_key(|(d, _, _, _)| *d);
                    by_code.insert(code, v);
                }
            }
        } else {
            let Some(mkt_pool) = self.get_market_readonly_pool().await else {
                return out;
            };
            let rows = sqlx::query(self.market_sql_profile().session_quotes_range_sql())
                .bind(codes)
                .bind(start_d)
                .bind(end_d)
                .fetch_all(&mkt_pool)
                .await
                .unwrap_or_default();
            for r in rows {
                if let (Ok(code), Ok(d), Ok(open), Ok(close), Ok(af)) = (
                    r.try_get::<String, _>("code"),
                    r.try_get::<NaiveDate, _>("d"),
                    r.try_get::<f64, _>("open"),
                    r.try_get::<f64, _>("close"),
                    r.try_get::<f64, _>("adj_factor"),
                ) && close > 0.0
                {
                    let af = if af.is_finite() && af > 0.0 { af } else { 1.0 };
                    by_code.entry(code).or_default().push((d, open, close, af));
                }
            }
        }
        for (code, bars) in by_code {
            let Some(pos) = bars.iter().position(|(d, _, _, _)| *d == session_date) else {
                continue;
            };
            if pos == 0 {
                continue;
            }
            let (_, op, cl, af) = bars[pos];
            let (_, _, pcl, paf) = bars[pos - 1];
            let prev_ac = pcl * paf;
            if prev_ac <= 0.0 {
                continue;
            }
            let open_r = (op > 0.0)
                .then(|| (op * af / prev_ac) - 1.0)
                .filter(|v| v.is_finite());
            let close_r = Some((cl * af / prev_ac) - 1.0).filter(|v| v.is_finite());
            out.insert(code, (open_r, close_r));
        }
        out
    }

    /// Lightweight execution-card anchor loader for `<= 12` watchlist codes: fetches last 15
    /// calendar days from read-only `ifind_db` and computes qfq-scaled `ma5_px` + `today_low_px`.
    pub async fn load_execution_anchors_for_codes(
        &self,
        session_date: NaiveDate,
        codes: &[String],
    ) -> HashMap<String, (Option<f64>, Option<f64>)> {
        let mut out = HashMap::new();
        if codes.is_empty() {
            return out;
        }
        let start_d = session_date - Duration::days(20);
        let end_d = session_date + Duration::days(1);
        let mut by_code: HashMap<String, Vec<(NaiveDate, f64, f64, f64)>> = HashMap::new();
        if let Some(http) = self.market_read_http_client() {
            if let Ok(bars_map) = http.fetch_daily_bars(codes, start_d, session_date).await {
                for (code, day_map) in bars_map {
                    let mut v: Vec<(NaiveDate, f64, f64, f64)> = day_map
                        .into_iter()
                        .filter(|(_, b)| b.close > 0.0)
                        .map(|(d, b)| {
                            let af = if b.adj_factor.is_finite() && b.adj_factor > 0.0 {
                                b.adj_factor
                            } else {
                                1.0
                            };
                            (d, b.low, b.close, af)
                        })
                        .collect();
                    v.sort_by_key(|(d, _, _, _)| *d);
                    by_code.insert(code, v);
                }
            }
        } else {
            let Some(mkt_pool) = self.get_market_readonly_pool().await else {
                return out;
            };
            let rows = sqlx::query(self.market_sql_profile().execution_anchors_range_sql())
                .bind(codes)
                .bind(start_d)
                .bind(end_d)
                .fetch_all(&mkt_pool)
                .await
                .unwrap_or_default();
            for r in rows {
                if let (Ok(code), Ok(d), Ok(low), Ok(close), Ok(af)) = (
                    r.try_get::<String, _>("code"),
                    r.try_get::<NaiveDate, _>("d"),
                    r.try_get::<f64, _>("low"),
                    r.try_get::<f64, _>("close"),
                    r.try_get::<f64, _>("adj_factor"),
                ) && close > 0.0
                {
                    let af = if af.is_finite() && af > 0.0 { af } else { 1.0 };
                    by_code.entry(code).or_default().push((d, low, close, af));
                }
            }
        }
        for (code, bars) in by_code {
            let Some(pos) = bars.iter().position(|(d, _, _, _)| *d == session_date) else {
                continue;
            };
            let (_, low, _, last_af) = bars[pos];
            let today_low_px =
                (low.is_finite() && low > 0.0).then_some((low * 100.0).round() / 100.0);
            let ma5_px = if pos >= 4 && last_af > 0.0 {
                let sum: f64 = bars[pos - 4..=pos]
                    .iter()
                    .map(|(_, _, c, af)| (*c * *af) / last_af)
                    .sum();
                let v = sum / 5.0;
                (v.is_finite() && v > 0.0).then_some((v * 100.0).round() / 100.0)
            } else {
                None
            };
            out.insert(code, (ma5_px, today_low_px));
        }
        out
    }

    /// Objective 20d/60d market-recognition profile computed directly from inline
    /// `daily_brief.rotation_summary` (zero `brief_json` TOAST decompression, zero tuning).
    pub async fn load_recognition_profiles_for_codes(
        &self,
        as_of_session: NaiveDate,
        codes: &[String],
    ) -> HashMap<String, crate::domain::daily_brief::RecognitionProfile> {
        let mut out = HashMap::new();
        if codes.is_empty() {
            return out;
        }
        let rows = sqlx::query(
            "WITH recent AS (
                SELECT DISTINCT ON (market_session_date)
                       market_session_date AS d,
                       rotation_summary
                FROM daily_brief
                WHERE is_trading_day = true AND market_session_date <= $2
                ORDER BY market_session_date DESC, ingested_at DESC
                LIMIT 60
             ),
             ranked AS (
                SELECT d, rotation_summary, ROW_NUMBER() OVER (ORDER BY d DESC) AS rn
                FROM recent
             )
             SELECT r.d,
                    r.rn::int AS rn,
                    s->>'security_id' AS security_id,
                    coalesce((s->>'is_limit_up_approx')::bool, false) AS is_lu,
                    coalesce((s->>'streak_days')::int, 0) AS streak
             FROM ranked r,
                  jsonb_array_elements(r.rotation_summary) AS b,
                  jsonb_array_elements(coalesce(b->'top_stocks', '[]'::jsonb)) AS s
             WHERE (b->>'rank')::int <= 10
               AND s->>'security_id' = ANY($1)",
        )
        .bind(codes)
        .bind(as_of_session)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_default();

        #[derive(Default)]
        struct Acc {
            days_20: std::collections::HashSet<NaiveDate>,
            days_60: std::collections::HashSet<NaiveDate>,
            lu_days_60: std::collections::HashSet<NaiveDate>,
            max_streak: usize,
        }
        let mut accs: HashMap<String, Acc> = HashMap::new();
        for r in rows {
            if let (Ok(d), Ok(rn), Ok(sec_id)) = (
                r.try_get::<NaiveDate, _>("d"),
                r.try_get::<i32, _>("rn"),
                r.try_get::<String, _>("security_id"),
            ) {
                let is_lu: bool = r.try_get("is_lu").unwrap_or(false);
                let streak: usize = r.try_get::<i32, _>("streak").unwrap_or(0).max(0) as usize;
                let a = accs.entry(sec_id).or_default();
                a.days_60.insert(d);
                if rn <= 20 {
                    a.days_20.insert(d);
                }
                if is_lu {
                    a.lu_days_60.insert(d);
                }
                if streak > a.max_streak {
                    a.max_streak = streak;
                }
            }
        }
        for c in codes {
            let a = accs.remove(c).unwrap_or_default();
            out.insert(
                c.clone(),
                crate::domain::daily_brief::RecognitionProfile::from_counts(
                    c.clone(),
                    a.days_20.len(),
                    a.days_60.len(),
                    a.lu_days_60.len(),
                    a.max_streak,
                ),
            );
        }
        out
    }
}

/// Days-weighted persistence & fan-churn classification for a board's multi-day rotation cells.
///
/// Returns `(one_day_trip_count, one_day_trip_rate, max_consecutive_days, current_streak_days, is_fan_churn)`:
/// - `one_day_trip_count`: isolated 1-day blip appearances (`prev` absent AND `next` absent).
/// - `one_day_trip_rate`: `one_day_trip_count / eligible_active_days` (days-weighted, not entry-weighted,
///   so an 8-day mainline streak outweighs 3 prior 1-day fringe blips instead of scoring 75%!).
/// - `is_fan_churn`: true ONLY when a board appeared `>= 3` days, never formed a `>= 3`-day mainline run,
///   is not currently in a `>= 2`-day streak, and `>= 65%` of its judged active days were isolated 1-day blips.
pub(super) fn compute_rotation_churn_metrics(
    cells: &[Option<RotationDayCell>],
) -> (usize, Option<f64>, usize, usize, bool) {
    let n = cells.len();
    let mut active_days = 0usize;
    let mut one_day_trip_count = 0usize;
    let mut eligible_active_days = 0usize;
    let mut cur_run = 0usize;
    let mut max_consecutive_days = 0usize;

    for (di, opt) in cells.iter().enumerate() {
        if opt.is_some() {
            active_days += 1;
            cur_run += 1;
            if cur_run > max_consecutive_days {
                max_consecutive_days = cur_run;
            }
            let prev_on = di > 0 && cells[di - 1].is_some();
            let next_on = di + 1 < n && cells[di + 1].is_some();
            // Exclude an isolated appearance on the final day from denominator (next day unknown yet).
            let is_unjudged_final_entry = di + 1 == n && !prev_on;
            if !is_unjudged_final_entry {
                eligible_active_days += 1;
                if !prev_on && !next_on {
                    one_day_trip_count += 1;
                }
            }
        } else {
            cur_run = 0;
        }
    }
    let current_streak_days = cur_run;
    let one_day_trip_rate = if eligible_active_days > 0 {
        Some(
            ((one_day_trip_count as f64) / (eligible_active_days as f64) * 1000.0).round() / 1000.0,
        )
    } else {
        None
    };
    let is_fan_churn = active_days >= 3
        && max_consecutive_days <= 2
        && current_streak_days < 2
        && one_day_trip_rate.is_some_and(|r| r >= 0.65);

    (
        one_day_trip_count,
        one_day_trip_rate,
        max_consecutive_days,
        current_streak_days,
        is_fan_churn,
    )
}
