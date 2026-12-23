//! Stateless in-memory broker ledger audit service: fetches strictly read-only upstream
//! market bars (reusing `PgStore`'s shared RDS pool) and batched prior-session `daily_brief`
//! context (never persisting user ledger rows anywhere).
use super::{
    market_provider::MarketSqlProfile,
    source_database::{market_options_with_escape, resolve_source_env_file},
    store::PgStore,
};
use crate::{
    application::error::Result,
    domain::{
        daily_brief::{
            build_next_day_watchlist_with_policy, compute_brief_hash, decode_stored_brief_json,
            evaluate_charter_position_tier_with_policy, evaluate_macro_lights_with_policy,
        },
        ledger_audit::{
            BriefDayContext, LedgerAuditOptions, LedgerAuditReport, LedgerMarketBar,
            LedgerMarketContext, audit_broker_ledger_with_policy, extract_ledger_market_scope,
        },
    },
};
use chrono::{Duration, NaiveDate};
use sqlx::{
    PgPool, Row,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

async fn connect_standalone_readonly_audit(options: PgConnectOptions) -> Result<PgPool> {
    Ok(PgPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(std::time::Duration::from_secs(8))
        .after_connect(|connection, _| {
            Box::pin(async move {
                sqlx::query("SET default_transaction_read_only=on")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("SET statement_timeout='20s'")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("SET lock_timeout='2s'")
                    .execute(&mut *connection)
                    .await?;
                Ok(())
            })
        })
        .connect_with(options)
        .await?)
}

async fn load_market_context(
    store: Option<&PgStore>,
    codes: &[String],
    min_date: NaiveDate,
    max_date: NaiveDate,
) -> Option<LedgerMarketContext> {
    let start = min_date - Duration::days(45);
    let end = max_date + Duration::days(15);

    // Fast path: external HTTP `MarketRead v1` provider (zero SQL pool required).
    if let Some(http) = store.and_then(PgStore::market_read_http_client) {
        let (days_res, bars_res) = tokio::join!(
            http.fetch_trading_days(start, end),
            http.fetch_daily_bars(codes, start, end),
        );
        let open_days = days_res.ok()?;
        let bars_raw = bars_res.ok()?;
        let mut bars_by_code: HashMap<String, HashMap<NaiveDate, LedgerMarketBar>> =
            HashMap::with_capacity(bars_raw.len());
        for (code, day_map) in bars_raw {
            let mut inner: HashMap<NaiveDate, LedgerMarketBar> =
                HashMap::with_capacity(day_map.len());
            for (date, b) in day_map {
                if b.close > 0.0 {
                    let adj_factor = if b.adj_factor.is_finite() && b.adj_factor > 0.0 {
                        b.adj_factor
                    } else {
                        1.0
                    };
                    inner.insert(
                        date,
                        LedgerMarketBar {
                            open: b.open,
                            high: b.high,
                            low: b.low,
                            close: b.close,
                            adj_factor,
                        },
                    );
                }
            }
            bars_by_code.insert(code, inner);
        }
        return Some(LedgerMarketContext {
            open_days,
            bars_by_code,
            brief_by_buy_date: HashMap::new(),
        });
    }

    // Reuse shared read-only RDS pool when invoked from the web server; only open a temporary
    // standalone pool when called offline without `PgStore`.
    let (pool, should_close) = if let Some(st) = store {
        (st.get_market_readonly_pool().await?, false)
    } else {
        let env_file = resolve_source_env_file()?;
        let opts = market_options_with_escape(&env_file, true).ok()?;
        match connect_standalone_readonly_audit(opts).await {
            Ok(p) => (p, true),
            Err(e) => {
                tracing::warn!(error = %e, "ledger audit could not connect to readonly ifind_db; degrading to offline mode");
                return None;
            }
        }
    };

    let profile = store
        .map(PgStore::market_sql_profile)
        .unwrap_or(MarketSqlProfile::IfindLegacy);

    // Run trading days and stock daily concurrently over the shared pool using active SQL profile!
    let days_fut = sqlx::query_scalar::<_, NaiveDate>(profile.trading_days_range_sql())
        .bind(start)
        .bind(end)
        .fetch_all(&pool);

    let bars_fut = sqlx::query(profile.stock_daily_for_codes_sql())
        .bind(codes)
        .bind(start)
        .bind(end + Duration::days(1))
        .fetch_all(&pool);

    let (days_res, bars_res) = tokio::join!(days_fut, bars_fut);
    if should_close {
        pool.close().await;
    }

    let open_days = match days_res {
        Ok(days) => days,
        Err(e) => {
            tracing::warn!(error = %e, "ledger audit tradingdays query failed; degrading to offline mode");
            return None;
        }
    };
    let bar_rows = match bars_res {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(error = %e, "ledger audit stock_daily query failed; degrading to offline mode");
            return None;
        }
    };

    let mut bars_by_code: HashMap<String, HashMap<NaiveDate, LedgerMarketBar>> = HashMap::new();
    for r in bar_rows {
        let Ok(code) = r.try_get::<String, _>("code") else {
            continue;
        };
        let Ok(d) = r.try_get::<NaiveDate, _>("d") else {
            continue;
        };
        let open: f64 = r.try_get("open").unwrap_or(0.0);
        let high: f64 = r.try_get("high").unwrap_or(0.0);
        let low: f64 = r.try_get("low").unwrap_or(0.0);
        let close: f64 = r.try_get("close").unwrap_or(0.0);
        let adj_factor: f64 = r.try_get("adj_factor").unwrap_or(1.0);
        if close > 0.0 {
            bars_by_code.entry(code).or_default().insert(
                d,
                LedgerMarketBar {
                    open,
                    high,
                    low,
                    close,
                    adj_factor,
                },
            );
        }
    }

    Some(LedgerMarketContext {
        open_days,
        bars_by_code,
        brief_by_buy_date: HashMap::new(),
    })
}

/// Optional read-only cross-check against DX's sealed `daily_brief` archive: for each trading day
/// in `[min_date, max_date]`, looks up the *previous* trading day's charter tier & mainline/watchlist
/// pools (zero personal ledger data is written anywhere).
///
/// Batches macro history in 1 scalar query, reuses immutable per-`content_hash` `BriefDayContext`
/// LRU cache, and fetches any cache misses in bounded 8-day chunks with `spawn_blocking` decoding.
async fn load_brief_cross_check(
    store: &PgStore,
    open_days: &[NaiveDate],
    min_date: NaiveDate,
    max_date: NaiveDate,
) -> HashMap<NaiveDate, BriefDayContext> {
    let mut out = HashMap::new();
    let idx_map: HashMap<NaiveDate, usize> =
        open_days.iter().enumerate().map(|(i, &d)| (d, i)).collect();
    let mut prev_dates_needed: Vec<NaiveDate> = open_days
        .iter()
        .copied()
        .filter(|&d| d >= min_date && d <= max_date)
        .filter_map(|d| {
            idx_map
                .get(&d)
                .and_then(|&i| i.checked_sub(1))
                .map(|pi| open_days[pi])
        })
        .collect();
    prev_dates_needed.sort();
    prev_dates_needed.dedup();
    if prev_dates_needed.len() > 60 {
        // Keep cross-check bounded on very long historical exports.
        let keep_from = prev_dates_needed.len() - 60;
        prev_dates_needed = prev_dates_needed.split_off(keep_from);
    }
    if prev_dates_needed.is_empty() {
        return out;
    }

    let max_prev_date = *prev_dates_needed.last().expect("nonempty");
    // 1. Batch scalar metadata probe + single macro-history fetch in parallel (2 tiny queries total!).
    let meta_fut = sqlx::query(
        "SELECT DISTINCT ON (report_date) report_date, content_hash
         FROM daily_brief
         WHERE is_trading_day = true AND report_date = ANY($1)
         ORDER BY report_date DESC, ingested_at DESC",
    )
    .bind(&prev_dates_needed)
    .fetch_all(&store.pool);

    let macro_fut = store.load_recent_macro_history(
        max_prev_date + Duration::days(1),
        prev_dates_needed.len() + 125,
    );

    let (meta_rows_res, all_macro_hist) = tokio::join!(meta_fut, macro_fut);
    let Ok(meta_rows) = meta_rows_res else {
        return out;
    };

    let mut ctx_by_date: HashMap<NaiveDate, BriefDayContext> =
        HashMap::with_capacity(meta_rows.len());
    let mut missing_dates: Vec<NaiveDate> = Vec::new();
    for r in meta_rows {
        let (Ok(rd), Ok(hash)) = (
            r.try_get::<NaiveDate, _>("report_date"),
            r.try_get::<String, _>("content_hash"),
        ) else {
            continue;
        };
        if let Some(hit) = store.audit_brief_ctx_cache.get(&hash) {
            ctx_by_date.insert(rd, hit);
        } else {
            missing_dates.push(rd);
        }
    }

    // 2. Fetch uncached briefs in bounded 8-day batches (avoiding 60-way serial N+1 AND capping RAM),
    //    offloading JSON decode + hash check + domain derivation to `spawn_blocking`.
    if !missing_dates.is_empty() {
        let shared_macro = Arc::new(all_macro_hist);
        for chunk in missing_dates.chunks(8) {
            let Ok(rows) = sqlx::query(
                "SELECT DISTINCT ON (report_date) report_date, content_hash, brief_json
                 FROM daily_brief
                 WHERE is_trading_day = true AND report_date = ANY($1)
                 ORDER BY report_date DESC, ingested_at DESC",
            )
            .bind(chunk)
            .fetch_all(&store.pool)
            .await
            else {
                continue;
            };
            let raw_items: Vec<(NaiveDate, String, serde_json::Value)> = rows
                .into_iter()
                .filter_map(|r| {
                    Some((
                        r.try_get("report_date").ok()?,
                        r.try_get("content_hash").ok()?,
                        r.try_get("brief_json").ok()?,
                    ))
                })
                .collect();
            let macro_ref = shared_macro.clone();
            let policy_for_cross = store.loaded_policy().policy.clone();
            let computed = tokio::task::spawn_blocking(move || {
                let mut batch_out = Vec::with_capacity(raw_items.len());
                for (rd, stored_hash, brief_val) in raw_items {
                    let Ok(brief) = decode_stored_brief_json(brief_val) else {
                        continue;
                    };
                    let Ok(expected) = compute_brief_hash(&brief) else {
                        continue;
                    };
                    if brief.content_hash != stored_hash || expected != stored_hash {
                        continue;
                    }
                    // Strictly exclude `brief.market_session_date` and keep at most 121 prior sessions.
                    let cutoff = macro_ref
                        .partition_point(|s| s.market_session_date < brief.market_session_date);
                    let start = cutoff.saturating_sub(121);
                    let hist_slice = &macro_ref[start..cutoff];
                    let lights = evaluate_macro_lights_with_policy(
                        &brief,
                        hist_slice,
                        &policy_for_cross.macro_lights,
                    );
                    let charter = evaluate_charter_position_tier_with_policy(
                        &brief,
                        Some(&lights),
                        &policy_for_cross,
                    );
                    let wl_codes: HashSet<String> = build_next_day_watchlist_with_policy(
                        &brief,
                        Some(&lights),
                        &policy_for_cross,
                    )
                    .into_iter()
                    .map(|w| w.security_id)
                    .collect();
                    let mut ml_codes = HashSet::new();
                    for b in brief.top_hot_concepts.iter().take(5) {
                        for s in &b.top_stocks {
                            ml_codes.insert(s.security_id.clone());
                        }
                    }
                    batch_out.push((
                        rd,
                        stored_hash,
                        BriefDayContext {
                            charter_tier_code: charter.tier_code.to_string(),
                            charter_label: charter.label.to_string(),
                            mainline_codes: ml_codes,
                            watchlist_codes: wl_codes,
                        },
                    ));
                }
                batch_out
            })
            .await
            .unwrap_or_default();

            for (rd, hash, ctx) in computed {
                store.audit_brief_ctx_cache.insert(hash, ctx.clone());
                ctx_by_date.insert(rd, ctx);
            }
        }
    }

    for &d in open_days {
        if d >= min_date
            && d <= max_date
            && let Some(&i) = idx_map.get(&d)
            && i > 0
            && let Some(ctx) = ctx_by_date.get(&open_days[i - 1])
        {
            out.insert(d, ctx.clone());
        }
    }
    out
}

/// Stateless end-to-end ledger audit service: validates & pre-parses ledger text, fetches read-only
/// market K-lines and optional prior-session `daily_brief` context when available, and runs pure
/// domain charter auditing in a blocking CPU worker.
pub async fn run_ledger_audit_service(
    store: Option<&PgStore>,
    ledger_text: &str,
    opts: &LedgerAuditOptions,
    enrich_market: bool,
) -> Result<LedgerAuditReport> {
    let scope = extract_ledger_market_scope(ledger_text, opts)?;
    let mut market = if enrich_market && let Some(sc) = scope.as_ref() {
        load_market_context(store, &sc.ts_codes, sc.min_date, sc.max_date).await
    } else {
        None
    };
    if let (Some(mkt), Some(st), Some(sc)) = (market.as_mut(), store, scope.as_ref()) {
        mkt.brief_by_buy_date =
            load_brief_cross_check(st, &mkt.open_days, sc.min_date, sc.max_date).await;
    }
    let text_owned = ledger_text.to_string();
    let opts_owned = opts.clone();
    let charter_policy = store
        .map(|st| st.loaded_policy().policy.charter_audit.clone())
        .unwrap_or_default();
    let report = tokio::task::spawn_blocking(move || {
        audit_broker_ledger_with_policy(&text_owned, &opts_owned, market.as_ref(), &charter_policy)
    })
    .await
    .map_err(|_| {
        crate::domain::error::DomainError::new("internal", "audit", "audit worker failed")
    })??;
    Ok(report)
}
