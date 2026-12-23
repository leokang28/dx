//! Multi-day mainline rotation matrix, cached HTTP payload, and churn/fan-rotation metrics.
use crate::{
    application::error::Result,
    domain::error::DomainError,
    infrastructure::{
        cache::CachedHttpBody,
        daily_brief::{
            MainlineRotationResponse, RotationBoardRow, RotationDayCell, RotationDayPulse,
            RotationLeaderChip,
        },
        store::{LegacyRotationExtras, PgStore},
    },
};
use axum::body::Bytes;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Deserialize;
use sqlx::Row;
use std::collections::HashMap;
use uuid::Uuid;

impl PgStore {
    pub async fn get_mainline_rotation(&self, days: usize) -> Result<MainlineRotationResponse> {
        self.get_mainline_rotation_as_of(days, None).await
    }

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
}

pub(in crate::infrastructure::daily_brief) fn compute_rotation_churn_metrics(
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
