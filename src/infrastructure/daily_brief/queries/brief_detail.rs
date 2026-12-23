//! Daily brief detail/markdown loading, macro history, session quotes, execution anchors, and recognition profiles.
use crate::{
    application::error::{AppError, Result},
    domain::{
        daily_brief::{
            DailyLinkageBrief, MacroHistorySample, compute_brief_hash, decode_stored_brief_json,
            render_daily_brief_markdown,
        },
        error::DomainError,
    },
    infrastructure::{cache::CachedHttpBody, store::PgStore},
};
use axum::body::Bytes;
use chrono::{Duration, NaiveDate};
use sqlx::Row;
use std::collections::HashMap;

impl PgStore {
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
