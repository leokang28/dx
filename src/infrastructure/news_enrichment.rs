//! Asynchronous CDC News Enrichment Worker & `dx_v2.news_enrichment` Persistence.
//!
//! Strictly follows Event-Driven Service Boundaries (Option A):
//!   1. Consumes authoritative CDC outbox from `news-feed-service` (`18040`) using a durable
//!      consumer cursor (`dx-news-enrichment`).
//!   2. Calls ONLY `knowledge-platform` (`18090`) public V2 search API over `cn_themes` and
//!      `cn_theme_members` corpora (never touches private TEI/Qdrant ports).
//!   3. Persists content-hashed `NewsEnrichmentRecord` rows into `dx_v2.news_enrichment`,
//!      consumed at 0ms RAG latency by `daily_brief`.
use super::{
    knowledge_gateway::{CdcNewsArticle, KnowledgeGateway, NewsFeedClient},
    store::PgStore,
};
use crate::{
    application::error::Result,
    domain::{
        error::DomainError,
        market_catalog::{
            BoardKeywordIndex, ConceptBoardDef, SectorTrack, StoredConceptMember,
            filter_active_members,
        },
        news_enrichment::{
            EnrichedStockLink, EnrichedThemeLink, MatchMethod, NEWS_ENRICHMENT_VERSION,
            NewsEnrichmentRecord, compute_enrichment_hash, should_run_semantic_enrichment,
        },
        news_scoring::{
            L2_EXTRACT_RUBRIC, L2_EXTRACT_TASK_ID, apply_historical_novelty_check,
            classify_news_signal, l2_extract_output_schema, merge_l2_signal_profile,
            should_run_l2_signal_extraction,
        },
    },
};
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use sqlx::Row;
use std::collections::{HashMap, HashSet};
use tokio::sync::watch;

pub const DEFAULT_CDC_CONSUMER_ID: &str = "dx-news-enrichment";
/// Normalized `[0.0, 1.0]` relevance score thresholds (equivalent to `sigmoid(0.60) ≈ 0.645`
/// and `sigmoid(0.0) = 0.50`, vendor-agnostic per RFC-0007 §3).
const THEME_RELEVANCE_MIN_SCORE: f64 = 0.645;
const MEMBER_RELEVANCE_MIN_SCORE: f64 = 0.50;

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
    pub l2_enriched: usize,
    pub l2_failures: usize,
    pub theme_links_added: usize,
    pub stock_links_added: usize,
}

impl PgStore {
    async fn load_enrichment_catalog(&self) -> Result<EnrichmentCatalog> {
        let rows = sqlx::query(
            "SELECT board_code, board_name, members
             FROM cls_concept_board
             WHERE is_thematic_concept AND member_count BETWEEN 3 AND 400
             ORDER BY board_code",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut boards = Vec::with_capacity(rows.len());
        let mut board_names = HashMap::with_capacity(rows.len());
        let mut member_names = HashMap::new();
        for row in rows {
            let board_code: String = row.try_get("board_code")?;
            let board_name: String = row.try_get("board_name")?;
            let stored_members: Vec<StoredConceptMember> =
                serde_json::from_value(row.try_get("members")?).map_err(|_| {
                    DomainError::new(
                        "invariant_violation",
                        "cls_concept_board",
                        "invalid concept board members json",
                    )
                })?;
            let members = filter_active_members(stored_members, None);
            board_names.insert(board_code.clone(), board_name.clone());
            for m in &members {
                member_names.insert((board_code.clone(), m.code.clone()), m.name.clone());
            }
            boards.push(ConceptBoardDef {
                board_code,
                board_name,
                track: SectorTrack::ClsConcept,
                members,
                official_index_code: None,
            });
        }
        Ok(EnrichmentCatalog {
            cls_index: BoardKeywordIndex::build(boards, None),
            board_names,
            member_names,
        })
    }

    pub async fn persist_enrichment_record(&self, rec: &NewsEnrichmentRecord) -> Result<()> {
        let json_val = serde_json::to_value(rec).unwrap();
        sqlx::query(
            "INSERT INTO news_enrichment(
                public_id, source, published_at, level, primary_topic, title,
                rule_version, semantic_provider, enrichment_json, content_hash, enriched_at
             ) VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
             ON CONFLICT (public_id) DO UPDATE SET
                source = EXCLUDED.source,
                published_at = EXCLUDED.published_at,
                level = EXCLUDED.level,
                primary_topic = EXCLUDED.primary_topic,
                title = EXCLUDED.title,
                rule_version = EXCLUDED.rule_version,
                semantic_provider = EXCLUDED.semantic_provider,
                enrichment_json = EXCLUDED.enrichment_json,
                content_hash = EXCLUDED.content_hash,
                enriched_at = EXCLUDED.enriched_at",
        )
        .bind(&rec.public_id)
        .bind(&rec.source)
        .bind(rec.published_at)
        .bind(&rec.level)
        .bind(&rec.primary_topic)
        .bind(&rec.title)
        .bind(&rec.rule_version)
        .bind(&rec.semantic_provider)
        .bind(&json_val)
        .bind(&rec.content_hash)
        .bind(rec.enriched_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Load pre-computed async enrichment records in a strict PIT window `[from, to]`.
    /// Called by `daily_brief` at read time (0ms synchronous RAG overhead!).
    /// Verifies both column `content_hash` and recomputed record hash on read.
    pub async fn load_news_enrichments_in_window(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<HashMap<String, NewsEnrichmentRecord>> {
        let rows = sqlx::query(
            "SELECT content_hash, enrichment_json
             FROM news_enrichment
             WHERE published_at >= $1 AND published_at <= $2
             ORDER BY published_at, public_id",
        )
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await?;

        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            let stored_hash: String = row.try_get("content_hash")?;
            if let Ok(rec) =
                serde_json::from_value::<NewsEnrichmentRecord>(row.try_get("enrichment_json")?)
            {
                let recomputed = compute_enrichment_hash(&rec).ok();
                if rec.content_hash != stored_hash
                    || recomputed.as_deref() != Some(stored_hash.as_str())
                {
                    tracing::warn!(
                        public_id = %rec.public_id,
                        "skipping news_enrichment row with content_hash mismatch"
                    );
                    continue;
                }
                out.insert(rec.public_id.clone(), rec);
            }
        }
        Ok(out)
    }

    fn resolve_cdc_feed_client(&self, cli_url_override: Option<&str>) -> Result<NewsFeedClient> {
        let mut binding = self
            .deploy_config()
            .binding(crate::infrastructure::ports::CapabilityId::NewsCdcStream);
        if binding.mode == crate::infrastructure::deploy_config::CapabilityMode::Disabled {
            return Err(DomainError::invalid(
                "news_cdc_stream",
                "news_cdc_stream capability is disabled in dx-deploy configuration",
            )
            .into());
        }
        if let Some(u) = cli_url_override.map(str::trim).filter(|s| !s.is_empty()) {
            binding.url = Some(u.to_string());
        } else if let Some(existing) = self.news_feed_client() {
            return Ok(existing.clone());
        }
        NewsFeedClient::from_binding(&binding).ok_or_else(|| {
            DomainError::invalid(
                "news_cdc_stream",
                "invalid or incomplete news_cdc_stream binding (missing url or required token_env)",
            )
            .into()
        })
    }

    fn resolve_enrichment_gateway(
        &self,
        cli_url_override: Option<&str>,
    ) -> Option<KnowledgeGateway> {
        let mut binding = self
            .deploy_config()
            .binding(crate::infrastructure::ports::CapabilityId::RagThemeMemberSearch);
        if binding.mode == crate::infrastructure::deploy_config::CapabilityMode::Disabled {
            return None;
        }
        if let Some(u) = cli_url_override.map(str::trim).filter(|s| !s.is_empty()) {
            binding.url = Some(u.to_string());
            return KnowledgeGateway::from_binding(&binding);
        }
        self.knowledge_gateway()
            .cloned()
            .or_else(|| KnowledgeGateway::from_binding(&binding))
    }

    /// Drain available CDC outbox batches from configured `news_cdc_stream`, enrich articles via
    /// deterministic rules + configured `rag_theme_member_search` / `llm_l2_extract`, persist immutable
    /// facts into `dx_v2.news_enrichment`, and advance the durable remote consumer cursor.
    #[allow(clippy::too_many_arguments)]
    pub async fn sync_news_enrichment_once(
        &self,
        news_feed_url: Option<&str>,
        knowledge_url: Option<&str>,
        consumer_id: &str,
        max_items: usize,
        semantic_lookback_hours: i64,
        max_semantic_calls: usize,
    ) -> Result<EnrichmentRunStats> {
        let catalog = self.load_enrichment_catalog().await?;
        let feed = self.resolve_cdc_feed_client(news_feed_url)?;
        let gateway = self.resolve_enrichment_gateway(knowledge_url);
        self.drain_cdc_batches(
            &catalog,
            &feed,
            gateway.as_ref(),
            consumer_id,
            max_items,
            semantic_lookback_hours,
            max_semantic_calls,
            None,
        )
        .await
    }

    /// Persistent CDC enrichment daemon: continuously consumes configured `news_cdc_stream` outbox,
    /// enriches high-value articles via configured semantic gateway, and persists results.
    #[allow(clippy::too_many_arguments)]
    pub async fn run_news_enrichment_daemon(
        &self,
        news_feed_url: Option<&str>,
        knowledge_url: Option<&str>,
        consumer_id: &str,
        poll_interval_secs: u64,
        semantic_lookback_hours: i64,
        mut stop: watch::Receiver<bool>,
    ) -> Result<()> {
        let mut catalog = self.load_enrichment_catalog().await?;
        let mut catalog_loaded_at = std::time::Instant::now();
        let catalog_refresh_interval = std::time::Duration::from_secs(600);
        let feed = self.resolve_cdc_feed_client(news_feed_url)?;
        let gateway = self.resolve_enrichment_gateway(knowledge_url);
        let poll_dur = std::time::Duration::from_secs(poll_interval_secs.clamp(3, 120));

        tracing::info!(
            news_protocol = feed.protocol(),
            rag_protocol = gateway
                .as_ref()
                .map(KnowledgeGateway::protocol)
                .unwrap_or("disabled"),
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
            if catalog_loaded_at.elapsed() >= catalog_refresh_interval {
                match self.load_enrichment_catalog().await {
                    Ok(fresh) => {
                        let boards = fresh.board_names.len();
                        catalog = fresh;
                        catalog_loaded_at = std::time::Instant::now();
                        tracing::debug!(boards, "reloaded cls_concept_board enrichment catalog");
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "failed to reload concept catalog; keeping previous snapshot");
                        catalog_loaded_at = std::time::Instant::now();
                    }
                }
            }
            match self
                .drain_cdc_batches(
                    &catalog,
                    &feed,
                    gateway.as_ref(),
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
                            l2_enriched = stats.l2_enriched,
                            l2_failures = stats.l2_failures,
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
        gateway: Option<&KnowledgeGateway>,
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
            let mut blocked_by_semantic_error = false;
            for item in batch.items {
                if stop.is_some_and(|s| *s.borrow()) {
                    break;
                }
                stats.processed += 1;

                if item.op != "upsert" {
                    batch_last_seq = item.seq;
                    continue;
                }
                let Some(art) = item.article else {
                    batch_last_seq = item.seq;
                    continue;
                };
                let allow_semantic = stats.semantic_enriched < max_semantic_calls;
                let Some((rec, used_semantic, semantic_failed, used_l2, l2_failed)) = self
                    .enrich_single_article(catalog, gateway, &art, semantic_cutoff, allow_semantic)
                    .await
                else {
                    // Unparseable timestamp: skip without fabricating Utc::now().
                    batch_last_seq = item.seq;
                    continue;
                };
                if used_semantic {
                    stats.semantic_enriched += 1;
                }
                if semantic_failed {
                    stats.semantic_failures += 1;
                    // Do NOT advance CDC cursor past a failed semantic enrichment item so it
                    // retries cleanly once knowledge-platform recovers.
                    tracing::warn!(
                        seq = item.seq,
                        public_id = %art.public_id,
                        "halting CDC cursor advancement due to knowledge-platform semantic failure"
                    );
                    blocked_by_semantic_error = true;
                    break;
                }
                if used_l2 {
                    stats.l2_enriched += 1;
                }
                if l2_failed {
                    stats.l2_failures += 1;
                }
                if !rec.theme_links.is_empty() || !rec.stock_links.is_empty() {
                    stats.theme_links_added += rec.theme_links.len();
                    stats.stock_links_added += rec.stock_links.len();
                    self.persist_enrichment_record(&rec).await?;
                    stats.persisted += 1;
                    // Off-path non-blocking T1/T2 catalyst dispatch (RFC-0010 §2.1):
                    // never blocks CDC cursor advancement.
                    if self.notification_dispatcher.enabled_channel_count() > 0
                        && let Some(ev) =
                            crate::domain::notify::build_high_authority_catalyst_event(&rec)
                    {
                        self.notification_dispatcher.dispatch_async(ev);
                    }
                }
                batch_last_seq = item.seq;
            }

            if batch_last_seq > cursor {
                feed.put_cursor(consumer_id, batch_last_seq).await?;
                cursor = batch_last_seq;
                stats.end_seq = cursor;
            }
            if blocked_by_semantic_error || !batch.has_more {
                break;
            }
        }
        Ok(stats)
    }

    async fn enrich_single_article(
        &self,
        catalog: &EnrichmentCatalog,
        gateway: Option<&KnowledgeGateway>,
        art: &CdcNewsArticle,
        semantic_cutoff: DateTime<Utc>,
        allow_semantic: bool,
    ) -> Option<(NewsEnrichmentRecord, bool, bool, bool, bool)> {
        let Ok(published_at) = art.published_at.parse::<DateTime<Utc>>() else {
            tracing::warn!(
                public_id = %art.public_id,
                raw_published_at = %art.published_at,
                "skipping CDC article with unparseable published_at (refusing to fabricate Utc::now())"
            );
            return None;
        };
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

        let run_semantic = gateway.is_some()
            && allow_semantic
            && published_at >= semantic_cutoff
            && should_run_semantic_enrichment(
                &art.level,
                published_at,
                &art.title,
                art.content.chars().count(),
                theme_links.len(),
            );

        if let Some(gateway) = gateway.filter(|_| run_semantic) {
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
            match gateway.search_themes_normalized(&query, 3).await {
                Ok(hits) => {
                    semantic_provider = Some(format!("{}/hybrid-rerank", gateway.protocol()));
                    for h in hits {
                        if h.relevance_score < THEME_RELEVANCE_MIN_SCORE {
                            continue;
                        }
                        if seen_boards.insert(h.board_code.clone()) {
                            let bname = catalog
                                .board_names
                                .get(&h.board_code)
                                .cloned()
                                .unwrap_or_else(|| h.board_name.clone());
                            theme_links.push(EnrichedThemeLink {
                                board_code: h.board_code,
                                board_name: bname,
                                match_method: MatchMethod::RagHybridRerank,
                                relevance_score: Some(h.relevance_score),
                                matched_evidence: h.evidence,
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

            // Stage 2b: For top <= 2 matched concepts, find most business-relevant core stocks in parallel!
            if !semantic_failed && !theme_links.is_empty() {
                let mut seen_sec = HashSet::new();
                let top_codes: Vec<String> = theme_links
                    .iter()
                    .take(2)
                    .map(|tl| tl.board_code.clone())
                    .collect();
                let member_results = match top_codes.as_slice() {
                    [b0] => vec![(
                        b0.as_str(),
                        gateway.search_theme_members_normalized(b0, &query, 3).await,
                    )],
                    [b0, b1] => {
                        let (r0, r1) = tokio::join!(
                            gateway.search_theme_members_normalized(b0, &query, 3),
                            gateway.search_theme_members_normalized(b1, &query, 3),
                        );
                        vec![(b0.as_str(), r0), (b1.as_str(), r1)]
                    }
                    _ => Vec::new(),
                };
                for (b_code, res) in member_results {
                    match res {
                        Ok(mhits) => {
                            for mh in mhits {
                                if mh.relevance_score < MEMBER_RELEVANCE_MIN_SCORE {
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
                                        relevance_score: Some(mh.relevance_score),
                                        matched_evidence: mh.evidence,
                                    });
                                }
                            }
                        }
                        Err(e) => {
                            tracing::debug!(
                                public_id = %art.public_id,
                                board_code = %b_code,
                                error = %e,
                                "cn_theme_members search skipped"
                            );
                        }
                    }
                }
            }
        }

        let mut signal = classify_news_signal(&art.title, &art.content, &art.level, &art.source);
        let mut used_l2 = false;
        let mut l2_failed = false;

        // Stage 2c: PIT-safe 30-day novelty check + gated L2 structured extraction via
        // `knowledge-platform` / `wire_v1` (governed centrally by `DxDeployConfig`, gracefully degrades to L1).
        let l2_enabled = self
            .deploy_config()
            .binding(crate::infrastructure::ports::CapabilityId::LlmL2Extract)
            .mode
            != crate::infrastructure::deploy_config::CapabilityMode::Disabled;
        let run_l2 = gateway.is_some()
            && allow_semantic
            && !semantic_failed
            && published_at >= semantic_cutoff
            && (!theme_links.is_empty() || !stock_links.is_empty())
            && should_run_l2_signal_extraction(
                &signal,
                &art.level,
                published_at,
                &art.title,
                art.content.chars().count(),
            );
        if let Some(gateway) = gateway.filter(|_| run_l2) {
            let query_short: String = art.title.trim().chars().take(68).collect();
            let pit_before = published_at - Duration::seconds(1);
            let similar_hits = gateway
                .search_similar_news(&query_short, pit_before, 3, Some(&art.public_id))
                .await
                .unwrap_or_default();
            apply_historical_novelty_check(&mut signal, &similar_hits, published_at, &art.level);

            if l2_enabled {
                let context_lines: Vec<String> = similar_hits
                    .iter()
                    .take(3)
                    .map(|h| {
                        let date_tag = h
                            .published_at
                            .map(|dt| {
                                dt.with_timezone(&chrono_tz::Asia::Shanghai)
                                    .format("%Y-%m-%d")
                                    .to_string()
                            })
                            .unwrap_or_else(|| "历史".into());
                        format!(
                            "[{date_tag}] {}",
                            h.title.chars().take(120).collect::<String>()
                        )
                    })
                    .collect();
                let extract_text = format!(
                    "标题：{}\n等级：{}\n来源：{}\n正文：{}",
                    art.title.trim().chars().take(180).collect::<String>(),
                    art.level.trim(),
                    art.source.trim(),
                    art.content.trim().chars().take(600).collect::<String>(),
                );
                let schema = l2_extract_output_schema();
                match gateway
                    .extract_structured(
                        L2_EXTRACT_TASK_ID,
                        &extract_text,
                        &context_lines,
                        L2_EXTRACT_RUBRIC,
                        &schema,
                        256,
                    )
                    .await
                {
                    Ok(res) => {
                        if let Some(merged) =
                            merge_l2_signal_profile(&signal, &res.data, &art.level, &res.model)
                        {
                            signal = merged;
                            used_l2 = true;
                        } else {
                            l2_failed = true;
                            tracing::warn!(
                                public_id = %art.public_id,
                                "L2 extract payload failed domain merge; retaining L1 signal"
                            );
                        }
                    }
                    Err(e) => {
                        l2_failed = true;
                        tracing::debug!(
                            public_id = %art.public_id,
                            error = %e,
                            "L2 extract unavailable; gracefully retaining L1 signal"
                        );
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
            signal: Some(signal),
            enriched_at,
            content_hash: String::new(),
        };
        rec.content_hash = compute_enrichment_hash(&rec).unwrap_or_default();
        Some((rec, used_semantic, semantic_failed, used_l2, l2_failed))
    }
}
