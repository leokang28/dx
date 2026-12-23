//! `KnowledgeGateway` client, wire DTOs, and theme / member semantic retrieval methods.
use crate::{
    application::error::Result,
    domain::{
        error::DomainError,
        news_enrichment::{SemanticMemberHit, SemanticThemeHit, parse_member_doc_id},
    },
    infrastructure::{
        deploy_config::{CapabilityBinding, CapabilityMode},
        http_client::{OutboundAuth, OutboundHttpClient, OutboundRetryPolicy},
        ports::{NormalizedMemberHit, NormalizedThemeHit, normalize_logit_to_unit_score},
    },
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize)]
pub(super) struct KpConstraint {
    pub(super) field: String,
    pub(super) operator: String,
    pub(super) value: String,
}

#[derive(Serialize)]
pub(super) struct KpBudgets {
    pub(super) bm25: usize,
    pub(super) dense: usize,
    pub(super) fusion: usize,
    pub(super) rerank: usize,
    pub(super) limit: usize,
}

#[derive(Serialize)]
pub(super) struct KpHybridSearchReq {
    pub(super) query: String,
    pub(super) profile: String,
    pub(super) budgets: KpBudgets,
    pub(super) constraints: Vec<KpConstraint>,
    pub(super) failure_policy: String,
}

#[derive(Deserialize)]
pub(super) struct KpChunkMeta {
    #[serde(default)]
    pub(super) published_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
pub(super) struct KpChunk {
    pub(super) document_id: String,
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) text: String,
    #[serde(default)]
    pub(super) metadata: Option<KpChunkMeta>,
}

#[derive(Deserialize)]
pub(super) struct KpEvidenceItem {
    pub(super) chunk: KpChunk,
    #[serde(default)]
    pub(super) vector_similarity: Option<f64>,
    #[serde(default)]
    pub(super) fusion_score: Option<f64>,
    #[serde(default)]
    pub(super) rerank_score: Option<f64>,
}

#[derive(Deserialize)]
pub(super) struct KpHybridSearchResp {
    #[serde(default)]
    pub(super) evidence: Vec<KpEvidenceItem>,
}

#[derive(Serialize)]
pub(super) struct KpExtractReq<'a> {
    pub(super) task_id: &'a str,
    pub(super) text: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) context: Vec<String>,
    pub(super) rubric: &'a str,
    pub(super) output_schema: &'a serde_json::Value,
    pub(super) max_output_tokens: u32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct StructuredExtractResult {
    pub task_id: String,
    pub data: serde_json::Value,
    pub schema_valid: bool,
    pub model: String,
    pub prompt_version: String,
    #[serde(default)]
    pub repaired: bool,
}

/// Strictly decoupled client calling ONLY `knowledge-platform`'s public HTTP API (`18090`),
/// backed by a shared HTTP/1.1 Keep-Alive connection pool.
#[derive(Clone, Debug)]
pub struct KnowledgeGateway {
    pub(super) client: OutboundHttpClient,
    pub(super) protocol: String,
}

impl KnowledgeGateway {
    pub fn from_url(raw_url: &str) -> Result<Self> {
        let client = OutboundHttpClient::new(
            raw_url,
            OutboundAuth::None,
            OutboundRetryPolicy {
                timeout: Duration::from_secs(20),
                max_retries: 0,
                ..OutboundRetryPolicy::default()
            },
        )?;
        Ok(Self {
            client,
            protocol: "knowledge_platform_v2".into(),
        })
    }

    /// Construct from a `CapabilityBinding` enforcing Tombstone semantics (returns `None` when
    /// disabled or when an explicit `external` binding lacks URL or required `token_env`).
    pub fn from_binding(binding: &CapabilityBinding) -> Option<Self> {
        if binding.mode == CapabilityMode::Disabled {
            return None;
        }
        let url = binding
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        if let Some(ref tok_env) = binding.token_env
            && !tok_env.trim().is_empty()
            && binding.resolved_token().is_none()
        {
            return None;
        }
        let client =
            OutboundHttpClient::new(url, binding.to_outbound_auth(), binding.to_retry_policy())
                .ok()?;
        Some(Self {
            client,
            protocol: binding.provider.as_str().to_string(),
        })
    }

    pub fn protocol(&self) -> &str {
        &self.protocol
    }

    pub(super) async fn search_v2(
        &self,
        corpus: &str,
        req: &KpHybridSearchReq,
    ) -> Result<KpHybridSearchResp> {
        let body = serde_json::to_vec(req)
            .map_err(|_| DomainError::invalid("search_req", "failed to serialize search req"))?;
        let path = format!("/v2/corpora/{corpus}/search");
        // Bounded retry on HTTP 409 Conflict (live CDC source revision moved during query).
        for attempt in 0..3u8 {
            let resp = self.client.request("POST", &path, Some(&body), &[]).await?;
            let (status, resp_bytes) = (resp.status, resp.body);
            if status == 200 {
                let parsed: KpHybridSearchResp =
                    serde_json::from_slice(&resp_bytes).map_err(|e| {
                        tracing::debug!(error = %e, "invalid V2 search response");
                        DomainError::new(
                            "upstream_decode",
                            "knowledge_platform",
                            "invalid V2 search response json",
                        )
                    })?;
                return Ok(parsed);
            }
            if status == 409 && attempt < 2 {
                tokio::time::sleep(Duration::from_millis(250 * u64::from(attempt + 1))).await;
                continue;
            }
            let snippet: String = String::from_utf8_lossy(&resp_bytes)
                .chars()
                .take(200)
                .collect();
            tracing::warn!(status, corpus, body = %snippet, "knowledge-platform V2 search error");
            return Err(DomainError::new(
                "upstream_error",
                "knowledge_platform",
                "knowledge-platform returned non-200 status",
            )
            .into());
        }
        Err(DomainError::new(
            "upstream_conflict",
            "knowledge_platform",
            "exceeded 409 conflict retries",
        )
        .into())
    }

    /// Port-normalized theme search (`relevance_score ∈ [0.0, 1.0]`, RFC-0007 §3 & RFC-0008 §3.3).
    /// Supports both `wire_v1` (`POST /v1/search/themes`) and `knowledge_platform_v2`.
    pub async fn search_themes_normalized(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<NormalizedThemeHit>> {
        if self.protocol == "wire_v1" {
            let body = serde_json::to_vec(&serde_json::json!({
                "query": query.trim(),
                "limit": limit.clamp(1, 10),
            }))
            .expect("valid json");
            let resp = self
                .client
                .request("POST", "/v1/search/themes", Some(&body), &[])
                .await?;
            if resp.status != 200 {
                return Err(DomainError::new(
                    "upstream_error",
                    "semantic_search",
                    "wire_v1 search/themes returned non-200 status",
                )
                .into());
            }
            #[derive(Deserialize)]
            struct WireResp {
                #[serde(default)]
                items: Vec<NormalizedThemeHit>,
            }
            let parsed: WireResp = serde_json::from_slice(&resp.body).map_err(|_| {
                DomainError::new("upstream_decode", "semantic_search", "invalid wire_v1 json")
            })?;
            return Ok(parsed
                .items
                .into_iter()
                .filter(|h| h.relevance_score.is_finite())
                .map(|mut h| {
                    h.relevance_score = h.relevance_score.clamp(0.0, 1.0);
                    h
                })
                .collect());
        }
        let raw = self.search_themes(query, limit).await?;
        Ok(raw
            .into_iter()
            .filter_map(|h| {
                let logit = h.rerank_score?;
                Some(NormalizedThemeHit {
                    board_code: h.board_code,
                    board_name: h.title,
                    relevance_score: normalize_logit_to_unit_score(logit),
                    evidence: format!("rerank={logit:.2}"),
                })
            })
            .collect())
    }

    /// Port-normalized theme-member search (`relevance_score ∈ [0.0, 1.0]`, RFC-0007 §3).
    pub async fn search_theme_members_normalized(
        &self,
        board_code: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<NormalizedMemberHit>> {
        if self.protocol == "wire_v1" {
            let body = serde_json::to_vec(&serde_json::json!({
                "board_code": board_code.trim(),
                "query": query.trim(),
                "limit": limit.clamp(1, 10),
            }))
            .expect("valid json");
            let resp = self
                .client
                .request("POST", "/v1/search/theme-members", Some(&body), &[])
                .await?;
            if resp.status != 200 {
                return Err(DomainError::new(
                    "upstream_error",
                    "semantic_search",
                    "wire_v1 search/theme-members returned non-200 status",
                )
                .into());
            }
            #[derive(Deserialize)]
            struct WireResp {
                #[serde(default)]
                items: Vec<NormalizedMemberHit>,
            }
            let parsed: WireResp = serde_json::from_slice(&resp.body).map_err(|_| {
                DomainError::new("upstream_decode", "semantic_search", "invalid wire_v1 json")
            })?;
            return Ok(parsed
                .items
                .into_iter()
                .filter(|h| h.relevance_score.is_finite())
                .map(|mut h| {
                    h.relevance_score = h.relevance_score.clamp(0.0, 1.0);
                    h
                })
                .collect());
        }
        let raw = self.search_theme_members(board_code, query, limit).await?;
        Ok(raw
            .into_iter()
            .filter_map(|h| {
                let logit = h.rerank_score?;
                Some(NormalizedMemberHit {
                    board_code: h.board_code,
                    security_id: h.security_id,
                    relevance_score: normalize_logit_to_unit_score(logit),
                    evidence: format!("rerank={logit:.2}"),
                })
            })
            .collect())
    }

    /// Match a news query against the `cn_themes` corpus (398 CLS concept profiles).
    pub async fn search_themes(&self, query: &str, limit: usize) -> Result<Vec<SemanticThemeHit>> {
        // Keep query strictly under knowledge-platform's 96-reranker-token budget.
        let q: String = query.trim().chars().take(68).collect();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 10);
        let req = KpHybridSearchReq {
            query: q,
            profile: "hybrid-rerank-v2".into(),
            budgets: KpBudgets {
                bm25: 18,
                dense: 18,
                fusion: 16,
                rerank: 10,
                limit: (lim * 2).clamp(6, 15),
            },
            constraints: Vec::new(),
            failure_policy: "allow_partial".into(),
        };
        let resp = self.search_v2("cn_themes", &req).await?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(lim);
        for ev in resp.evidence {
            if !seen.insert(ev.chunk.document_id.clone()) {
                continue;
            }
            out.push(SemanticThemeHit {
                board_code: ev.chunk.document_id,
                title: ev.chunk.title,
                rerank_score: ev.rerank_score,
                fusion_score: ev.fusion_score,
                vector_similarity: ev.vector_similarity,
                snippet: ev.chunk.text.chars().take(160).collect(),
            });
            if out.len() >= lim {
                break;
            }
        }
        Ok(out)
    }

    /// Match a news query against `cn_theme_members` strictly scoped to a single `board_code`.
    pub async fn search_theme_members(
        &self,
        board_code: &str,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SemanticMemberHit>> {
        let q: String = query.trim().chars().take(68).collect();
        if q.is_empty() || board_code.trim().is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 10);
        let req = KpHybridSearchReq {
            query: q,
            profile: "hybrid-rerank-v2".into(),
            budgets: KpBudgets {
                bm25: 15,
                dense: 15,
                fusion: 12,
                rerank: 8.max(lim),
                limit: (lim * 2).clamp(6, 15),
            },
            constraints: vec![KpConstraint {
                field: "source".into(),
                operator: "eq".into(),
                value: board_code.trim().to_string(),
            }],
            failure_policy: "allow_partial".into(),
        };
        let resp = self.search_v2("cn_theme_members", &req).await?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::with_capacity(lim);
        for ev in resp.evidence {
            if let Some((b_code, sec_id)) = parse_member_doc_id(&ev.chunk.document_id) {
                if !seen.insert(sec_id.clone()) {
                    continue;
                }
                out.push(SemanticMemberHit {
                    board_code: b_code,
                    security_id: sec_id,
                    title: ev.chunk.title,
                    rerank_score: ev.rerank_score,
                    fusion_score: ev.fusion_score,
                    vector_similarity: ev.vector_similarity,
                    snippet: ev.chunk.text.chars().take(180).collect(),
                });
                if out.len() >= lim {
                    break;
                }
            }
        }
        Ok(out)
    }
}
