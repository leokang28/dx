//! Asynchronous CDC News Enrichment Worker & `dx_v2.news_enrichment` Persistence.
//!
//! Strictly follows Event-Driven Service Boundaries (Option A):
//!   1. Consumes authoritative CDC outbox from `news-feed-service` (`18040`) using a durable
//!      consumer cursor (`dx-news-enrichment`).
//!   2. Calls ONLY `knowledge-platform` (`18090`) public V2 search API over `cn_themes` and
//!      `cn_theme_members` corpora (never touches private TEI/Qdrant ports).
//!   3. Persists content-hashed `NewsEnrichmentRecord` rows into `dx_v2.news_enrichment`,
//!      consumed at 0ms RAG latency by `daily_brief`.
mod daemon;
mod enricher;

use super::{
    knowledge_gateway::{KnowledgeGateway, NewsFeedClient},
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
        news_enrichment::{NewsEnrichmentRecord, compute_enrichment_hash},
    },
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::Row;
use std::collections::HashMap;

pub const DEFAULT_CDC_CONSUMER_ID: &str = "dx-news-enrichment";
/// Normalized `[0.0, 1.0]` relevance score thresholds (equivalent to `sigmoid(0.60) ≈ 0.645`
/// and `sigmoid(0.0) = 0.50`, vendor-agnostic per RFC-0007 §3).
pub(super) const THEME_RELEVANCE_MIN_SCORE: f64 = 0.645;
pub(super) const MEMBER_RELEVANCE_MIN_SCORE: f64 = 0.50;

pub(super) struct EnrichmentCatalog {
    pub(super) cls_index: BoardKeywordIndex,
    pub(super) board_names: HashMap<String, String>,
    pub(super) member_names: HashMap<(String, String), String>,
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
    pub(super) async fn load_enrichment_catalog(&self) -> Result<EnrichmentCatalog> {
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

    pub(super) fn resolve_cdc_feed_client(
        &self,
        cli_url_override: Option<&str>,
    ) -> Result<NewsFeedClient> {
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

    pub(super) fn resolve_enrichment_gateway(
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
}
