//! Anti-corruption HTTP/1.1 service adapters for:
//!   1. `knowledge-platform` (`127.0.0.1:18090`, public V2 hybrid retrieval contract ONLY;
//!      never accesses private TEI/Qdrant/search-engine internal ports).
//!   2. `news-feed-service` (`127.0.0.1:18040`, official CDC Outbox & consumer cursor API).
//!
//! Uses pure `tokio::net::TcpStream` with strict timeouts, bounded `409 Conflict` retries,
//! and zero extra third-party crates (`Cargo.lock` stays completely untouched).
use crate::{
    application::error::{AppError, Result},
    domain::{
        error::DomainError,
        news_enrichment::{
            SemanticMemberHit, SemanticThemeHit, SimilarNewsHit, parse_member_doc_id,
        },
    },
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

pub const DEFAULT_KNOWLEDGE_URL: &str = "http://127.0.0.1:18090";
pub const DEFAULT_NEWS_FEED_URL: &str = "http://127.0.0.1:18040";
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
struct ParsedHttpUrl {
    host: String,
    port: u16,
    base_path: String,
}

fn parse_http_url(raw: &str) -> Result<ParsedHttpUrl> {
    let trimmed = raw.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| DomainError::invalid("service_url", "only http:// local URLs supported"))?;
    let (host_port, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, String::new()),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => {
            let port: u16 = p
                .parse()
                .map_err(|_| DomainError::invalid("service_url", "invalid port"))?;
            (h.to_string(), port)
        }
        None => (host_port.to_string(), 80),
    };
    if host.is_empty() {
        return Err(DomainError::invalid("service_url", "missing host").into());
    }
    Ok(ParsedHttpUrl {
        host,
        port,
        base_path,
    })
}

fn decode_chunked(raw: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < raw.len() {
        let Some(crlf) = raw[pos..].windows(2).position(|w| w == b"\r\n") else {
            return Err(
                DomainError::new("http_client", "chunked", "malformed chunk header").into(),
            );
        };
        let len_str = std::str::from_utf8(&raw[pos..pos + crlf])
            .map_err(|_| DomainError::new("http_client", "chunked", "invalid chunk utf8"))?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(len_str, 16)
            .map_err(|_| DomainError::new("http_client", "chunked", "invalid chunk hex len"))?;
        pos += crlf + 2;
        if chunk_len == 0 {
            break;
        }
        if pos + chunk_len > raw.len() {
            return Err(DomainError::new("http_client", "chunked", "truncated chunk body").into());
        }
        out.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
        if pos + 2 <= raw.len() && &raw[pos..pos + 2] == b"\r\n" {
            pos += 2;
        }
    }
    Ok(out)
}

async fn http_request(
    base: &ParsedHttpUrl,
    method: &str,
    path_and_query: &str,
    json_body: Option<&[u8]>,
    req_timeout: Duration,
) -> Result<(u16, Vec<u8>)> {
    let addr = format!("{}:{}", base.host, base.port);
    let full_path = format!("{}{}", base.base_path, path_and_query);
    let body = json_body.unwrap_or(&[]);

    let mut req = format!(
        "{method} {full_path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json\r\nConnection: close\r\n"
    );
    if json_body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");

    let fut = async move {
        let mut stream = TcpStream::connect(&addr).await.map_err(|e| {
            tracing::debug!(addr = %addr, error = %e, "upstream tcp connect failed");
            DomainError::new(
                "upstream_unavailable",
                "tcp",
                "upstream service unreachable",
            )
        })?;
        stream.write_all(req.as_bytes()).await.map_err(|e| {
            tracing::debug!(error = %e, "upstream write header failed");
            DomainError::new("upstream_io", "write", "failed to write HTTP header")
        })?;
        if !body.is_empty() {
            stream.write_all(body).await.map_err(|e| {
                tracing::debug!(error = %e, "upstream write body failed");
                DomainError::new("upstream_io", "write", "failed to write HTTP body")
            })?;
        }
        let mut buf = Vec::with_capacity(8192);
        let mut chunk = [0u8; 8192];
        loop {
            let n = stream.read(&mut chunk).await.map_err(|e| {
                tracing::debug!(error = %e, "upstream read response failed");
                DomainError::new("upstream_io", "read", "failed to read HTTP response")
            })?;
            if n == 0 {
                break;
            }
            if buf.len() + n > MAX_RESPONSE_BYTES {
                return Err(DomainError::new(
                    "upstream_io",
                    "limit",
                    "upstream HTTP response exceeds 4 MiB limit",
                )
                .into());
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
            return Err(
                DomainError::new("upstream_io", "http", "malformed HTTP response header").into(),
            );
        };
        let hdr_str = std::str::from_utf8(&buf[..hdr_end])
            .map_err(|_| DomainError::new("upstream_io", "http", "non-utf8 HTTP header"))?;
        let mut lines = hdr_str.split("\r\n");
        let status_line = lines.next().unwrap_or("");
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| DomainError::new("upstream_io", "http", "missing HTTP status code"))?;
        let is_chunked = lines.any(|l| {
            let low = l.to_ascii_lowercase();
            low.starts_with("transfer-encoding:") && low.contains("chunked")
        });
        let raw_body = &buf[hdr_end + 4..];
        let body_bytes = if is_chunked {
            decode_chunked(raw_body)?
        } else {
            raw_body.to_vec()
        };
        Ok::<(u16, Vec<u8>), AppError>((status, body_bytes))
    };

    timeout(req_timeout, fut).await.map_err(|_| {
        DomainError::new(
            "upstream_timeout",
            "http",
            "upstream HTTP request timed out",
        )
    })?
}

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

/// Strictly decoupled client calling ONLY `knowledge-platform`'s public HTTP API (`18090`).
#[derive(Clone, Debug)]
pub struct KnowledgeGateway {
    base: ParsedHttpUrl,
    timeout: Duration,
}

impl KnowledgeGateway {
    pub fn from_url(raw_url: &str) -> Result<Self> {
        Ok(Self {
            base: parse_http_url(raw_url)?,
            timeout: Duration::from_secs(20),
        })
    }

    pub fn from_env() -> Option<Self> {
        let raw = std::env::var("DX_KNOWLEDGE_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_KNOWLEDGE_URL.into());
        Self::from_url(&raw).ok()
    }

    async fn search_v2(&self, corpus: &str, req: &KpHybridSearchReq) -> Result<KpHybridSearchResp> {
        let body = serde_json::to_vec(req)
            .map_err(|_| DomainError::invalid("search_req", "failed to serialize search req"))?;
        let path = format!("/v2/corpora/{corpus}/search");
        // Bounded retry on HTTP 409 Conflict (live CDC source revision moved during query).
        for attempt in 0..3u8 {
            let (status, resp_bytes) =
                http_request(&self.base, "POST", &path, Some(&body), self.timeout).await?;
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
    /// Uses fast `hybrid-v2` (~100ms) for interactive Web UI lookups.
    pub async fn search_similar_news(
        &self,
        query: &str,
        before: DateTime<Utc>,
        limit: usize,
        exclude_public_id: Option<&str>,
    ) -> Result<Vec<SimilarNewsHit>> {
        let q: String = query.trim().chars().take(68).collect();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 15);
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
    base: ParsedHttpUrl,
    timeout: Duration,
}

impl NewsFeedClient {
    pub fn from_url(raw_url: &str) -> Result<Self> {
        Ok(Self {
            base: parse_http_url(raw_url)?,
            timeout: Duration::from_secs(15),
        })
    }

    pub async fn get_cursor(&self, consumer_id: &str) -> Result<i64> {
        let path = format!("/v1/news/cdc-cursors/{consumer_id}");
        let (status, bytes) = http_request(&self.base, "GET", &path, None, self.timeout).await?;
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
        let (status, bytes) =
            http_request(&self.base, "PUT", &path, Some(&body), self.timeout).await?;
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
        let (status, bytes) = http_request(&self.base, "GET", &path, None, self.timeout).await?;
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
    pub async fn fetch_articles_in_window(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<CdcNewsArticle>> {
        let from_enc = percent_encode_rfc3339(&from.to_rfc3339());
        let to_enc = percent_encode_rfc3339(&to.to_rfc3339());
        let mut all = Vec::new();
        let mut page = 1usize;
        while page <= 50 {
            let path =
                format!("/v1/news/page?page={page}&pageSize=100&from={from_enc}&to={to_enc}");
            let (status, bytes) =
                http_request(&self.base, "GET", &path, None, self.timeout).await?;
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
            let batch_len = parsed.list.len();
            all.extend(parsed.list);
            if batch_len < 100 || (parsed.total > 0 && all.len() >= parsed.total) {
                break;
            }
            page += 1;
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
        let (status, bytes) = http_request(&self.base, "GET", &path, None, self.timeout).await?;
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
        let (status, bytes) = http_request(&self.base, "GET", &path, None, self.timeout).await?;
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

    #[test]
    fn parses_local_http_urls() {
        let u = parse_http_url("http://127.0.0.1:18090/").unwrap();
        assert_eq!(u.host, "127.0.0.1");
        assert_eq!(u.port, 18090);
        assert_eq!(u.base_path, "");
        assert!(parse_http_url("https://example.com").is_err());
    }

    #[test]
    fn decodes_chunked_transfer_encoding() {
        let raw = b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n";
        assert_eq!(decode_chunked(raw).unwrap(), b"Wikipedia");
    }
}
