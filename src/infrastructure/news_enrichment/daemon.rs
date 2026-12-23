//! Persistent CDC consumer daemon loop and ordered outbox batch drainer.
use super::{EnrichmentCatalog, EnrichmentRunStats};
use crate::{
    application::error::Result,
    infrastructure::{
        knowledge_gateway::{KnowledgeGateway, NewsFeedClient},
        store::PgStore,
    },
};
use chrono::{Duration, Utc};
use tokio::sync::watch;

impl PgStore {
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
    pub(super) async fn drain_cdc_batches(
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
}
