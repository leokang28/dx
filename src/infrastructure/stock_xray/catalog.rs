//! Versioned CLS concept catalog cache, upstream `stock_info` catalog cache, and fast stock search.
use super::types::StockSearchHit;
use crate::{
    application::error::Result,
    domain::{
        error::DomainError,
        market_catalog::{StoredConceptMember, exchange_for_code, filter_active_members},
    },
    infrastructure::{
        cache::CachedHttpBody,
        store::{
            CachedClsBoard, CachedClsCatalog, CachedUpstreamStocks, ClsMemberRef, PgStore,
            UpstreamStockMeta,
        },
    },
};
use axum::body::Bytes;
use chrono::{DateTime, Utc};
use sqlx::Row;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration as StdDuration, Instant},
};

const CLS_CATALOG_CHECK_TTL: StdDuration = StdDuration::from_secs(30);
const UPSTREAM_STOCKS_TTL: StdDuration = StdDuration::from_secs(6 * 3600);
const XRAY_CACHE_TTL: StdDuration = StdDuration::from_secs(300);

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

    pub(super) fn peek_cached_upstream_stocks(&self) -> Option<Arc<CachedUpstreamStocks>> {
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
}
