//! Bounded-concurrency upstream `stock_daily` bar loader for rolling PIT scorecard evaluation.
use super::MAX_SCORECARD_WINDOW_DAYS;
use crate::{
    domain::scorecard::{ScorecardBar, ScorecardDaySummary, collect_scorecard_bar_keys},
    infrastructure::store::{PgStore, ScorecardBarsMap},
};
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::Row;
use std::{collections::HashMap, sync::Arc};

impl PgStore {
    pub(super) async fn load_scorecard_bars_map(
        &self,
        cap: usize,
        latest_ingested: Option<DateTime<Utc>>,
        days_asc: &[ScorecardDaySummary],
        has_mkt: bool,
    ) -> (Arc<ScorecardBarsMap>, bool) {
        let mut had_error = false;
        let bars_cache_key = (cap, latest_ingested);
        // Reuse exact window bars OR pre-warmed full-history superset bars for the same snapshot,
        // eliminating redundant upstream RDS queries across all sub-windows & regime switches.
        if let Some(hit) = self.scorecard_bars_cache.get(&bars_cache_key).or_else(|| {
            self.scorecard_bars_cache
                .get(&(MAX_SCORECARD_WINDOW_DAYS, latest_ingested))
        }) {
            return (hit, false);
        }
        let mut bars_by_sec: HashMap<String, HashMap<NaiveDate, ScorecardBar>> = HashMap::new();
        if days_asc.len() >= 2 && has_mkt {
            if let Some(http) = self.market_read_http_client() {
                let bar_keys = collect_scorecard_bar_keys(days_asc);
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
                let bar_keys = collect_scorecard_bar_keys(days_asc);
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
                                    if let (Ok(code), Ok(d), Ok(open), Ok(high), Ok(close), Ok(adj)) = (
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
        let arc = Arc::new(bars_by_sec);
        if !had_error && (!arc.is_empty() || !has_mkt || days_asc.len() < 2) {
            self.scorecard_bars_cache
                .insert(bars_cache_key, arc.clone());
        }
        (arc, had_error)
    }
}
