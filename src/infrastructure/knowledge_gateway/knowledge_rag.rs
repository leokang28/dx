//! PIT similar-news search and L2 structured event extraction on `KnowledgeGateway`.
use super::knowledge::{
    KnowledgeGateway, KpBudgets, KpConstraint, KpExtractReq, KpHybridSearchReq,
    StructuredExtractResult,
};
use crate::{
    application::error::Result,
    domain::{error::DomainError, news_enrichment::SimilarNewsHit},
};
use chrono::{DateTime, Utc};
use serde::Deserialize;

impl KnowledgeGateway {
    pub async fn search_similar_news(
        &self,
        query: &str,
        before: DateTime<Utc>,
        limit: usize,
        exclude_public_id: Option<&str>,
    ) -> Result<Vec<SimilarNewsHit>> {
        let lim = limit.clamp(1, 15);
        if self.protocol == "wire_v1" {
            let q = query.trim();
            if q.is_empty() {
                return Ok(Vec::new());
            }
            let body = serde_json::to_vec(&serde_json::json!({
                "query": q,
                "before": before.to_rfc3339(),
                "exclude_public_id": exclude_public_id,
                "limit": lim,
            }))
            .expect("valid json");
            let resp = self
                .client
                .request("POST", "/v1/search/similar-news", Some(&body), &[])
                .await?;
            if resp.status != 200 {
                return Err(DomainError::new(
                    "upstream_error",
                    "semantic_search",
                    "wire_v1 search/similar-news returned non-200 status",
                )
                .into());
            }
            #[derive(Deserialize)]
            struct WireItem {
                public_id: String,
                published_at: Option<String>,
                title: String,
                #[serde(default)]
                snippet: String,
                #[serde(default)]
                similarity_score: Option<f64>,
            }
            #[derive(Deserialize)]
            struct WireResp {
                #[serde(default)]
                items: Vec<WireItem>,
            }
            let parsed: WireResp = serde_json::from_slice(&resp.body).map_err(|_| {
                DomainError::new("upstream_decode", "semantic_search", "invalid wire_v1 json")
            })?;
            let mut out = Vec::new();
            for it in parsed.items {
                if exclude_public_id.is_some_and(|ex| ex == it.public_id) {
                    continue;
                }
                let parsed_pub = it
                    .published_at
                    .as_deref()
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|dt| dt.with_timezone(&Utc));
                // Enforce client-side PIT boundary even against untrusted external wire_v1 servers.
                if parsed_pub.is_some_and(|dt| dt >= before) {
                    continue;
                }
                out.push(SimilarNewsHit {
                    public_id: it.public_id,
                    published_at: parsed_pub,
                    title: it.title,
                    snippet: it.snippet.chars().take(200).collect(),
                    rerank_score: None,
                    fusion_score: None,
                    vector_similarity: it.similarity_score,
                });
                if out.len() >= lim {
                    break;
                }
            }
            return Ok(out);
        }
        let q: String = query.trim().chars().take(68).collect();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let req = KpHybridSearchReq {
            query: q,
            profile: "hybrid-v2".into(),
            budgets: KpBudgets {
                bm25: 25,
                dense: 25,
                fusion: 25,
                rerank: 15,
                limit: (lim + 2).min(20),
            },
            constraints: vec![KpConstraint {
                field: "published_at".into(),
                operator: "lt".into(),
                value: before.to_rfc3339(),
            }],
            failure_policy: "allow_partial".into(),
        };
        let resp = self.search_v2("news", &req).await?;
        let mut out = Vec::new();
        for ev in resp.evidence {
            if exclude_public_id.is_some_and(|ex| ex == ev.chunk.document_id) {
                continue;
            }
            out.push(SimilarNewsHit {
                public_id: ev.chunk.document_id,
                published_at: ev.chunk.metadata.and_then(|m| m.published_at),
                title: ev.chunk.title,
                snippet: ev.chunk.text.chars().take(200).collect(),
                rerank_score: ev.rerank_score,
                fusion_score: ev.fusion_score,
                vector_similarity: ev.vector_similarity,
            });
            if out.len() >= lim {
                break;
            }
        }
        Ok(out)
    }

    /// Call `knowledge-platform`'s domain-agnostic `POST /v2/extract` endpoint with a
    /// caller-declared rubric and JSON Schema (over unified TLS/Auth OutboundHttpClient).
    pub async fn extract_structured(
        &self,
        task_id: &str,
        text: &str,
        context: &[String],
        rubric: &str,
        output_schema: &serde_json::Value,
        max_output_tokens: u32,
    ) -> Result<StructuredExtractResult> {
        let req = KpExtractReq {
            task_id,
            text,
            context: context.to_vec(),
            rubric,
            output_schema,
            max_output_tokens,
        };
        let body = serde_json::to_vec(&req)
            .map_err(|_| DomainError::invalid("extract_req", "failed to serialize extract req"))?;
        let resp = self
            .client
            .request("POST", "/v2/extract", Some(&body), &[])
            .await?;
        let (status, resp_bytes) = (resp.status, resp.body);
        if status != 200 {
            let snippet: String = String::from_utf8_lossy(&resp_bytes)
                .chars()
                .take(200)
                .collect();
            tracing::warn!(status, task_id, body = %snippet, "knowledge-platform V2 extract error");
            return Err(DomainError::new(
                "upstream_error",
                "knowledge_platform",
                "knowledge-platform /v2/extract returned non-200 status",
            )
            .into());
        }
        let parsed: StructuredExtractResult = serde_json::from_slice(&resp_bytes).map_err(|e| {
            tracing::debug!(error = %e, "invalid V2 extract response json");
            DomainError::new(
                "upstream_decode",
                "knowledge_platform",
                "invalid V2 extract response json",
            )
        })?;
        if !parsed.schema_valid {
            return Err(DomainError::new(
                "upstream_invalid",
                "knowledge_platform",
                "extract response marked schema_valid=false",
            )
            .into());
        }
        Ok(parsed)
    }
}
