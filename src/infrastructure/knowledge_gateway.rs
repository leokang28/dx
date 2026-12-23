//! Anti-corruption HTTP/HTTPS service adapters for:
//!   1. Semantic retrieval & structured event extraction (`knowledge-platform` V2 & `wire_v1`).
//!   2. Authoritative news feed & CDC outbox (`news-feed-service` & `wire_v1`).
//!
//! Delegates all transport (HTTP/HTTPS TLS, Keep-Alive pooling, Auth headers, circuit breaking,
//! and secret redaction) to the unified `OutboundHttpClient` (RFC-0007 §2).
use crate::{
    application::error::Result,
    domain::{
        error::DomainError,
        news_enrichment::{
            SemanticMemberHit, SemanticThemeHit, SimilarNewsHit, parse_member_doc_id,
        },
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

pub const DEFAULT_KNOWLEDGE_URL: &str = "http://127.0.0.1:18090";
pub const DEFAULT_NEWS_FEED_URL: &str = "http://127.0.0.1:18040";

// ==================== knowledge-platform V2 Public Contract Adapter ====================

#[derive(Serialize)]
struct KpConstraint {
    field: String,
    operator: String,
    value: String,
}

#[derive(Serialize)]
struct KpBudgets {
    bm25: usize,
    dense: usize,
    fusion: usize,
    rerank: usize,
    limit: usize,
}

#[derive(Serialize)]
struct KpHybridSearchReq {
    query: String,
    profile: String,
    budgets: KpBudgets,
    constraints: Vec<KpConstraint>,
    failure_policy: String,
}

#[derive(Deserialize)]
struct KpChunkMeta {
    #[serde(default)]
    published_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct KpChunk {
    document_id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    metadata: Option<KpChunkMeta>,
}

#[derive(Deserialize)]
struct KpEvidenceItem {
    chunk: KpChunk,
    #[serde(default)]
    vector_similarity: Option<f64>,
    #[serde(default)]
    fusion_score: Option<f64>,
    #[serde(default)]
    rerank_score: Option<f64>,
}

#[derive(Deserialize)]
struct KpHybridSearchResp {
    #[serde(default)]
    evidence: Vec<KpEvidenceItem>,
}

#[derive(Serialize)]
struct KpExtractReq<'a> {
    task_id: &'a str,
    text: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    context: Vec<String>,
    rubric: &'a str,
    output_schema: &'a serde_json::Value,
    max_output_tokens: u32,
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
    client: OutboundHttpClient,
    protocol: String,
}

fn auth_from_binding(binding: &CapabilityBinding) -> OutboundAuth {
    let Some(token) = binding.resolved_token() else {
        return OutboundAuth::None;
    };
    let hdr = binding
        .auth_header
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Authorization");
    if hdr.eq_ignore_ascii_case("Authorization") {
        OutboundAuth::Bearer(token)
    } else {
        OutboundAuth::ApiKey {
            header: hdr.to_string(),
            value: token,
        }
    }
}

fn retry_policy_from_binding(binding: &CapabilityBinding) -> OutboundRetryPolicy {
    OutboundRetryPolicy {
        timeout: Duration::from_secs(binding.timeout_secs.clamp(1, 120)),
        max_retries: binding.max_retries.min(5),
        base_backoff: Duration::from_millis(200),
        cb_threshold: binding.circuit_breaker_threshold.clamp(1, 50),
        cb_cooldown: Duration::from_secs(binding.circuit_breaker_cooldown_secs.clamp(5, 600)),
    }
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
        let client = OutboundHttpClient::new(
            url,
            auth_from_binding(binding),
            retry_policy_from_binding(binding),
        )
        .ok()?;
        Some(Self {
            client,
            protocol: binding.provider.as_str().to_string(),
        })
    }

    pub fn from_env() -> Option<Self> {
        let raw = std::env::var("DX_KNOWLEDGE_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_KNOWLEDGE_URL.into());
        Self::from_url(&raw).ok()
    }

    pub fn protocol(&self) -> &str {
        &self.protocol
    }

    async fn search_v2(&self, corpus: &str, req: &KpHybridSearchReq) -> Result<KpHybridSearchResp> {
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

    /// Search historical similar news strictly BEFORE `before` (point-in-time safe!).
    /// Supports both `wire_v1` (`POST /v1/search/similar-news`) and `knowledge_platform_v2`.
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

// ==================== news-feed-service CDC Outbox Contract Client ====================

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdcNewsArticle {
    pub public_id: String,
    pub source: String,
    pub title: String,
    pub content: String,
    pub published_at: String,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub primary_topic: String,
    #[serde(default)]
    pub score: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdcOutboxItem {
    pub seq: i64,
    pub op: String,
    pub public_id: String,
    pub article: Option<CdcNewsArticle>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdcOutboxBatch {
    pub after_seq: i64,
    pub next_seq: i64,
    pub max_seq: i64,
    pub has_more: bool,
    pub items: Vec<CdcOutboxItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CdcCursorResp {
    last_seq: i64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsPageResp {
    #[serde(default)]
    pub list: Vec<CdcNewsArticle>,
    #[serde(default)]
    pub total: usize,
}

fn percent_encode_rfc3339(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct NewsFeedClient {
    client: OutboundHttpClient,
    protocol: String,
}

impl NewsFeedClient {
    pub fn from_url(raw_url: &str) -> Result<Self> {
        let client = OutboundHttpClient::new(
            raw_url,
            OutboundAuth::None,
            OutboundRetryPolicy {
                timeout: Duration::from_secs(15),
                max_retries: 1,
                ..OutboundRetryPolicy::default()
            },
        )?;
        Ok(Self {
            client,
            protocol: "news_feed_v1".into(),
        })
    }

    /// Construct from a `CapabilityBinding` honoring Tombstone semantics.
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
        let client = OutboundHttpClient::new(
            url,
            auth_from_binding(binding),
            retry_policy_from_binding(binding),
        )
        .ok()?;
        Some(Self {
            client,
            protocol: binding.provider.as_str().to_string(),
        })
    }

    pub fn protocol(&self) -> &str {
        &self.protocol
    }

    pub async fn get_cursor(&self, consumer_id: &str) -> Result<i64> {
        let path = format!("/v1/news/cdc-cursors/{consumer_id}");
        let resp = self.client.request("GET", &path, None, &[]).await?;
        let (status, bytes) = (resp.status, resp.body);
        if status == 404 {
            return Ok(0);
        }
        if status != 200 {
            tracing::warn!(status, consumer_id, "news-feed-service get_cursor non-200");
            return Err(DomainError::new(
                "upstream_error",
                "news_feed_service",
                "get_cursor returned non-200 status",
            )
            .into());
        }
        let parsed: CdcCursorResp = serde_json::from_slice(&bytes).map_err(|_| {
            DomainError::new(
                "upstream_decode",
                "news_feed_service",
                "invalid cursor json",
            )
        })?;
        Ok(parsed.last_seq.max(0))
    }

    pub async fn put_cursor(&self, consumer_id: &str, last_seq: i64) -> Result<()> {
        let path = format!("/v1/news/cdc-cursors/{consumer_id}");
        let body =
            serde_json::to_vec(&serde_json::json!({ "lastSeq": last_seq })).expect("valid json");
        let resp = self.client.request("PUT", &path, Some(&body), &[]).await?;
        let (status, bytes) = (resp.status, resp.body);
        if status != 200 && status != 204 {
            let msg: String = String::from_utf8_lossy(&bytes).chars().take(160).collect();
            tracing::warn!(status, consumer_id, body = %msg, "news-feed-service put_cursor non-200");
            return Err(DomainError::new(
                "upstream_error",
                "news_feed_service",
                "put_cursor returned non-200 status",
            )
            .into());
        }
        Ok(())
    }

    pub async fn fetch_cdc_outbox(&self, after_seq: i64, limit: usize) -> Result<CdcOutboxBatch> {
        let lim = limit.clamp(1, 200);
        let path = format!("/v1/news/cdc-outbox?after_seq={after_seq}&limit={lim}");
        let resp = self.client.request("GET", &path, None, &[]).await?;
        let (status, bytes) = (resp.status, resp.body);
        if status != 200 {
            tracing::warn!(
                status,
                after_seq,
                "news-feed-service fetch_cdc_outbox non-200"
            );
            return Err(DomainError::new(
                "upstream_error",
                "news_feed_service",
                "fetch_cdc_outbox returned non-200 status",
            )
            .into());
        }
        serde_json::from_slice(&bytes).map_err(|e| {
            tracing::debug!(error = %e, "invalid outbox batch json");
            DomainError::new(
                "upstream_decode",
                "news_feed_service",
                "invalid outbox batch json",
            )
            .into()
        })
    }

    /// Fetch all authoritative news articles in `[from, to]` via `news-feed-service` `/v1/news/page`.
    /// Automatically bisects the time window if a span exceeds the 5,000-article page cap, and
    /// returns an explicit error (triggering upstream fallback) if a span still hits the cap.
    pub async fn fetch_articles_in_window(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<CdcNewsArticle>> {
        use std::collections::HashSet;
        let mut all = Vec::new();
        let mut seen = HashSet::new();
        let mut stack: Vec<(DateTime<Utc>, DateTime<Utc>, u8)> = vec![(from, to, 0)];
        while let Some((win_from, win_to, depth)) = stack.pop() {
            let from_enc = percent_encode_rfc3339(&win_from.to_rfc3339());
            let to_enc = percent_encode_rfc3339(&win_to.to_rfc3339());
            let mut chunk = Vec::new();
            let mut page = 1usize;
            let mut truncated = false;
            let mut total_reported = 0usize;
            const MAX_PAGES: usize = 50;
            const PAGE_SIZE: usize = 100;
            while page <= MAX_PAGES {
                let path = format!(
                    "/v1/news/page?page={page}&pageSize={PAGE_SIZE}&from={from_enc}&to={to_enc}"
                );
                let resp = self.client.request("GET", &path, None, &[]).await?;
                let (status, bytes) = (resp.status, resp.body);
                if status != 200 {
                    tracing::warn!(
                        status,
                        page,
                        "news-feed-service fetch_articles_in_window non-200"
                    );
                    return Err(DomainError::new(
                        "upstream_error",
                        "news_feed_service",
                        "fetch_articles_in_window returned non-200 status",
                    )
                    .into());
                }
                let parsed: NewsPageResp = serde_json::from_slice(&bytes).map_err(|e| {
                    tracing::debug!(error = %e, "invalid news page window json");
                    DomainError::new("upstream_decode", "news_feed_service", "invalid page json")
                })?;
                if parsed.total > total_reported {
                    total_reported = parsed.total;
                }
                let batch_len = parsed.list.len();
                chunk.extend(parsed.list);
                if batch_len < PAGE_SIZE || (parsed.total > 0 && chunk.len() >= parsed.total) {
                    break;
                }
                if page == MAX_PAGES {
                    truncated = true;
                    break;
                }
                page += 1;
            }
            if truncated || (total_reported > 0 && chunk.len() < total_reported) {
                let span_secs = (win_to - win_from).num_seconds();
                if depth < 6 && span_secs >= 2 {
                    let mid = win_from + chrono::Duration::seconds(span_secs / 2);
                    tracing::warn!(
                        from = %win_from,
                        to = %win_to,
                        fetched = chunk.len(),
                        total = total_reported,
                        depth,
                        "news-feed-service window exceeded 5000-article cap; bisecting"
                    );
                    // Push right half first so left half pops in chronological order.
                    stack.push((mid, win_to, depth + 1));
                    stack.push((win_from, mid, depth + 1));
                    continue;
                }
                tracing::warn!(
                    from = %win_from,
                    to = %win_to,
                    fetched = chunk.len(),
                    total = total_reported,
                    depth,
                    "news-feed-service window truncated after max bisection depth"
                );
                return Err(DomainError::new(
                    "upstream_truncated",
                    "news_feed_service",
                    "news window exceeded 5000-article cap even after bisection",
                )
                .into());
            }
            for art in chunk {
                if seen.insert(art.public_id.clone()) {
                    all.push(art);
                }
            }
        }
        Ok(all)
    }

    pub fn from_env() -> Option<Self> {
        let raw = std::env::var("DX_NEWS_FEED_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_NEWS_FEED_URL.into());
        Self::from_url(&raw).ok()
    }

    pub async fn search_by_keyword(
        &self,
        keyword: &str,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<CdcNewsArticle>> {
        let kw = keyword.trim();
        if kw.is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 100);
        let kw_enc = percent_encode_utf8(kw);
        let from_enc = percent_encode_rfc3339(&from.to_rfc3339());
        let to_enc = percent_encode_rfc3339(&to.to_rfc3339());
        let path = format!(
            "/v1/news/page?page=1&pageSize={lim}&keyword={kw_enc}&from={from_enc}&to={to_enc}"
        );
        let resp = self.client.request("GET", &path, None, &[]).await?;
        let (status, bytes) = (resp.status, resp.body);
        if status != 200 {
            tracing::warn!(status, keyword = %kw, "news-feed-service search_by_keyword non-200");
            return Err(DomainError::new(
                "upstream_error",
                "news_feed_service",
                "search_by_keyword returned non-200 status",
            )
            .into());
        }
        let parsed: NewsPageResp = serde_json::from_slice(&bytes).map_err(|e| {
            tracing::debug!(error = %e, "invalid search page json");
            DomainError::new("upstream_decode", "news_feed_service", "invalid page json")
        })?;
        Ok(parsed.list)
    }

    pub async fn fetch_recent_page(&self, limit: usize) -> Result<Vec<CdcNewsArticle>> {
        let lim = limit.clamp(1, 200);
        let path = format!("/v1/news/page?limit={lim}");
        let resp = self.client.request("GET", &path, None, &[]).await?;
        let (status, bytes) = (resp.status, resp.body);
        if status != 200 {
            tracing::warn!(status, "news-feed-service fetch_recent_page non-200");
            return Err(DomainError::new(
                "upstream_error",
                "news_feed_service",
                "fetch_recent_page returned non-200 status",
            )
            .into());
        }
        let parsed: NewsPageResp = serde_json::from_slice(&bytes).map_err(|e| {
            tracing::debug!(error = %e, "invalid page json");
            DomainError::new("upstream_decode", "news_feed_service", "invalid page json")
        })?;
        Ok(parsed.list)
    }
}

fn percent_encode_utf8(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 3);
    for b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn wire_v1_similar_news_enforces_client_side_pit_cutoff() {
        use axum::{Json, Router, routing::post};
        let app = Router::new().route(
            "/v1/search/similar-news",
            post(|| async {
                Json(serde_json::json!({
                    "items": [
                        {
                            "public_id": "past-1",
                            "published_at": "2026-12-01T08:00:00Z",
                            "title": "过往政策",
                            "snippet": "合法历史新闻",
                            "similarity_score": 0.88
                        },
                        {
                            "public_id": "future-leak",
                            "published_at": "2026-12-20T09:00:00Z",
                            "title": "未来新闻",
                            "snippet": "必须被客户端PIT过滤",
                            "similarity_score": 0.99
                        }
                    ]
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let binding = CapabilityBinding {
            mode: CapabilityMode::External,
            provider: crate::infrastructure::ports::CapabilityProvider::WireV1,
            url: Some(format!("http://{addr}")),
            ..CapabilityBinding::default()
        };
        let gw = KnowledgeGateway::from_binding(&binding).unwrap();
        let cutoff = DateTime::parse_from_rfc3339("2026-12-10T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let hits = gw
            .search_similar_news("算力政策", cutoff, 5, None)
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].public_id, "past-1");
        server.abort();
    }

    #[tokio::test]
    async fn extract_structured_roundtrips_against_local_http_contract() {
        use axum::{Json, Router, routing::post};
        let app = Router::new().route(
            "/v2/extract",
            post(|Json(body): Json<serde_json::Value>| async move {
                assert_eq!(body["task_id"], "dx-news-signal-l2-v1");
                assert!(body["output_schema"]["properties"]["authority_tier"].is_object());
                Json(serde_json::json!({
                    "task_id": "dx-news-signal-l2-v1",
                    "data": {
                        "authority_tier": "T1",
                        "horizon": "structural",
                        "novelty": "first_or_upgrade",
                        "notice_flag": "none",
                        "reason": "中央经济工作会议定调"
                    },
                    "schema_valid": true,
                    "model": "deepseek-flash",
                    "prompt_version": "structured-extract-v1",
                    "repaired": false,
                    "elapsed_ms": 12,
                    "attempts": []
                }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let gw = KnowledgeGateway::from_url(&format!("http://{addr}")).unwrap();
        let schema = crate::domain::news_scoring::l2_extract_output_schema();
        let res = gw
            .extract_structured(
                "dx-news-signal-l2-v1",
                "中央经济工作会议：扩大内需",
                &[],
                "rubric",
                &schema,
                256,
            )
            .await
            .unwrap();
        assert!(res.schema_valid);
        assert_eq!(res.model, "deepseek-flash");
        assert_eq!(res.data["authority_tier"], "T1");
        server.abort();
    }

    #[tokio::test]
    async fn http_pool_reuses_keep_alive_connection_and_recovers_from_stale_close() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let accepts = Arc::new(AtomicUsize::new(0));
        let accepts_srv = accepts.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let conn_num = accepts_srv.fetch_add(1, Ordering::SeqCst) + 1;
                tokio::spawn(async move {
                    let mut req_on_conn = 0usize;
                    let mut buf = [0u8; 2048];
                    while let Ok(n) = sock.read(&mut buf).await {
                        if n == 0 {
                            break;
                        }
                        req_on_conn += 1;
                        let body = format!("{{\"lastSeq\":{}}}", conn_num * 10 + req_on_conn);
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        if sock.write_all(resp.as_bytes()).await.is_err() {
                            break;
                        }
                        // Close after 2 requests on conn #1 to exercise stale-socket auto-retry.
                        if conn_num == 1 && req_on_conn >= 2 {
                            break;
                        }
                    }
                });
            }
        });

        let client = NewsFeedClient::from_url(&format!("http://{addr}")).unwrap();
        let s1 = client.get_cursor("c1").await.unwrap();
        let s2 = client.get_cursor("c1").await.unwrap();
        assert_eq!(s1, 11);
        assert_eq!(s2, 12);
        assert_eq!(
            accepts.load(Ordering::SeqCst),
            1,
            "two sequential calls should reuse a single keep-alive TCP connection"
        );

        // Give server a moment to close conn #1 after its 2nd response, then verify seamless retry.
        tokio::time::sleep(Duration::from_millis(30)).await;
        let s3 = client.get_cursor("c1").await.unwrap();
        assert_eq!(s3, 21);
        assert_eq!(accepts.load(Ordering::SeqCst), 2);
        server.abort();
    }
}
