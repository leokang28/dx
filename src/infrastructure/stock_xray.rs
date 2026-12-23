//! Live 2026 Stock Search & Single-Stock X-Ray (60d K-line, Fine-Grained CLS Concepts,
//! Recent Authoritative CLS News Timeline, and Mainline Brief Appearances).
//!
//! Strictly read-only on upstream `EXTERNAL_DB` (`ifind_db`) and `news-feed-service (18040)`.
//! Reuses `PgStore`'s shared read-only RDS pool, HTTP keep-alive client, and in-memory
//! versioned CLS/stock_info catalog caches.
use super::{
    cache::CachedHttpBody,
    store::{
        CachedClsBoard, CachedClsCatalog, CachedUpstreamStocks, ClsMemberRef, PgStore,
        UpstreamStockMeta,
    },
};
use crate::{
    application::error::{AppError, Result},
    domain::{
        anomaly::{
            StockAnomalyMonitor, approx_limit_threshold, benchmark_for_stock, compute_stock_anomaly,
        },
        daily_brief::RecognitionProfile,
        error::DomainError,
        market_catalog::{
            CompactDailyBar, StoredConceptMember, exchange_for_code, filter_active_members,
        },
        news_enrichment::is_recap_or_digest_title,
    },
};
use axum::body::Bytes;
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use serde::Serialize;
use sqlx::Row;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration as StdDuration, Instant},
};

const CLS_CATALOG_CHECK_TTL: StdDuration = StdDuration::from_secs(30);
const UPSTREAM_STOCKS_TTL: StdDuration = StdDuration::from_secs(6 * 3600);
const XRAY_CACHE_TTL: StdDuration = StdDuration::from_secs(300);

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recognition_60d: Option<RecognitionProfile>,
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

impl PgStore {
    /// Load and cache the thematic CLS concept catalog + pre-built inverted member index.
    /// Avoids reloading 5.9 MB of `cls_concept_board.members` JSONB on every keystroke/X-Ray.
    pub(crate) async fn get_cls_board_catalog(&self) -> Result<Arc<CachedClsCatalog>> {
        if let Ok(guard) = self.cls_board_catalog_cache.read()
            && let Some(cat) = guard.as_ref()
            && cat.checked_at.elapsed() < CLS_CATALOG_CHECK_TTL
        {
            return Ok(cat.clone());
        }

        let _flight = self.singleflight.lock("cls_board_catalog").await;
        if let Ok(guard) = self.cls_board_catalog_cache.read()
            && let Some(cat) = guard.as_ref()
            && cat.checked_at.elapsed() < CLS_CATALOG_CHECK_TTL
        {
            return Ok(cat.clone());
        }

        let meta_row = sqlx::query(
            "SELECT count(*)::bigint AS cnt, max(updated_at) AS max_upd
             FROM cls_concept_board
             WHERE is_thematic_concept AND member_count BETWEEN 3 AND 400",
        )
        .fetch_one(&self.pool)
        .await?;
        let version: (i64, Option<DateTime<Utc>>) =
            (meta_row.try_get("cnt")?, meta_row.try_get("max_upd")?);

        if let Ok(mut guard) = self.cls_board_catalog_cache.write()
            && let Some(existing) = guard.as_ref()
            && existing.version == version
        {
            let mut refreshed = (**existing).clone();
            refreshed.checked_at = Instant::now();
            let arc = Arc::new(refreshed);
            *guard = Some(arc.clone());
            return Ok(arc);
        }

        let rows = sqlx::query(
            "SELECT board_code, board_name, members
             FROM cls_concept_board
             WHERE is_thematic_concept AND member_count BETWEEN 3 AND 400
             ORDER BY board_code",
        )
        .fetch_all(&self.pool)
        .await?;

        let raw_boards: Vec<(String, String, serde_json::Value)> = rows
            .into_iter()
            .map(|r| {
                Ok::<_, sqlx::Error>((
                    r.try_get("board_code")?,
                    r.try_get("board_name")?,
                    r.try_get("members")?,
                ))
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let built = tokio::task::spawn_blocking(move || -> Result<CachedClsCatalog> {
            let mut boards = Vec::with_capacity(raw_boards.len());
            let mut by_code: HashMap<String, Vec<ClsMemberRef>> = HashMap::with_capacity(4096);
            let mut code_by_name: HashMap<String, String> = HashMap::with_capacity(4096);
            let mut code_by_prefix6: HashMap<String, String> = HashMap::with_capacity(4096);
            for (board_idx, (board_code, board_name, members_val)) in
                raw_boards.into_iter().enumerate()
            {
                let stored_members: Vec<StoredConceptMember> = serde_json::from_value(members_val)
                    .map_err(|_| {
                        DomainError::new(
                            "invariant_violation",
                            "cls_concept_board",
                            "invalid CLS members JSON",
                        )
                    })?;
                let members = filter_active_members(stored_members, None);
                for (member_idx, m) in members.iter().enumerate() {
                    by_code
                        .entry(m.code.clone())
                        .or_default()
                        .push(ClsMemberRef {
                            board_idx,
                            member_idx,
                        });
                    if !m.name.is_empty() {
                        code_by_name
                            .entry(m.name.clone())
                            .or_insert_with(|| m.code.clone());
                    }
                    if let Some((prefix, _)) = m.code.split_once('.') {
                        code_by_prefix6
                            .entry(prefix.to_ascii_uppercase())
                            .or_insert_with(|| m.code.clone());
                    }
                }
                boards.push(CachedClsBoard {
                    board_code,
                    board_name,
                    members,
                });
            }
            Ok(CachedClsCatalog {
                version,
                checked_at: Instant::now(),
                boards,
                by_code,
                code_by_name,
                code_by_prefix6,
            })
        })
        .await
        .map_err(|_| {
            DomainError::new("internal", "cls_concept_board", "catalog build task failed")
        })??;

        let arc = Arc::new(built);
        if let Ok(mut guard) = self.cls_board_catalog_cache.write() {
            *guard = Some(arc.clone());
        }
        Ok(arc)
    }

    fn peek_cached_upstream_stocks(&self) -> Option<Arc<CachedUpstreamStocks>> {
        self.upstream_stock_info_cache
            .read()
            .ok()
            .and_then(|g| g.as_ref().cloned())
            .filter(|c| c.loaded_at.elapsed() < UPSTREAM_STOCKS_TTL)
    }

    /// Lazily load and cache the full A-share `public.stock_info` catalog (~5,500 rows, 6h TTL)
    /// over the shared read-only RDS pool so search and X-Ray symbol resolution run in <1ms RAM.
    pub(crate) async fn get_upstream_stock_info_catalog(
        &self,
    ) -> Option<Arc<CachedUpstreamStocks>> {
        if let Some(cat) = self.peek_cached_upstream_stocks() {
            return Some(cat);
        }
        let _flight = self.singleflight.lock("upstream_stock_info").await;
        if let Some(cat) = self.peek_cached_upstream_stocks() {
            return Some(cat);
        }
        let mkt = self.get_market_readonly_pool().await?;
        let rows = sqlx::query(self.market_sql_profile().stock_info_all_sql())
            .fetch_all(&mkt)
            .await
            .ok()?;
        let mut items = Vec::with_capacity(rows.len());
        let mut by_code = HashMap::with_capacity(rows.len());
        let mut by_name = HashMap::with_capacity(rows.len());
        for r in rows {
            let Ok(code) = r.try_get::<String, _>("code") else {
                continue;
            };
            if exchange_for_code(&code).is_err() {
                continue;
            }
            let name = r.try_get::<String, _>("name").unwrap_or_default();
            let industry = r.try_get::<String, _>("industry").unwrap_or_default();
            let idx = items.len();
            let code_upper = code.to_ascii_uppercase();
            by_code.insert(code_upper.clone(), idx);
            if !name.is_empty() {
                by_name.entry(name.clone()).or_insert(idx);
            }
            items.push(UpstreamStockMeta {
                code,
                code_upper,
                name,
                industry,
            });
        }
        if items.is_empty() {
            return None;
        }
        let arc = Arc::new(CachedUpstreamStocks {
            loaded_at: Instant::now(),
            items,
            by_code,
            by_name,
        });
        if let Ok(mut guard) = self.upstream_stock_info_cache.write() {
            *guard = Some(arc.clone());
        }
        Some(arc)
    }

    /// Search A-share stocks by code prefix or Chinese name using cached CLS + `stock_info`
    /// in-memory indices (<1ms, zero per-keystroke DB/RDS round-trips).
    pub async fn search_stocks(&self, q: &str, limit: usize) -> Result<Vec<StockSearchHit>> {
        let needle = q.trim();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        let cap = limit.clamp(1, 30);
        let needle_upper = needle.to_ascii_uppercase();
        let cls_cat = self.get_cls_board_catalog().await?;

        struct SearchEntry {
            name: String,
            industry: String,
            concepts: Vec<(bool, String)>,
        }

        // Scan unique stock keys (~4k) from pre-indexed CLS concept catalog (<0.3ms in RAM).
        let mut by_code: HashMap<String, SearchEntry> = HashMap::new();
        for (code, refs) in &cls_cat.by_code {
            let Some(first_ref) = refs.first() else {
                continue;
            };
            let first_m = &cls_cat.boards[first_ref.board_idx].members[first_ref.member_idx];
            let code_hit = code.to_ascii_uppercase().contains(&needle_upper);
            let name_hit = first_m.name.contains(needle);
            if code_hit || name_hit {
                let mut concepts = Vec::with_capacity(refs.len());
                for r in refs {
                    let b = &cls_cat.boards[r.board_idx];
                    let m = &b.members[r.member_idx];
                    concepts.push((m.is_core, b.board_name.clone()));
                }
                by_code.insert(
                    code.clone(),
                    SearchEntry {
                        name: first_m.name.clone(),
                        industry: String::new(),
                        concepts,
                    },
                );
            }
        }

        // Enrich industry and fill non-CLS stocks from cached `stock_info` (zero RDS per keystroke).
        let up_cat = if let Some(cached) = self.peek_cached_upstream_stocks() {
            Some(cached)
        } else if by_code.len() < 3 {
            self.get_upstream_stock_info_catalog().await
        } else {
            None
        };
        if let Some(up) = up_cat {
            for (code, entry) in &mut by_code {
                if let Some(&idx) = up.by_code.get(&code.to_ascii_uppercase()) {
                    let meta = &up.items[idx];
                    if entry.name.is_empty() {
                        entry.name = meta.name.clone();
                    }
                    if entry.industry.is_empty() {
                        entry.industry = meta.industry.clone();
                    }
                }
            }
            if by_code.len() < cap {
                for meta in &up.items {
                    if meta.code_upper.contains(&needle_upper) || meta.name.contains(needle) {
                        let entry =
                            by_code
                                .entry(meta.code.clone())
                                .or_insert_with(|| SearchEntry {
                                    name: meta.name.clone(),
                                    industry: meta.industry.clone(),
                                    concepts: Vec::new(),
                                });
                        if entry.name.is_empty() {
                            entry.name = meta.name.clone();
                        }
                        if entry.industry.is_empty() {
                            entry.industry = meta.industry.clone();
                        }
                    }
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

    /// Cached & singleflight-coalesced pre-compressed HTTP payload for `/api/v2/stocks/{symbol}/xray`.
    pub async fn get_stock_xray_cached_body(
        &self,
        symbol_or_name: &str,
        days: usize,
    ) -> Result<CachedHttpBody> {
        let raw = symbol_or_name.trim();
        if raw.is_empty() {
            return Err(DomainError::invalid("symbol", "symbol cannot be empty").into());
        }
        let window_days = days.clamp(20, 120);
        let latest_ingested: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT max(ingested_at) FROM daily_brief WHERE is_trading_day = true",
        )
        .fetch_one(&self.pool)
        .await?;
        let time_bucket = Utc::now().timestamp() / 300;
        let cache_key = (
            raw.to_ascii_uppercase(),
            window_days,
            latest_ingested,
            time_bucket,
        );
        if let Some(hit) = self.xray_body_cache.get_within(&cache_key, XRAY_CACHE_TTL) {
            return Ok(hit);
        }
        let flight_key = format!("xray:{}:{window_days}:{time_bucket}", cache_key.0);
        let _flight = self.singleflight.lock(&flight_key).await;
        if let Some(hit) = self.xray_body_cache.get_within(&cache_key, XRAY_CACHE_TTL) {
            return Ok(hit);
        }
        let resp = self.get_stock_xray(raw, window_days).await?;
        let should_cache = resp.kline_available || !self.has_market_source_configured();
        let plain = Bytes::from(serde_json::to_vec(&resp).unwrap_or_default());
        let body = CachedHttpBody::from_bytes_async(plain).await;
        if should_cache {
            self.xray_body_cache.insert(cache_key, body.clone());
        }
        Ok(body)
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

        // Load cached CLS catalog & upstream `stock_info` catalog in parallel (<1ms warm).
        let (cls_res, up_cat) = tokio::join!(
            self.get_cls_board_catalog(),
            self.get_upstream_stock_info_catalog(),
        );
        let cls_cat = cls_res?;

        // Resolve canonical `code` + `name` + `industry` purely from RAM catalogs (0ms RDS!).
        let mut resolved_code: Option<String> = None;
        let mut resolved_name = String::new();
        let mut resolved_industry = String::new();

        if cls_cat.by_code.contains_key(&raw_upper) {
            resolved_code = Some(raw_upper.clone());
        } else if let Some(c) = cls_cat.code_by_prefix6.get(&raw_upper) {
            resolved_code = Some(c.clone());
        } else if let Some(c) = cls_cat.code_by_name.get(raw) {
            resolved_code = Some(c.clone());
        }

        if let Some(ref up) = up_cat {
            let meta_opt = resolved_code
                .as_deref()
                .and_then(|c| {
                    up.by_code
                        .get(&c.to_ascii_uppercase())
                        .map(|&i| &up.items[i])
                })
                .or_else(|| up.by_code.get(&raw_upper).map(|&i| &up.items[i]))
                .or_else(|| up.by_name.get(raw).map(|&i| &up.items[i]))
                .or_else(|| {
                    up.items.iter().find(|m| {
                        m.code_upper.starts_with(&format!("{raw_upper}."))
                            || m.code_upper.contains(&raw_upper)
                            || m.name.contains(raw)
                    })
                });
            if let Some(meta) = meta_opt {
                if resolved_code.is_none() {
                    resolved_code = Some(meta.code.clone());
                }
                if !meta.name.is_empty() {
                    resolved_name = meta.name.clone();
                }
                resolved_industry = meta.industry.clone();
            }
        }

        let security_id = resolved_code.ok_or(AppError::NotFound)?;
        let exchange = security_id
            .rsplit_once('.')
            .map(|(_, ex)| ex.to_string())
            .unwrap_or_default();

        // 1. Collect all fine-grained CLS concept memberships in O(k) via inverted index.
        let mut concepts = Vec::new();
        if let Some(refs) = cls_cat.by_code.get(&security_id) {
            concepts.reserve(refs.len());
            for r in refs {
                let b = &cls_cat.boards[r.board_idx];
                let m = &b.members[r.member_idx];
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

        // 2-4. Run news-feed-service lookup, RDS K-line/benchmark/calendar (sharing 8-conn RDS pool!),
        //      and local mainline_hits TRULY IN PARALLEL!
        let mkt_pool = self.get_market_readonly_pool().await;
        let now_utc = Utc::now();
        let today_sh = now_utc
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        let news_from = now_utc - Duration::days((window_days as i64).max(60) * 2);

        let news_fut = async {
            let mut out = Vec::new();
            if !resolved_name.is_empty()
                && let Some(feed) = self.news_feed_client()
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
                    let lvl = if art.level.eq_ignore_ascii_case("A") {
                        "A".to_string()
                    } else if art.level.eq_ignore_ascii_case("B") {
                        "B".to_string()
                    } else {
                        "C".to_string()
                    };
                    // Guard against generic substring noise on short stock names (e.g. "机器人" / "太平洋")
                    let is_generic_hit = resolved_name.chars().count() <= 3
                        && !title_trim.contains(&resolved_name)
                        && (excerpt.contains("行业") || excerpt.contains("板块") || is_recap);
                    if is_generic_hit {
                        continue;
                    }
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
            let fetch_calendar_days = (window_days as i64) * 2 + 50;
            let start_d = today_sh - Duration::days(fetch_calendar_days);
            let end_d = today_sh + Duration::days(1);
            if let Some(http) = self.market_read_http_client() {
                let mut pairs: Vec<(NaiveDate, CompactDailyBar)> = http
                    .fetch_daily_bars(std::slice::from_ref(&security_id), start_d, today_sh)
                    .await
                    .ok()
                    .and_then(|mut mp| mp.remove(&security_id))
                    .map(|m| m.into_iter().collect())
                    .unwrap_or_default();
                pairs.sort_by_key(|(d, _)| *d);
                return pairs;
            }
            let Some(ref mkt) = mkt_pool else {
                return Vec::new();
            };
            let rows = sqlx::query(self.market_sql_profile().single_stock_daily_sql())
                .bind(&security_id)
                .bind(start_d)
                .bind(end_d)
                .fetch_all(mkt)
                .await
                .unwrap_or_default();
            let mut pairs = Vec::with_capacity(rows.len());
            for r in rows {
                if let (Ok(d), Ok(open), Ok(high), Ok(low), Ok(close), Ok(af), Ok(vol), Ok(amt)) = (
                    r.try_get::<NaiveDate, _>("d"),
                    r.try_get::<f64, _>("open"),
                    r.try_get::<f64, _>("high"),
                    r.try_get::<f64, _>("low"),
                    r.try_get::<f64, _>("close"),
                    r.try_get::<f64, _>("adj_factor"),
                    r.try_get::<i64, _>("volume"),
                    r.try_get::<f64, _>("amount"),
                ) {
                    pairs.push((
                        d,
                        CompactDailyBar {
                            open,
                            high,
                            low,
                            close,
                            adj_factor: af,
                            volume: vol,
                            amount: amt,
                            turnover: r.try_get::<Option<f64>, _>("turnover").ok().flatten(),
                            float_cap_cny: None,
                        },
                    ));
                }
            }
            pairs
        };

        let hits_limit = (window_days as i64).clamp(30, 240);
        let hits_fut = async {
            sqlx::query(
                "WITH latest AS (
                    SELECT DISTINCT ON (market_session_date) market_session_date AS report_date, rotation_summary
                    FROM daily_brief
                    WHERE is_trading_day = true
                    ORDER BY market_session_date DESC, ingested_at DESC
                    LIMIT $2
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
            .bind(hits_limit)
            .fetch_all(&self.pool)
            .await
            .unwrap_or_default()
        };

        let open_days_fut = async {
            let fetch_calendar_days = (window_days as i64) * 2 + 65;
            let start_d = today_sh - Duration::days(fetch_calendar_days);
            let end_d = today_sh + Duration::days(1);
            if let Some(http) = self.market_read_http_client() {
                return http
                    .fetch_trading_days(start_d, today_sh)
                    .await
                    .unwrap_or_default();
            }
            let Some(ref mkt) = mkt_pool else {
                return Vec::new();
            };
            sqlx::query_scalar::<_, NaiveDate>(self.market_sql_profile().trading_days_range_sql())
                .bind(start_d)
                .bind(end_d)
                .fetch_all(mkt)
                .await
                .unwrap_or_default()
        };

        let (bench_code, _) = benchmark_for_stock(&security_id);
        let bench_fut = async {
            let fetch_calendar_days = (window_days as i64) * 2 + 65;
            let start_d = today_sh - Duration::days(fetch_calendar_days);
            let end_d = today_sh + Duration::days(1);
            if let Some(http) = self.market_read_http_client() {
                return http.fetch_index_closes(bench_code, start_d, today_sh).await;
            }
            let Some(ref mkt) = mkt_pool else {
                return HashMap::new();
            };
            let rows = sqlx::query(self.market_sql_profile().single_index_close_sql())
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

        let (news_items, kline_rows, bench_map, hit_rows, open_days) =
            tokio::join!(news_fut, kline_fut, bench_fut, hits_fut, open_days_fut);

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
            for (d, bar) in kline_rows {
                let close = bar.close;
                let volume = bar.volume;
                if !close.is_finite() || close <= 0.0 || volume <= 0 {
                    continue;
                }
                let af = bar.adj_factor;
                let adj_close = if af.is_finite() && af > 0.0 {
                    close * af
                } else {
                    close
                };
                let open = bar.open;
                let high = bar.high;
                let low = bar.low;
                let amount = bar.amount;
                let turnover = bar.turnover;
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
                let last_i = total - 1;
                let last_af = {
                    let last_b = &raw_bars[last_i];
                    if last_b.close > 0.0 && last_b.adj_close > 0.0 {
                        last_b.adj_close / last_b.close
                    } else {
                        1.0
                    }
                };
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
                    // Compute forward-adjusted (qfq) moving averages aligned to today's price scale
                    // so ex-dividend / split events never create fake MA jumps.
                    let ma_k = |k: usize| -> Option<f64> {
                        if i + 1 < k {
                            return None;
                        }
                        let sum: f64 = raw_bars[i + 1 - k..=i]
                            .iter()
                            .map(|x| x.adj_close / last_af)
                            .sum();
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

                // 10-day (+100%) / 30-day (+200%) severe abnormal fluctuation monitor,
                // aligned to official exchange trading days (not stock-traded bars, so suspensions
                // do not shift the regulatory lookback window).
                let td_last_idx = open_days.iter().position(|&d| d == last.d);
                let s_at = |k: usize| -> Option<f64> {
                    if let Some(ti) = td_last_idx {
                        let target_d = *open_days.get(ti.checked_sub(k)?)?;
                        raw_bars
                            .iter()
                            .rev()
                            .find(|rb| rb.d <= target_d)
                            .map(|rb| rb.adj_close)
                    } else {
                        last_i.checked_sub(k).map(|idx| raw_bars[idx].adj_close)
                    }
                };
                let b_at = |k: usize| -> Option<f64> {
                    if let Some(ti) = td_last_idx {
                        let target_d = *open_days.get(ti.checked_sub(k)?)?;
                        bench_map.get(&target_d).copied()
                    } else {
                        last_i
                            .checked_sub(k)
                            .and_then(|idx| bench_map.get(&raw_bars[idx].d).copied())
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

        let recognition_60d = {
            let today_d = latest_session.unwrap_or(today_sh);
            let mut hit_days_60 = HashSet::new();
            let mut hit_days_20 = HashSet::new();
            for h in &mainline_hits {
                let age = (today_d - h.report_date).num_days();
                if age <= 95 {
                    hit_days_60.insert(h.report_date);
                }
                if age <= 32 {
                    hit_days_20.insert(h.report_date);
                }
            }
            let tail60 = if kline_bars.len() > 60 {
                &kline_bars[kline_bars.len() - 60..]
            } else {
                &kline_bars[..]
            };
            let mut lu_days = 0usize;
            let mut cur_run = 0usize;
            let mut max_run = 0usize;
            for b in tail60 {
                if b.is_limit_up_approx {
                    lu_days += 1;
                    cur_run += 1;
                    if cur_run > max_run {
                        max_run = cur_run;
                    }
                } else {
                    cur_run = 0;
                }
            }
            (!kline_bars.is_empty() || !mainline_hits.is_empty()).then(|| {
                RecognitionProfile::from_counts(
                    security_id.clone(),
                    hit_days_20.len(),
                    hit_days_60.len(),
                    lu_days,
                    max_run,
                )
            })
        };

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
            recognition_60d,
        })
    }
}
