//! Rolling PIT signal scorecard query, immutable day summary cache, and pre-gzipped HTTP body cache.
use super::{MAX_SCORECARD_WINDOW_DAYS, classify_inline_session_regime};
use crate::{
    application::error::{AppError, Result},
    domain::{
        daily_brief::{DailyLinkageBrief, compute_brief_hash, decode_stored_brief_json},
        error::DomainError,
        scorecard::{
            ScorecardDaySummary, ScorecardRegimeFilter, SignalScorecardResponse,
            compute_signal_scorecard_from_days_with_regime, extract_scorecard_day_summary,
        },
    },
    infrastructure::{
        cache::CachedHttpBody,
        store::{CachedScorecardDay, PgStore},
    },
};
use axum::body::Bytes;
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::Row;
use std::collections::HashMap;
use uuid::Uuid;

impl PgStore {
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

        let has_mkt = self.has_market_source_configured();
        let (bars_arc, had_error) = self
            .load_scorecard_bars_map(cap, latest_ingested, &days_asc, has_mkt)
            .await;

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
}
