//! Per-article lexical, semantic RAG, historical novelty, and L2 LLM signal enrichment pipeline.
use super::{EnrichmentCatalog, MEMBER_RELEVANCE_MIN_SCORE, THEME_RELEVANCE_MIN_SCORE};
use crate::{
    domain::{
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
    infrastructure::{
        knowledge_gateway::{CdcNewsArticle, KnowledgeGateway},
        store::PgStore,
    },
};
use chrono::{DateTime, Duration, Utc};
use std::collections::HashSet;

impl PgStore {
    pub(super) async fn enrich_single_article(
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
