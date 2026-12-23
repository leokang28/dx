//! Read-only upstream market database loaders (`stock_info`, `index_daily`, `stock_daily`, `stock_minute`).
use crate::{
    application::error::Result,
    domain::{
        anomaly::approx_limit_threshold_on,
        market_catalog::{
            CompactDailyBar, IndexDailyBar, SecurityMeta, exchange_for_code,
            official_sw_industry_specs,
        },
        microstructure::{MinuteBar, StockMicrostructure, compute_stock_microstructure},
    },
    infrastructure::market_provider::{MarketReadHttpClient, MarketSqlProfile},
};
use chrono::{Duration, NaiveDate};
use sqlx::{PgPool, Row};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use tokio::sync::Semaphore;

pub(super) async fn load_securities_and_indices(
    mkt_pool: &PgPool,
    profile: MarketSqlProfile,
    bar_start: NaiveDate,
    bar_end: NaiveDate,
) -> Result<(
    Vec<SecurityMeta>,
    HashSet<String>,
    HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
)> {
    let mut idx_codes: Vec<String> = official_sw_industry_specs()
        .into_iter()
        .map(|(c, _, _)| c.to_string())
        .collect();
    for major in [
        "000001.SH",
        "000300.SH",
        "399006.SZ",
        "000680.SH",
        "000688.SH",
        "000852.SH",
        "399303.SZ",
        "000922.CSI",
        "000985.CSI",
    ] {
        idx_codes.push(major.into());
    }

    let sec_fut = sqlx::query(profile.stock_info_all_sql()).fetch_all(mkt_pool);

    let idx_fut = sqlx::query(profile.index_daily_range_sql())
        .bind(&idx_codes)
        .bind(bar_start)
        .bind(bar_end)
        .fetch_all(mkt_pool);

    let (sec_res, idx_res) = tokio::join!(sec_fut, idx_fut);
    let sec_rows = sec_res?;
    let idx_rows = idx_res?;

    let mut securities = Vec::with_capacity(sec_rows.len());
    let mut valid_codes = HashSet::with_capacity(sec_rows.len());
    for row in sec_rows {
        let code: String = row.try_get("code")?;
        if exchange_for_code(&code).is_err() {
            continue;
        }
        valid_codes.insert(code.clone());
        securities.push(SecurityMeta {
            code,
            name: row.try_get("name")?,
            exchange: row.try_get("exchange")?,
            industry: row.try_get("industry")?,
            status: row.try_get("status")?,
            list_date: row.try_get("list_date")?,
            delist_date: row.try_get("delist_date")?,
        });
    }

    let mut index_bars: HashMap<String, HashMap<NaiveDate, IndexDailyBar>> = HashMap::new();
    for row in idx_rows {
        let code: String = row.try_get("code")?;
        let d: NaiveDate = row.try_get("d")?;
        index_bars.entry(code).or_default().insert(
            d,
            IndexDailyBar {
                open: row.try_get("open")?,
                high: row.try_get("high")?,
                low: row.try_get("low")?,
                close: row.try_get("close")?,
                volume: row.try_get("volume")?,
                amount: row.try_get("amount")?,
            },
        );
    }
    Ok((securities, valid_codes, index_bars))
}

pub(super) async fn load_stock_daily_range(
    mkt_pool: &PgPool,
    profile: MarketSqlProfile,
    valid_codes: &HashSet<String>,
    bar_start: NaiveDate,
    bar_end: NaiveDate,
) -> Result<HashMap<String, HashMap<NaiveDate, CompactDailyBar>>> {
    let mut windows = Vec::new();
    let mut cur_d = bar_start;
    while cur_d < bar_end {
        let nxt_d = (cur_d + Duration::days(15)).min(bar_end);
        windows.push((cur_d, nxt_d));
        cur_d = nxt_d;
    }

    let sem = Arc::new(Semaphore::new(4));
    let mut join_set = tokio::task::JoinSet::new();
    let window_sql = profile.stock_daily_window_sql();
    for (w_start, w_end) in windows {
        let pool_c = mkt_pool.clone();
        let sem_c = sem.clone();
        join_set.spawn(async move {
            let _permit = sem_c.acquire_owned().await;
            sqlx::query(window_sql)
                .bind(w_start)
                .bind(w_end)
                .fetch_all(&pool_c)
                .await
        });
    }

    let mut bars_by_sec: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> =
        HashMap::with_capacity(valid_codes.len());
    while let Some(res) = join_set.join_next().await {
        let rows = res.map_err(|_| {
            crate::domain::error::DomainError::new(
                "internal",
                "stock_daily",
                "stock_daily loader task failed",
            )
        })??;
        for row in rows {
            let code: String = row.try_get("code")?;
            if !valid_codes.contains(&code) {
                continue;
            }
            let d: NaiveDate = row.try_get("d")?;
            bars_by_sec.entry(code).or_default().insert(
                d,
                CompactDailyBar {
                    open: row.try_get("open")?,
                    high: row.try_get("high")?,
                    low: row.try_get("low")?,
                    close: row.try_get("close")?,
                    adj_factor: row.try_get("adj_factor")?,
                    volume: row.try_get("volume")?,
                    amount: row.try_get("amount")?,
                    turnover: row.try_get("turnover")?,
                    float_cap_cny: row.try_get("float_cap_cny")?,
                },
            );
        }
    }
    Ok(bars_by_sec)
}

pub(super) async fn load_day_microstructures(
    mkt_pool: &PgPool,
    profile: MarketSqlProfile,
    http_client: Option<&MarketReadHttpClient>,
    market_session_date: NaiveDate,
    prev_session: NaiveDate,
    securities: &[SecurityMeta],
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
) -> HashMap<String, StockMicrostructure> {
    struct CandMeta {
        adj_factor: f64,
        prev_ac: f64,
        lim_th: f64,
        is_lu: bool,
        is_one_word: bool,
        priority: u8,
        amount: f64,
    }
    let mut out = HashMap::new();
    let mut cand_meta: HashMap<String, CandMeta> = HashMap::new();
    let mut by_amt: Vec<(String, f64, CandMeta)> = Vec::new();
    for m in securities {
        let Some(mp) = bars_by_sec.get(&m.code) else {
            continue;
        };
        let Some(cur) = mp.get(&market_session_date).filter(|b| b.is_traded()) else {
            continue;
        };
        let (Some(ac_now), Some(prev_ac)) = (
            cur.adj_close(),
            mp.get(&prev_session).and_then(|b| b.adj_close()),
        ) else {
            continue;
        };
        let lim_th = approx_limit_threshold_on(&m.code, &m.name, market_session_date);
        let is_st = m.name.contains("ST");
        let dret = (ac_now / prev_ac) - 1.0;
        let is_lu = dret.is_finite() && dret >= lim_th;
        let touched = cur.high.is_finite()
            && cur.high > 0.0
            && cur.adj_factor.is_finite()
            && cur.adj_factor > 0.0
            && ((cur.high * cur.adj_factor / prev_ac) - 1.0) >= lim_th;
        let is_one_word = is_lu
            && !is_st
            && cur
                .adj_open()
                .is_some_and(|o| ((o / prev_ac) - 1.0) >= lim_th - 0.005)
            && cur.low.is_finite()
            && cur.low > 0.0
            && cur.adj_factor.is_finite()
            && cur.adj_factor > 0.0
            && ((cur.low * cur.adj_factor / prev_ac) - 1.0) >= lim_th - 0.015;
        let priority = if is_lu && !is_one_word {
            0
        } else if is_lu {
            1
        } else if touched {
            2
        } else {
            3
        };
        let meta = CandMeta {
            adj_factor: cur.adj_factor,
            prev_ac,
            lim_th,
            is_lu,
            is_one_word,
            priority,
            amount: if cur.amount.is_finite() && cur.amount > 0.0 {
                cur.amount
            } else {
                0.0
            },
        };
        if !is_st && (is_lu || touched) {
            cand_meta.insert(m.code.clone(), meta);
        } else if cur.amount.is_finite() && cur.amount > 0.0 {
            by_amt.push((m.code.clone(), cur.amount, meta));
        }
    }
    by_amt.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (code, _, meta) in by_amt.into_iter().take(50) {
        cand_meta.entry(code).or_insert(meta);
    }
    let mut cand_codes: Vec<String> = cand_meta.keys().cloned().collect();
    // Prioritize actionable turnover limit-ups -> one-word limit-ups -> touched broken -> high amount
    // rather than alphabetical code order (which silently dropped 300/60/688/920 on >240 limit-up days).
    cand_codes.sort_by(|a, b| {
        let ma = &cand_meta[a];
        let mb = &cand_meta[b];
        ma.priority
            .cmp(&mb.priority)
            .then_with(|| mb.amount.total_cmp(&ma.amount))
            .then_with(|| a.cmp(b))
    });
    const MAX_MINUTE_CANDIDATES: usize = 960;
    if cand_codes.len() > MAX_MINUTE_CANDIDATES {
        tracing::warn!(
            session = %market_session_date,
            total_candidates = cand_codes.len(),
            cap = MAX_MINUTE_CANDIDATES,
            "stock_minute candidate list capped after priority sort"
        );
        cand_codes.truncate(MAX_MINUTE_CANDIDATES);
    }
    if cand_codes.is_empty() {
        return out;
    }

    let t_start = market_session_date
        .and_hms_opt(9, 25, 0)
        .expect("valid start");
    let t_end = market_session_date
        .and_hms_opt(15, 5, 0)
        .expect("valid end");
    let mut total_extracted = 0usize;
    let sem = Arc::new(Semaphore::new(4));
    if let Some(http) = http_client {
        let mut join_set = tokio::task::JoinSet::new();
        for chunk in cand_codes.chunks(240) {
            let http_c = http.clone();
            let sem_c = sem.clone();
            let chunk_vec: Vec<String> = chunk.to_vec();
            let batch_len = chunk_vec.len();
            join_set.spawn(async move {
                let _permit = sem_c.acquire_owned().await;
                let res = http_c
                    .fetch_minute_bars(market_session_date, &chunk_vec)
                    .await;
                (batch_len, res)
            });
        }
        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok((_, Ok(by_code))) => {
                    for (code, mbars) in by_code {
                        if let Some(cm) = cand_meta.get(&code)
                            && let Some(ms) = compute_stock_microstructure(
                                &mbars,
                                cm.adj_factor,
                                cm.prev_ac,
                                cm.lim_th,
                                cm.is_lu,
                                cm.is_one_word,
                            )
                        {
                            out.insert(code, ms);
                            total_extracted += 1;
                        }
                    }
                }
                Ok((batch_len, Err(e))) => {
                    tracing::warn!(
                        session = %market_session_date,
                        batch_len,
                        error = %e,
                        "HTTP MarketRead v1 minute batch lookup failed; continuing remaining batches"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        session = %market_session_date,
                        error = %e,
                        "HTTP MarketRead v1 minute task failed"
                    );
                }
            }
        }
        tracing::debug!(
            session = %market_session_date,
            candidates = cand_codes.len(),
            extracted = total_extracted,
            "extracted post-close MarketRead v1 microstructure"
        );
        return out;
    }

    let mut join_set = tokio::task::JoinSet::new();
    for chunk in cand_codes.chunks(240) {
        let pool_c = mkt_pool.clone();
        let sem_c = sem.clone();
        let chunk_vec: Vec<String> = chunk.to_vec();
        let batch_len = chunk_vec.len();
        let minute_sql = profile.stock_minute_day_sql();
        join_set.spawn(async move {
            let _permit = sem_c.acquire_owned().await;
            let res = sqlx::query(minute_sql)
                .bind(&chunk_vec)
                .bind(t_start)
                .bind(t_end)
                .fetch_all(&pool_c)
                .await;
            (batch_len, res)
        });
    }
    while let Some(joined) = join_set.join_next().await {
        match joined {
            Ok((batch_len, Ok(mrows))) => {
                let mut by_code: HashMap<String, Vec<MinuteBar>> =
                    HashMap::with_capacity(batch_len);
                for r in mrows {
                    let Ok(code) = r.try_get::<String, _>("code") else {
                        continue;
                    };
                    let min_of_day = r
                        .try_get::<i32, _>("min_of_day")
                        .unwrap_or(0)
                        .clamp(0, 1440) as u16;
                    by_code.entry(code).or_default().push(MinuteBar {
                        minute_of_day: min_of_day,
                        open: r.try_get("open").unwrap_or(0.0),
                        high: r.try_get("high").unwrap_or(0.0),
                        low: r.try_get("low").unwrap_or(0.0),
                        close: r.try_get("close").unwrap_or(0.0),
                        amount: r.try_get("amount").unwrap_or(0.0),
                    });
                }
                for (code, mbars) in by_code {
                    if let Some(cm) = cand_meta.get(&code)
                        && let Some(ms) = compute_stock_microstructure(
                            &mbars,
                            cm.adj_factor,
                            cm.prev_ac,
                            cm.lim_th,
                            cm.is_lu,
                            cm.is_one_word,
                        )
                    {
                        out.insert(code, ms);
                        total_extracted += 1;
                    }
                }
            }
            Ok((batch_len, Err(e))) => {
                tracing::warn!(
                    session = %market_session_date,
                    batch_len,
                    error = %e,
                    "stock_minute microstructure batch lookup failed; continuing remaining batches"
                );
            }
            Err(e) => {
                tracing::warn!(
                    session = %market_session_date,
                    error = %e,
                    "stock_minute microstructure task failed"
                );
            }
        }
    }
    tracing::debug!(
        session = %market_session_date,
        candidates = cand_codes.len(),
        extracted = total_extracted,
        "extracted post-close stock_minute microstructure"
    );
    out
}
