//! Live 2026 Stock Search & Single-Stock X-Ray (60d K-line, Fine-Grained CLS Concepts,
//! Recent Authoritative CLS News Timeline, and Mainline Brief Appearances).
//!
//! Strictly read-only on upstream `EXTERNAL_DB` (`ifind_db`) and `news-feed-service (18040)`.
use super::{knowledge_gateway::NewsFeedClient, source_database::market_options, store::PgStore};
use crate::{
    application::error::{AppError, Result},
    domain::{
        anomaly::{
            StockAnomalyMonitor, approx_limit_threshold, benchmark_for_stock, compute_stock_anomaly,
        },
        error::DomainError,
        market_catalog::{ConceptMemberInfo, exchange_for_code},
        news_enrichment::is_recap_or_digest_title,
    },
};
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use serde::Serialize;
use sqlx::{
    PgPool, Row,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

fn round6(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 1_000_000.0).round() / 1_000_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

fn round_opt(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite()).map(round6)
}

fn resolve_source_env_file() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("DX_SOURCE_ENV_FILE") {
        let pb = PathBuf::from(p.trim());
        if pb.is_file() {
            return Some(pb);
        }
    }
    for candidate in ["/run/dx/source.env", ".env"] {
        let pb = PathBuf::from(candidate);
        if pb.is_file() {
            return Some(pb);
        }
    }
    None
}

async fn connect_readonly_xray(options: PgConnectOptions) -> Result<PgPool> {
    Ok(PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(8))
        .after_connect(|connection, _| {
            Box::pin(async move {
                sqlx::query("SET default_transaction_read_only=on")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("SET statement_timeout='15s'")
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

struct StoredClsBoard {
    board_code: String,
    board_name: String,
    members: Vec<ConceptMemberInfo>,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockSearchHit {
    pub security_id: String,
    pub security_name: String,
    pub industry: String,
    pub core_concepts: Vec<String>,
    pub concept_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockConceptMembership {
    pub board_code: String,
    pub board_name: String,
    pub is_core: bool,
    pub weight: i32,
    pub assoc_desc: String,
    pub member_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockKlinePoint {
    pub session_date: NaiveDate,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: i64,
    pub amount_billion_cny: f64,
    pub turnover: Option<f64>,
    pub daily_ret: Option<f64>,
    pub ma5: Option<f64>,
    pub ma20: Option<f64>,
    pub is_limit_up_approx: bool,
    pub news_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockNewsItem {
    pub public_id: String,
    pub published_at: DateTime<Utc>,
    pub published_at_shanghai: String,
    pub session_date: NaiveDate,
    pub level: String,
    pub primary_topic: String,
    pub title: String,
    pub content_excerpt: String,
    pub is_recap: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockMainlineHit {
    pub report_date: NaiveDate,
    pub board_code: String,
    pub board_name: String,
    pub board_rank: usize,
    pub heat_score: Option<f64>,
    pub daily_ret: Option<f64>,
    pub ret_5d: Option<f64>,
    pub amount_billion_cny: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockXrayResponse {
    pub security_id: String,
    pub security_name: String,
    pub industry: String,
    pub exchange: String,
    pub latest_session: Option<NaiveDate>,
    pub latest_close: Option<f64>,
    pub daily_ret: Option<f64>,
    pub ret_5d: Option<f64>,
    pub ret_20d: Option<f64>,
    pub amount_billion_cny: Option<f64>,
    pub amount_ratio_20d: Option<f64>,
    pub turnover: Option<f64>,
    pub kline_available: bool,
    pub streak_days: usize,
    pub touched_limit_up_broken: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anomaly: Option<StockAnomalyMonitor>,
    pub kline_bars: Vec<StockKlinePoint>,
    pub concepts: Vec<StockConceptMembership>,
    pub news_items: Vec<StockNewsItem>,
    pub mainline_hits: Vec<StockMainlineHit>,
}

fn finite_median(vals: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = vals.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let m = v.len();
    Some(if m % 2 == 1 {
        v[m / 2]
    } else {
        0.5 * (v[m / 2 - 1] + v[m / 2])
    })
}

async fn load_fine_grained_boards(pool: &PgPool) -> Result<Vec<StoredClsBoard>> {
    let rows = sqlx::query(
        "SELECT board_code, board_name, members
         FROM cls_concept_board
         WHERE is_thematic_concept AND member_count BETWEEN 3 AND 400
         ORDER BY board_code",
    )
    .fetch_all(pool)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let members: Vec<ConceptMemberInfo> = serde_json::from_value(row.try_get("members")?)
            .map_err(|_| {
                DomainError::new(
                    "invariant_violation",
                    "cls_concept_board",
                    "invalid CLS members JSON",
                )
            })?;
        out.push(StoredClsBoard {
            board_code: row.try_get("board_code")?,
            board_name: row.try_get("board_name")?,
            members,
        });
    }
    Ok(out)
}

async fn query_upstream_stock_info(
    env_file: &Path,
    q_or_code: &str,
    limit: i64,
) -> Option<Vec<(String, String, String)>> {
    let opts = market_options(env_file).ok()?;
    let mkt = connect_readonly_xray(opts).await.ok()?;
    let like = format!("%{}%", q_or_code.trim());
    let rows = sqlx::query(
        "SELECT code, coalesce(name, '') AS name, coalesce(industry, '') AS industry
         FROM public.stock_info
         WHERE code ILIKE $1 OR name ILIKE $1
         ORDER BY CASE WHEN code = $2 OR name = $2 THEN 0 ELSE 1 END, code
         LIMIT $3",
    )
    .bind(&like)
    .bind(q_or_code.trim())
    .bind(limit)
    .fetch_all(&mkt)
    .await
    .ok()?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let code: String = r.try_get("code").ok()?;
        if exchange_for_code(&code).is_err() {
            continue;
        }
        let name: String = r.try_get("name").ok()?;
        let industry: String = r.try_get("industry").ok()?;
        out.push((code, name, industry));
    }
    Some(out)
}

impl PgStore {
    /// Search A-share stocks by code prefix or Chinese name (merges CLS concept catalog + read-only stock_info).
    pub async fn search_stocks(&self, q: &str, limit: usize) -> Result<Vec<StockSearchHit>> {
        let needle = q.trim();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let cap = limit.clamp(1, 30);
        let needle_upper = needle.to_ascii_uppercase();
        let boards = load_fine_grained_boards(&self.pool).await?;

        struct SearchEntry {
            name: String,
            industry: String,
            concepts: Vec<(bool, String)>,
        }

        // Index matching stocks from fine-grained CLS concepts first (0ms upstream call).
        let mut by_code: HashMap<String, SearchEntry> = HashMap::new();
        for b in &boards {
            for m in &b.members {
                let code_hit = m.code.to_ascii_uppercase().contains(&needle_upper);
                let name_hit = m.name.contains(needle);
                if code_hit || name_hit {
                    let entry = by_code
                        .entry(m.code.clone())
                        .or_insert_with(|| SearchEntry {
                            name: m.name.clone(),
                            industry: String::new(),
                            concepts: Vec::new(),
                        });
                    entry.concepts.push((m.is_core, b.board_name.clone()));
                }
            }
        }

        // Only fall back to remote upstream `stock_info` if local CLS catalog has < 3 hits.
        if by_code.len() < 3
            && let Some(env_file) = resolve_source_env_file()
            && let Some(up_rows) = query_upstream_stock_info(&env_file, needle, cap as i64).await
        {
            for (code, name, ind) in up_rows {
                let entry = by_code.entry(code).or_insert_with(|| SearchEntry {
                    name: name.clone(),
                    industry: ind.clone(),
                    concepts: Vec::new(),
                });
                if entry.name.is_empty() {
                    entry.name = name;
                }
                if entry.industry.is_empty() {
                    entry.industry = ind;
                }
            }
        }

        let mut hits: Vec<StockSearchHit> = by_code
            .into_iter()
            .map(|(code, mut entry)| {
                entry
                    .concepts
                    .sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                let mut seen = HashSet::new();
                let mut core_concepts = Vec::new();
                for (_, bn) in &entry.concepts {
                    if seen.insert(bn.clone()) && core_concepts.len() < 4 {
                        core_concepts.push(bn.clone());
                    }
                }
                StockSearchHit {
                    security_id: code,
                    security_name: entry.name,
                    industry: entry.industry,
                    core_concepts,
                    concept_count: seen.len(),
                }
            })
            .collect();

        hits.sort_by(|a, b| {
            let exact_a = usize::from(
                !(a.security_name == needle
                    || a.security_id.eq_ignore_ascii_case(needle)
                    || a.security_id.starts_with(&needle_upper)),
            );
            let exact_b = usize::from(
                !(b.security_name == needle
                    || b.security_id.eq_ignore_ascii_case(needle)
                    || b.security_id.starts_with(&needle_upper)),
            );
            exact_a
                .cmp(&exact_b)
                .then_with(|| b.concept_count.cmp(&a.concept_count))
                .then_with(|| a.security_id.cmp(&b.security_id))
        });
        hits.truncate(cap);
        Ok(hits)
    }

    /// Single-stock X-Ray: 30-120d live post-close K-lines + fine-grained CLS concepts + recent CLS news + mainline hits.
    pub async fn get_stock_xray(
        &self,
        symbol_or_name: &str,
        days: usize,
    ) -> Result<StockXrayResponse> {
        let raw = symbol_or_name.trim();
        if raw.is_empty() {
            return Err(DomainError::invalid("symbol", "symbol cannot be empty").into());
        }
        let window_days = days.clamp(20, 120);
        let raw_upper = raw.to_ascii_uppercase();
        let boards = load_fine_grained_boards(&self.pool).await?;

        // Resolve canonical `code` + `name` from CLS boards first, then upstream `stock_info`.
        let mut resolved_code: Option<String> = None;
        let mut resolved_name = String::new();
        let mut resolved_industry = String::new();

        for b in &boards {
            for m in &b.members {
                if m.code.eq_ignore_ascii_case(raw)
                    || m.code.starts_with(&format!("{raw_upper}."))
                    || m.name == raw
                {
                    resolved_code = Some(m.code.clone());
                    resolved_name = m.name.clone();
                    break;
                }
            }
            if resolved_code.is_some() {
                break;
            }
        }

        let env_file = resolve_source_env_file();
        // Reuse ONE read-only RDS pool for both `stock_info` and `stock_daily`.
        let mkt_pool = match env_file.as_ref().and_then(|ef| market_options(ef).ok()) {
            Some(opts) => connect_readonly_xray(opts).await.ok(),
            None => None,
        };
        if let Some(ref mkt) = mkt_pool {
            let lookup = resolved_code.as_deref().unwrap_or(raw);
            let like = format!("%{lookup}%");
            if let Ok(rows) = sqlx::query(
                "SELECT code, coalesce(name, '') AS name, coalesce(industry, '') AS industry
                 FROM public.stock_info
                 WHERE code = $1 OR name = $1 OR code ILIKE $2 OR name ILIKE $2
                 ORDER BY CASE WHEN code = $1 OR name = $1 THEN 0 ELSE 1 END, code
                 LIMIT 3",
            )
            .bind(lookup)
            .bind(&like)
            .fetch_all(mkt)
            .await
                && let Some(r) = rows.into_iter().next()
                && let Ok(code) = r.try_get::<String, _>("code")
                && exchange_for_code(&code).is_ok()
            {
                if resolved_code.is_none() {
                    resolved_code = Some(code);
                }
                if let Ok(name) = r.try_get::<String, _>("name")
                    && !name.is_empty()
                {
                    resolved_name = name;
                }
                resolved_industry = r.try_get::<String, _>("industry").unwrap_or_default();
            }
        }

        let security_id = resolved_code.ok_or(AppError::NotFound)?;
        let exchange = security_id
            .rsplit_once('.')
            .map(|(_, ex)| ex.to_string())
            .unwrap_or_default();

        // 1. Collect all fine-grained CLS concept memberships for this stock.
        let mut concepts = Vec::new();
        for b in &boards {
            if let Some(m) = b.members.iter().find(|m| m.code == security_id) {
                if resolved_name.is_empty() {
                    resolved_name = m.name.clone();
                }
                concepts.push(StockConceptMembership {
                    board_code: b.board_code.clone(),
                    board_name: b.board_name.clone(),
                    is_core: m.is_core,
                    weight: m.weight,
                    assoc_desc: m.assoc_desc.clone(),
                    member_count: b.members.len(),
                });
            }
        }
        concepts.sort_by(|a, b| {
            b.is_core
                .cmp(&a.is_core)
                .then_with(|| b.weight.cmp(&a.weight))
                .then_with(|| a.member_count.cmp(&b.member_count))
                .then_with(|| a.board_name.cmp(&b.board_name))
        });

        // 2-4. Run news-feed-service lookup, RDS single-stock K-lines, and local mainline_hits in PARALLEL!
        let now_utc = Utc::now();
        let today_sh = now_utc
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        let news_from = now_utc - Duration::days((window_days as i64).max(60) * 2);

        let news_fut = async {
            let mut out = Vec::new();
            if !resolved_name.is_empty()
                && let Some(feed) = NewsFeedClient::from_env()
                && let Ok(raw_news) = feed
                    .search_by_keyword(&resolved_name, news_from, now_utc, 50)
                    .await
            {
                let mut seen_pub = HashSet::new();
                for art in raw_news {
                    if !seen_pub.insert(art.public_id.clone()) {
                        continue;
                    }
                    let Ok(pub_dt) = art.published_at.parse::<DateTime<Utc>>() else {
                        continue;
                    };
                    let pub_sh = pub_dt.with_timezone(&chrono_tz::Asia::Shanghai);
                    let session_date = pub_sh.date_naive();
                    let title_trim: String = art.title.trim().chars().take(160).collect();
                    let excerpt: String = art.content.trim().chars().take(260).collect();
                    let is_recap = is_recap_or_digest_title(&title_trim);
                    let lvl = if art.level.eq_ignore_ascii_case("A")
                        || art.level.eq_ignore_ascii_case("B")
                    {
                        "B".to_string()
                    } else {
                        "C".to_string()
                    };
                    out.push(StockNewsItem {
                        public_id: art.public_id,
                        published_at: pub_dt,
                        published_at_shanghai: pub_sh.format("%Y-%m-%d %H:%M:%S").to_string(),
                        session_date,
                        level: lvl,
                        primary_topic: art.primary_topic,
                        title: title_trim,
                        content_excerpt: excerpt,
                        is_recap,
                    });
                }
                out.sort_by(|a, b| {
                    a.is_recap
                        .cmp(&b.is_recap)
                        .then_with(|| b.published_at.cmp(&a.published_at))
                });
                out.truncate(35);
            }
            out
        };

        let kline_fut = async {
            let Some(ref mkt) = mkt_pool else {
                return Vec::new();
            };
            let fetch_calendar_days = (window_days as i64) * 2 + 50;
            let start_d = today_sh - Duration::days(fetch_calendar_days);
            let end_d = today_sh + Duration::days(1);
            sqlx::query(
                "SELECT time::date AS d,
                        coalesce(open, 0.0)::float8 AS open,
                        coalesce(high, 0.0)::float8 AS high,
                        coalesce(low, 0.0)::float8 AS low,
                        coalesce(close, 0.0)::float8 AS close,
                        coalesce(adj_factor, 1.0)::float8 AS adj_factor,
                        coalesce(volume, 0)::bigint AS volume,
                        coalesce(amount, 0.0)::float8 AS amount,
                        turnover::float8 AS turnover
                 FROM public.stock_daily
                 WHERE code = $1 AND time >= $2::timestamp AND time < $3::timestamp
                 ORDER BY time ASC",
            )
            .bind(&security_id)
            .bind(start_d)
            .bind(end_d)
            .fetch_all(mkt)
            .await
            .unwrap_or_default()
        };

        let hits_fut = async {
            sqlx::query(
                "WITH latest AS (
                    SELECT DISTINCT ON (report_date) report_date, rotation_summary
                    FROM daily_brief
                    ORDER BY report_date DESC, ingested_at DESC
                    LIMIT 30
                 )
                 SELECT l.report_date,
                        b->>'board_code' AS board_code,
                        b->>'board_name' AS board_name,
                        coalesce((b->>'rank')::int, 0) AS board_rank,
                        (b->>'heat_score')::float8 AS heat_score,
                        (s->>'daily_ret')::float8 AS daily_ret,
                        (s->>'ret_5d')::float8 AS ret_5d,
                        coalesce((s->>'amount_billion_cny')::float8, 0.0) AS amount_billion_cny
                 FROM latest l,
                      jsonb_array_elements(l.rotation_summary) AS b,
                      jsonb_array_elements(coalesce(b->'top_stocks', '[]'::jsonb)) AS s
                 WHERE s->>'security_id' = $1
                 ORDER BY l.report_date DESC, board_rank ASC
                 LIMIT 24",
            )
            .bind(&security_id)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default()
        };

        let (bench_code, _) = benchmark_for_stock(&security_id);
        let bench_fut = async {
            let Some(ref mkt) = mkt_pool else {
                return HashMap::new();
            };
            let fetch_calendar_days = (window_days as i64) * 2 + 65;
            let start_d = today_sh - Duration::days(fetch_calendar_days);
            let end_d = today_sh + Duration::days(1);
            let rows = sqlx::query(
                "SELECT time::date AS d, coalesce(close, 0.0)::float8 AS close
                 FROM public.index_daily
                 WHERE code = $1 AND time >= $2::timestamp AND time < $3::timestamp
                 ORDER BY time ASC",
            )
            .bind(bench_code)
            .bind(start_d)
            .bind(end_d)
            .fetch_all(mkt)
            .await
            .unwrap_or_default();
            let mut mp = HashMap::with_capacity(rows.len());
            for r in rows {
                if let (Ok(d), Ok(c)) =
                    (r.try_get::<NaiveDate, _>("d"), r.try_get::<f64, _>("close"))
                    && c.is_finite()
                    && c > 0.0
                {
                    mp.insert(d, c);
                }
            }
            mp
        };

        let (news_items, kline_rows, bench_map, hit_rows) =
            tokio::join!(news_fut, kline_fut, bench_fut, hits_fut);

        let mut kline_bars = Vec::new();
        let mut kline_available = false;
        let mut streak_days = 0usize;
        let mut touched_limit_up_broken = false;
        let mut anomaly = None;
        let mut latest_session = None;
        let mut latest_close = None;
        let mut latest_daily_ret = None;
        let mut latest_ret_5d = None;
        let mut latest_ret_20d = None;
        let mut latest_amt_yi = None;
        let mut latest_ar20 = None;
        let mut latest_turnover = None;

        if !kline_rows.is_empty() {
            struct RawBar {
                d: NaiveDate,
                open: f64,
                high: f64,
                low: f64,
                close: f64,
                adj_close: f64,
                volume: i64,
                amount: f64,
                turnover: Option<f64>,
            }
            let mut raw_bars = Vec::with_capacity(kline_rows.len());
            for r in kline_rows {
                let d: NaiveDate = r.try_get("d")?;
                let close: f64 = r.try_get("close")?;
                let volume: i64 = r.try_get("volume")?;
                if !close.is_finite() || close <= 0.0 || volume <= 0 {
                    continue;
                }
                let af: f64 = r.try_get("adj_factor")?;
                let adj_close = if af.is_finite() && af > 0.0 {
                    close * af
                } else {
                    close
                };
                let open: f64 = r.try_get("open")?;
                let high: f64 = r.try_get("high")?;
                let low: f64 = r.try_get("low")?;
                let amount: f64 = r.try_get("amount")?;
                let turnover: Option<f64> = r.try_get("turnover")?;
                raw_bars.push(RawBar {
                    d,
                    open: if open.is_finite() && open > 0.0 {
                        open
                    } else {
                        close
                    },
                    high: if high.is_finite() && high > 0.0 {
                        high
                    } else {
                        close
                    },
                    low: if low.is_finite() && low > 0.0 {
                        low
                    } else {
                        close
                    },
                    close,
                    adj_close,
                    volume,
                    amount: if amount.is_finite() && amount > 0.0 {
                        amount
                    } else {
                        0.0
                    },
                    turnover: turnover.filter(|x| x.is_finite() && *x >= 0.0),
                });
            }

            if !raw_bars.is_empty() {
                kline_available = true;
                let lim_th = approx_limit_threshold(&security_id, &resolved_name);
                let total = raw_bars.len();
                let keep_from = total.saturating_sub(window_days);
                let mut all_points = Vec::with_capacity(total - keep_from);
                for i in keep_from..total {
                    let b = &raw_bars[i];
                    let dret = if i > 0 && raw_bars[i - 1].adj_close > 0.0 {
                        let r = (b.adj_close / raw_bars[i - 1].adj_close) - 1.0;
                        if r.is_finite() && r > -0.5 && r < 2.0 {
                            Some(r)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let ma_k = |k: usize| -> Option<f64> {
                        if i + 1 < k {
                            return None;
                        }
                        let sum: f64 = raw_bars[i + 1 - k..=i].iter().map(|x| x.close).sum();
                        Some(sum / (k as f64))
                    };
                    all_points.push(StockKlinePoint {
                        session_date: b.d,
                        open: round6(b.open),
                        high: round6(b.high),
                        low: round6(b.low),
                        close: round6(b.close),
                        volume: b.volume,
                        amount_billion_cny: round6(b.amount / 1e8),
                        turnover: round_opt(b.turnover),
                        daily_ret: round_opt(dret),
                        ma5: round_opt(ma_k(5)),
                        ma20: round_opt(ma_k(20)),
                        is_limit_up_approx: dret.is_some_and(|r| r >= lim_th),
                        news_count: 0,
                    });
                }
                let last_i = total - 1;
                let last = &raw_bars[last_i];
                latest_session = Some(last.d);
                latest_close = Some(round6(last.close));
                latest_daily_ret = all_points.last().and_then(|p| p.daily_ret);

                // Consecutive limit-up streak & broken-board detection on latest session
                let mut p = last_i;
                while p > 0 && raw_bars[p - 1].adj_close > 0.0 {
                    let r = (raw_bars[p].adj_close / raw_bars[p - 1].adj_close) - 1.0;
                    if r.is_finite() && r >= lim_th {
                        streak_days += 1;
                        p -= 1;
                    } else {
                        break;
                    }
                }
                if streak_days == 0 && last_i > 0 && raw_bars[last_i - 1].adj_close > 0.0 {
                    let af = if last.close > 0.0 {
                        last.adj_close / last.close
                    } else {
                        1.0
                    };
                    let high_ret = ((last.high * af) / raw_bars[last_i - 1].adj_close) - 1.0;
                    if high_ret.is_finite() && high_ret >= lim_th {
                        touched_limit_up_broken = true;
                    }
                }

                // 10-day (+100%) / 30-day (+200%) severe abnormal fluctuation monitor
                let s_at = |k: usize| -> Option<f64> {
                    if last_i < k {
                        None
                    } else {
                        Some(raw_bars[last_i - k].adj_close)
                    }
                };
                let b_at = |k: usize| -> Option<f64> {
                    if last_i < k {
                        None
                    } else {
                        bench_map.get(&raw_bars[last_i - k].d).copied()
                    }
                };
                anomaly = Some(compute_stock_anomaly(
                    &security_id,
                    &resolved_name,
                    last.adj_close,
                    s_at(9),
                    s_at(10),
                    s_at(29),
                    s_at(30),
                    b_at(0),
                    b_at(9),
                    b_at(10),
                    b_at(29),
                    b_at(30),
                ));
                if last_i >= 5 && raw_bars[last_i - 5].adj_close > 0.0 {
                    latest_ret_5d = round_opt(Some(
                        (last.adj_close / raw_bars[last_i - 5].adj_close) - 1.0,
                    ));
                }
                if last_i >= 20 && raw_bars[last_i - 20].adj_close > 0.0 {
                    latest_ret_20d = round_opt(Some(
                        (last.adj_close / raw_bars[last_i - 20].adj_close) - 1.0,
                    ));
                }
                latest_amt_yi = Some(round6(last.amount / 1e8));
                latest_turnover = round_opt(last.turnover);
                let hist_start = last_i.saturating_sub(20);
                let hist_amts: Vec<f64> = raw_bars[hist_start..last_i]
                    .iter()
                    .map(|x| x.amount)
                    .filter(|&a| a > 0.0)
                    .collect();
                if hist_amts.len() >= 10
                    && let Some(med) = finite_median(&hist_amts)
                    && med > 0.0
                {
                    latest_ar20 = round_opt(Some(last.amount / med));
                }
                kline_bars = all_points;
            }
        }

        let mut mainline_hits = Vec::with_capacity(hit_rows.len());
        for r in hit_rows {
            if let (Ok(report_date), Ok(board_code), Ok(board_name)) = (
                r.try_get::<NaiveDate, _>("report_date"),
                r.try_get::<String, _>("board_code"),
                r.try_get::<String, _>("board_name"),
            ) {
                mainline_hits.push(StockMainlineHit {
                    report_date,
                    board_code,
                    board_name,
                    board_rank: r.try_get::<i32, _>("board_rank").unwrap_or(0).max(0) as usize,
                    heat_score: round_opt(r.try_get::<Option<f64>, _>("heat_score").ok().flatten()),
                    daily_ret: round_opt(r.try_get::<Option<f64>, _>("daily_ret").ok().flatten()),
                    ret_5d: round_opt(r.try_get::<Option<f64>, _>("ret_5d").ok().flatten()),
                    amount_billion_cny: round6(
                        r.try_get::<f64, _>("amount_billion_cny").unwrap_or(0.0),
                    ),
                });
            }
        }

        // Attach post-15:00 news markers onto the next available trading session date if needed
        if !kline_bars.is_empty() {
            let kline_dates: Vec<NaiveDate> = kline_bars.iter().map(|b| b.session_date).collect();
            let mut pin_counts: HashMap<NaiveDate, usize> = HashMap::new();
            for n in &news_items {
                if n.is_recap {
                    continue;
                }
                let pub_sh = n.published_at.with_timezone(&chrono_tz::Asia::Shanghai);
                let target_d = if pub_sh.hour() >= 15 {
                    kline_dates
                        .iter()
                        .copied()
                        .find(|&d| d > n.session_date)
                        .unwrap_or(n.session_date)
                } else {
                    kline_dates
                        .iter()
                        .copied()
                        .find(|&d| d >= n.session_date)
                        .unwrap_or(n.session_date)
                };
                *pin_counts.entry(target_d).or_insert(0) += 1;
            }
            for bar in &mut kline_bars {
                bar.news_count = pin_counts.get(&bar.session_date).copied().unwrap_or(0);
            }
        }

        Ok(StockXrayResponse {
            security_id,
            security_name: resolved_name,
            industry: resolved_industry,
            exchange,
            latest_session,
            latest_close,
            daily_ret: latest_daily_ret,
            ret_5d: latest_ret_5d,
            ret_20d: latest_ret_20d,
            amount_billion_cny: latest_amt_yi,
            amount_ratio_20d: latest_ar20,
            turnover: latest_turnover,
            kline_available,
            streak_days,
            touched_limit_up_broken,
            anomaly,
            kline_bars,
            concepts,
            news_items,
            mainline_hits,
        })
    }
}
