//! Asynchronous CDC News Enrichment Worker & `dx_v2.fact_version` Persistence.
//!
//! Strictly follows Event-Driven Service Boundaries (Option A):
//!   1. Consumes authoritative CDC outbox from `news-feed-service` (`18040`) using a durable
//!      consumer cursor (`dx-news-enrichment`).
//!   2. Calls ONLY `knowledge-platform` (`18090`) public V2 search API over `cn_themes` and
//!      `cn_theme_members` corpora (never touches private TEI/Qdrant ports).
//!   3. Persists immutable, content-hashed `NewsEnrichmentRecord` facts into `dx_v2.fact_version`
//!      (`source = 'dx.news_enrichment'`, `fact_kind = 'news_event'`), consumed at 0ms RAG latency
//!      by `daily_brief`.
use super::{
    facts::PgStore,
    knowledge_gateway::{CdcNewsArticle, KnowledgeGateway, NewsFeedClient},
};
use crate::{
    application::error::Result,
    domain::{
        error::DomainError,
        news_enrichment::{
            EnrichedStockLink, EnrichedThemeLink, MatchMethod, NEWS_ENRICHMENT_SOURCE,
            NEWS_ENRICHMENT_VERSION, NewsEnrichmentRecord, compute_enrichment_hash,
            should_run_semantic_enrichment, sigmoid_score,
        },
        policy::raw_hash,
        sector_study::{BoardKeywordIndex, ConceptBoardDef, ConceptMemberInfo, SectorTrack},
    },
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::collections::{HashMap, HashSet};
use tokio::sync::watch;
use uuid::Uuid;

pub const DEFAULT_CDC_CONSUMER_ID: &str = "dx-news-enrichment";
const THEME_RERANK_MIN_LOGIT: f64 = 0.60;
const MEMBER_RERANK_MIN_LOGIT: f64 = 0.0;

#[derive(Deserialize)]
struct StoredClsBoard {
    board_code: String,
    board_name: String,
    #[serde(default)]
    is_thematic_concept: Option<bool>,
    members: Vec<ConceptMemberInfo>,
}

struct EnrichmentCatalog {
    cls_index: BoardKeywordIndex,
    board_names: HashMap<String, String>,
    member_names: HashMap<(String, String), String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct EnrichmentRunStats {
    pub start_seq: i64,
    pub end_seq: i64,
    pub processed: usize,
    pub persisted: usize,
    pub semantic_enriched: usize,
    pub semantic_failures: usize,
    pub theme_links_added: usize,
    pub stock_links_added: usize,
}

impl PgStore {
    async fn load_enrichment_catalog(&self) -> Result<EnrichmentCatalog> {
        let rows = sqlx::query(
            "SELECT normalized_evidence FROM fact_version
             WHERE source='cls.public.concept' AND fact_kind='security_relation'
             ORDER BY logical_fact_id",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut boards = Vec::with_capacity(rows.len());
        let mut board_names = HashMap::with_capacity(rows.len());
        let mut member_names = HashMap::new();
        for row in rows {
            let parsed: StoredClsBoard =
                serde_json::from_value(row.try_get("normalized_evidence")?).map_err(|_| {
                    DomainError::new(
                        "invariant_violation",
                        "cls.public.concept",
                        "invalid concept board json",
                    )
                })?;
            let is_thematic = parsed
                .is_thematic_concept
                .unwrap_or(parsed.members.len() <= 400);
            if !is_thematic || parsed.members.len() < 3 || parsed.members.len() > 400 {
                continue;
            }
            board_names.insert(parsed.board_code.clone(), parsed.board_name.clone());
            for m in &parsed.members {
                member_names.insert((parsed.board_code.clone(), m.code.clone()), m.name.clone());
            }
            boards.push(ConceptBoardDef {
                board_code: parsed.board_code,
                board_name: parsed.board_name,
                track: SectorTrack::ClsConcept,
                members: parsed.members,
                official_index_code: None,
            });
        }
        Ok(EnrichmentCatalog {
            cls_index: BoardKeywordIndex::build(boards, None),
            board_names,
            member_names,
        })
    }

    async fn persist_enrichment_record(&self, rec: &NewsEnrichmentRecord) -> Result<()> {
        let json_val = serde_json::to_value(rec).unwrap();
        let raw_str = serde_json::to_string(&json_val).unwrap();
        let rhash = raw_hash(raw_str.as_bytes());
        let hash_prefix: String = rec.content_hash.chars().take(12).collect();
        let rev_key = format!("v1-{hash_prefix}");
        let ingested_at: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&self.pool)
            .await?;

        sqlx::query(
            "INSERT INTO fact_version(
                id, source_version_id, source, fact_kind, logical_fact_id, source_revision_key,
                parser_version, provenance_kind, raw_media_type, raw_payload, raw_hash, content_hash,
                source_order, source_order_evidence, operation, retraction_reason,
                version_published_at, publication_trusted, version_first_seen_at, first_seen_trusted,
                ingested_at, normalized_evidence
             ) VALUES(
                $1, $2, $3, 'news', $4, $5, $6, 'source', 'application/json', '{}', $7, $8,
                0, 'cdc_news_enrichment', 'upsert', NULL, $9, true, $9, true, $10, $11
             )
             ON CONFLICT (source, fact_kind, logical_fact_id, source_revision_key, parser_version)
             DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .bind(NEWS_ENRICHMENT_SOURCE)
        .bind(&rec.public_id)
        .bind(&rev_key)
        .bind(NEWS_ENRICHMENT_VERSION)
        .bind(&rhash)
        .bind(&rec.content_hash)
        .bind(rec.published_at)
        .bind(ingested_at)
        .bind(&json_val)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Load pre-computed async enrichment records in a strict PIT window `[from, to]`.
    /// Called by `daily_brief` at read time (0ms synchronous RAG overhead!).
    pub async fn load_news_enrichments_in_window(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<HashMap<String, NewsEnrichmentRecord>> {
        let rows = sqlx::query(
            "SELECT DISTINCT ON (logical_fact_id) normalized_evidence
             FROM fact_version
             WHERE source=$1 AND fact_kind='news'
               AND version_published_at >= $2 AND version_published_at <= $3
             ORDER BY logical_fact_id, ingested_at DESC",
        )
        .bind(NEWS_ENRICHMENT_SOURCE)
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await?;

        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            if let Ok(rec) =
                serde_json::from_value::<NewsEnrichmentRecord>(row.try_get("normalized_evidence")?)
            {
                out.insert(rec.public_id.clone(), rec);
            }
        }
        Ok(out)
    }

    /// Drain available CDC outbox batches from `news-feed-service`, enrich articles via
    /// deterministic rules + `knowledge-platform` (`18090`), persist immutable facts into
    /// `dx_v2.fact_version`, and advance the durable remote consumer cursor.
    #[allow(clippy::too_many_arguments)]
    pub async fn sync_news_enrichment_once(
        &self,
        news_feed_url: &str,
        knowledge_url: &str,
        consumer_id: &str,
        max_items: usize,
        semantic_lookback_hours: i64,
        max_semantic_calls: usize,
    ) -> Result<EnrichmentRunStats> {
        let catalog = self.load_enrichment_catalog().await?;
        let feed = NewsFeedClient::from_url(news_feed_url)?;
        let gateway = KnowledgeGateway::from_url(knowledge_url)?;
        self.drain_cdc_batches(
            &catalog,
            &feed,
            &gateway,
            consumer_id,
            max_items,
            semantic_lookback_hours,
            max_semantic_calls,
            None,
        )
        .await
    }

    /// Persistent CDC enrichment daemon: continuously consumes `news-feed-service` outbox,
    /// enriches high-value articles via `knowledge-platform` (`18090`), and persists results.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_news_enrichment_daemon(
        &self,
        news_feed_url: &str,
        knowledge_url: &str,
        consumer_id: &str,
        poll_interval_secs: u64,
        semantic_lookback_hours: i64,
        mut stop: watch::Receiver<bool>,
    ) -> Result<()> {
        let catalog = self.load_enrichment_catalog().await?;
        let feed = NewsFeedClient::from_url(news_feed_url)?;
        let gateway = KnowledgeGateway::from_url(knowledge_url)?;
        let poll_dur = std::time::Duration::from_secs(poll_interval_secs.clamp(3, 120));

        tracing::info!(
            news_feed_url,
            knowledge_url,
            consumer_id,
            poll_interval_secs,
            boards = catalog.board_names.len(),
            "news-enrichment-daemon started"
        );

        loop {
            if *stop.borrow() {
                tracing::info!("news-enrichment-daemon stopping gracefully");
                return Ok(());
            }
            match self
                .drain_cdc_batches(
                    &catalog,
                    &feed,
                    &gateway,
                    consumer_id,
                    200,
                    semantic_lookback_hours,
                    60,
                    Some(&stop),
                )
                .await
            {
                Ok(stats) => {
                    if stats.processed > 0 {
                        tracing::info!(
                            start_seq = stats.start_seq,
                            end_seq = stats.end_seq,
                            processed = stats.processed,
                            persisted = stats.persisted,
                            semantic_enriched = stats.semantic_enriched,
                            semantic_failures = stats.semantic_failures,
                            theme_links = stats.theme_links_added,
                            stock_links = stats.stock_links_added,
                            "news enrichment CDC cycle completed"
                        );
                    }
                }
                Err(e) => {
                    tracing::warn!(error = %e, "news enrichment CDC cycle failed; will retry");
                }
            }

            tokio::select! {
                _ = tokio::time::sleep(poll_dur) => {}
                _ = stop.changed() => {
                    if *stop.borrow() {
                        tracing::info!("news-enrichment-daemon stopping gracefully");
                        return Ok(());
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn drain_cdc_batches(
        &self,
        catalog: &EnrichmentCatalog,
        feed: &NewsFeedClient,
        gateway: &KnowledgeGateway,
        consumer_id: &str,
        max_items: usize,
        semantic_lookback_hours: i64,
        max_semantic_calls: usize,
        stop: Option<&watch::Receiver<bool>>,
    ) -> Result<EnrichmentRunStats> {
        let mut cursor = feed.get_cursor(consumer_id).await?;
        let mut stats = EnrichmentRunStats {
            start_seq: cursor,
            end_seq: cursor,
            ..Default::default()
        };
        let semantic_cutoff = Utc::now() - Duration::hours(semantic_lookback_hours.max(1));

        while stats.processed < max_items {
            if stop.is_some_and(|s| *s.borrow()) {
                break;
            }
            let remaining = (max_items - stats.processed).min(50);
            let batch = feed.fetch_cdc_outbox(cursor, remaining).await?;
            if batch.items.is_empty() {
                break;
            }

            let mut batch_last_seq = cursor;
            for item in batch.items {
                if stop.is_some_and(|s| *s.borrow()) {
                    break;
                }
                batch_last_seq = item.seq;
                stats.processed += 1;

                if item.op != "upsert" {
                    continue;
                }
                let Some(art) = item.article else {
                    continue;
                };
                let allow_semantic = stats.semantic_enriched < max_semantic_calls;
                let (rec, used_semantic, semantic_failed) = self
                    .enrich_single_article(catalog, gateway, &art, semantic_cutoff, allow_semantic)
                    .await;
                if used_semantic {
                    stats.semantic_enriched += 1;
                }
                if semantic_failed {
                    stats.semantic_failures += 1;
                }
                if !rec.theme_links.is_empty() || !rec.stock_links.is_empty() {
                    stats.theme_links_added += rec.theme_links.len();
                    stats.stock_links_added += rec.stock_links.len();
                    self.persist_enrichment_record(&rec).await?;
                    stats.persisted += 1;
                }
            }

            if batch_last_seq > cursor {
                feed.put_cursor(consumer_id, batch_last_seq).await?;
                cursor = batch_last_seq;
                stats.end_seq = cursor;
            }
            if !batch.has_more {
                break;
            }
        }
        Ok(stats)
    }

    async fn enrich_single_article(
        &self,
        catalog: &EnrichmentCatalog,
        gateway: &KnowledgeGateway,
        art: &CdcNewsArticle,
        semantic_cutoff: DateTime<Utc>,
        allow_semantic: bool,
    ) -> (NewsEnrichmentRecord, bool, bool) {
        let published_at = art
            .published_at
            .parse::<DateTime<Utc>>()
            .unwrap_or_else(|_| Utc::now());
        let is_ab = art.level.eq_ignore_ascii_case("A") || art.level.eq_ignore_ascii_case("B");
        let scan_text = if is_ab {
            format!(
                "{}\n{}",
                art.title,
                art.content.chars().take(280).collect::<String>()
            )
        } else {
            art.title.clone()
        };

        // Stage 1: Deterministic exact rule match (< 0.5ms)
        let mut theme_links = Vec::new();
        let mut seen_boards = HashSet::new();
        let exact_hits = catalog.cls_index.match_text(&scan_text);
        if !exact_hits.is_empty() && exact_hits.len() <= 6 {
            for (b_idx, kw) in exact_hits {
                let b = &catalog.cls_index.boards[b_idx];
                if seen_boards.insert(b.board_code.clone()) {
                    theme_links.push(EnrichedThemeLink {
                        board_code: b.board_code.clone(),
                        board_name: b.board_name.clone(),
                        match_method: MatchMethod::ExactRule,
                        relevance_score: None,
                        matched_evidence: kw,
                    });
                }
            }
        }

        // Stage 2: Async Semantic RAG Enrichment via `knowledge-platform` (18090 public API ONLY)
        let mut stock_links = Vec::new();
        let mut used_semantic = false;
        let mut semantic_failed = false;
        let mut semantic_provider = None;

        let run_semantic = allow_semantic
            && published_at >= semantic_cutoff
            && should_run_semantic_enrichment(
                &art.level,
                published_at,
                &art.title,
                art.content.chars().count(),
                theme_links.len(),
            );

        if run_semantic {
            used_semantic = true;
            let clean_title = art
                .title
                .trim()
                .trim_start_matches('【')
                .trim_end_matches('】');
            let query = if clean_title.chars().count() >= 24 {
                clean_title.chars().take(68).collect::<String>()
            } else {
                format!(
                    "{clean_title} {}",
                    art.content.trim().chars().take(60).collect::<String>()
                )
                .chars()
                .take(68)
                .collect::<String>()
            };
            match gateway.search_themes(&query, 3).await {
                Ok(hits) => {
                    semantic_provider = Some("knowledge-platform/hybrid-rerank-v2".into());
                    for h in hits {
                        let Some(logit) = h.rerank_score else {
                            continue;
                        };
                        if logit < THEME_RERANK_MIN_LOGIT {
                            continue;
                        }
                        if seen_boards.insert(h.board_code.clone()) {
                            let bname = catalog
                                .board_names
                                .get(&h.board_code)
                                .cloned()
                                .unwrap_or_else(|| h.title.clone());
                            theme_links.push(EnrichedThemeLink {
                                board_code: h.board_code,
                                board_name: bname,
                                match_method: MatchMethod::RagHybridRerank,
                                relevance_score: Some(
                                    (sigmoid_score(logit) * 10_000.0).round() / 10_000.0,
                                ),
                                matched_evidence: format!("rerank={logit:.2}"),
                            });
                        }
                    }
                }
                Err(e) => {
                    semantic_failed = true;
                    tracing::warn!(
                        public_id = %art.public_id,
                        error = %e,
                        "cn_themes semantic search degraded to exact rules"
                    );
                }
            }

            // Stage 2b: For top <= 2 matched concepts, find most business-relevant core stocks via `cn_theme_members`!
            if !semantic_failed && !theme_links.is_empty() {
                let mut seen_sec = HashSet::new();
                for tl in theme_links.iter().take(2) {
                    match gateway
                        .search_theme_members(&tl.board_code, &query, 3)
                        .await
                    {
                        Ok(mhits) => {
                            for mh in mhits {
                                let Some(logit) = mh.rerank_score else {
                                    continue;
                                };
                                if logit < MEMBER_RERANK_MIN_LOGIT {
                                    continue;
                                }
                                if seen_sec.insert((mh.board_code.clone(), mh.security_id.clone()))
                                {
                                    let sname = catalog
                                        .member_names
                                        .get(&(mh.board_code.clone(), mh.security_id.clone()))
                                        .cloned()
                                        .unwrap_or_else(|| mh.security_id.clone());
                                    stock_links.push(EnrichedStockLink {
                                        board_code: mh.board_code,
                                        security_id: mh.security_id,
                                        security_name: sname,
                                        match_method: MatchMethod::RagHybridRerank,
                                        relevance_score: Some(
                                            (sigmoid_score(logit) * 10_000.0).round() / 10_000.0,
                                        ),
                                        matched_evidence: format!("rerank={logit:.2}"),
                                    });
                                }
                            }
                        }
                        Err(e) => {
                            tracing::debug!(
                                public_id = %art.public_id,
                                board_code = %tl.board_code,
                                error = %e,
                                "cn_theme_members search skipped"
                            );
                        }
                    }
                }
            }
        }

        let enriched_at = DateTime::from_timestamp_micros(Utc::now().timestamp_micros())
            .expect("valid system clock");
        let mut rec = NewsEnrichmentRecord {
            version: NEWS_ENRICHMENT_VERSION.into(),
            public_id: art.public_id.clone(),
            source: art.source.clone(),
            published_at,
            level: art.level.clone(),
            primary_topic: art.primary_topic.clone(),
            title: art.title.chars().take(160).collect(),
            rule_version: NEWS_ENRICHMENT_VERSION.into(),
            semantic_provider,
            theme_links,
            stock_links,
            enriched_at,
            content_hash: String::new(),
        };
        rec.content_hash = compute_enrichment_hash(&rec).unwrap_or_default();
        (rec, used_semantic, semantic_failed)
    }
}
