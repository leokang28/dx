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
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};

pub const DEFAULT_KNOWLEDGE_URL: &str = "http://127.0.0.1:18090";
pub const DEFAULT_NEWS_FEED_URL: &str = "http://127.0.0.1:18040";
const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_IDLE_CONNS: usize = 8;
const IDLE_CONN_TTL: Duration = Duration::from_secs(45);

#[derive(Clone, Debug)]
struct ParsedHttpUrl {
    host: String,
    port: u16,
    base_path: String,
}

struct PooledConn {
    reader: BufReader<TcpStream>,
    idle_since: Instant,
}

/// Pure-Tokio bounded HTTP/1.1 Keep-Alive connection pool (zero extra crates).
#[derive(Default)]
struct HttpConnPool {
    idle: Mutex<Vec<PooledConn>>,
}

impl std::fmt::Debug for HttpConnPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let len = self.idle.lock().map(|g| g.len()).unwrap_or(0);
        f.debug_struct("HttpConnPool")
            .field("idle_conns", &len)
            .finish()
    }
}

impl HttpConnPool {
    fn take(&self) -> Option<BufReader<TcpStream>> {
        let mut guard = self.idle.lock().ok()?;
        while let Some(conn) = guard.pop() {
            if conn.idle_since.elapsed() < IDLE_CONN_TTL {
                return Some(conn.reader);
            }
        }
        None
    }

    fn put(&self, reader: BufReader<TcpStream>) {
        if let Ok(mut guard) = self.idle.lock() {
            guard.retain(|c| c.idle_since.elapsed() < IDLE_CONN_TTL);
            if guard.len() < MAX_IDLE_CONNS {
                guard.push(PooledConn {
                    reader,
                    idle_since: Instant::now(),
                });
            }
        }
    }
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

#[cfg(test)]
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

enum RoundTripOutcome {
    Response {
        status: u16,
        body: Vec<u8>,
        reusable: Option<BufReader<TcpStream>>,
    },
    /// Server cleanly closed a previously idle keep-alive socket before replying.
    StaleIdleClosed,
}

async fn send_and_read_once(
    mut reader: BufReader<TcpStream>,
    req_header: &[u8],
    body: &[u8],
    method: &str,
    from_pool: bool,
) -> Result<RoundTripOutcome> {
    if let Err(e) = reader.get_mut().write_all(req_header).await {
        if from_pool {
            return Ok(RoundTripOutcome::StaleIdleClosed);
        }
        tracing::debug!(error = %e, "upstream write header failed");
        return Err(DomainError::new("upstream_io", "write", "failed to write HTTP header").into());
    }
    if !body.is_empty()
        && let Err(e) = reader.get_mut().write_all(body).await
    {
        if from_pool {
            return Ok(RoundTripOutcome::StaleIdleClosed);
        }
        tracing::debug!(error = %e, "upstream write body failed");
        return Err(DomainError::new("upstream_io", "write", "failed to write HTTP body").into());
    }

    let mut status_line = String::new();
    match reader.read_line(&mut status_line).await {
        Ok(0) if from_pool => return Ok(RoundTripOutcome::StaleIdleClosed),
        Ok(0) => {
            return Err(DomainError::new(
                "upstream_io",
                "http",
                "empty HTTP response from upstream",
            )
            .into());
        }
        Ok(_) => {}
        Err(e) if from_pool => {
            tracing::debug!(error = %e, "pooled keep-alive socket reset; reconnecting");
            return Ok(RoundTripOutcome::StaleIdleClosed);
        }
        Err(e) => {
            tracing::debug!(error = %e, "upstream read status failed");
            return Err(
                DomainError::new("upstream_io", "read", "failed to read HTTP status").into(),
            );
        }
    }

    let mut parts = status_line.split_whitespace();
    let http_ver = parts.next().unwrap_or("");
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| DomainError::new("upstream_io", "http", "missing HTTP status code"))?;

    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    let mut conn_close = http_ver.eq_ignore_ascii_case("HTTP/1.0");
    let mut conn_keep_alive = false;
    let mut header_bytes = status_line.len();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).await.map_err(|e| {
            tracing::debug!(error = %e, "upstream read header line failed");
            DomainError::new("upstream_io", "read", "failed to read HTTP headers")
        })?;
        if n == 0 {
            return Err(
                DomainError::new("upstream_io", "http", "truncated HTTP response headers").into(),
            );
        }
        header_bytes += n;
        if header_bytes > MAX_HEADER_BYTES {
            return Err(DomainError::new(
                "upstream_io",
                "http",
                "upstream HTTP headers exceed 64 KiB limit",
            )
            .into());
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let k_low = k.trim().to_ascii_lowercase();
            let v_low = v.trim().to_ascii_lowercase();
            match k_low.as_str() {
                "content-length" => {
                    content_length = v.trim().parse::<usize>().ok();
                }
                "transfer-encoding" if v_low.contains("chunked") => {
                    is_chunked = true;
                }
                "connection" => {
                    if v_low.contains("close") {
                        conn_close = true;
                    } else if v_low.contains("keep-alive") {
                        conn_keep_alive = true;
                    }
                }
                _ => {}
            }
        }
    }
    let keep_alive_ok = !conn_close || conn_keep_alive;

    let (body_bytes, can_reuse) = if matches!(status, 100..=199 | 204 | 304) || method == "HEAD" {
        (Vec::new(), keep_alive_ok)
    } else if is_chunked {
        let mut out = Vec::new();
        loop {
            let mut sz_line = String::new();
            let n = reader.read_line(&mut sz_line).await.map_err(|_| {
                DomainError::new("http_client", "chunked", "failed reading chunk size")
            })?;
            if n == 0 {
                return Err(DomainError::new(
                    "http_client",
                    "chunked",
                    "unexpected EOF in chunked body",
                )
                .into());
            }
            let len_str = sz_line.split(';').next().unwrap_or("").trim();
            let chunk_len = usize::from_str_radix(len_str, 16)
                .map_err(|_| DomainError::new("http_client", "chunked", "invalid chunk hex len"))?;
            if chunk_len == 0 {
                // Drain trailing headers until terminating empty line.
                loop {
                    let mut trail = String::new();
                    let tn = reader.read_line(&mut trail).await.map_err(|_| {
                        DomainError::new("http_client", "chunked", "failed reading chunk trailer")
                    })?;
                    if tn == 0 || trail == "\r\n" || trail == "\n" {
                        break;
                    }
                }
                break;
            }
            if out.len() + chunk_len > MAX_RESPONSE_BYTES {
                return Err(DomainError::new(
                    "upstream_io",
                    "limit",
                    "upstream HTTP response exceeds 4 MiB limit",
                )
                .into());
            }
            let start = out.len();
            out.resize(start + chunk_len, 0);
            reader
                .read_exact(&mut out[start..])
                .await
                .map_err(|_| DomainError::new("http_client", "chunked", "truncated chunk body"))?;
            let mut crlf = [0u8; 2];
            reader
                .read_exact(&mut crlf)
                .await
                .map_err(|_| DomainError::new("http_client", "chunked", "missing chunk CRLF"))?;
        }
        (out, keep_alive_ok)
    } else if let Some(len) = content_length {
        if len > MAX_RESPONSE_BYTES {
            return Err(DomainError::new(
                "upstream_io",
                "limit",
                "upstream HTTP response exceeds 4 MiB limit",
            )
            .into());
        }
        let mut out = vec![0u8; len];
        if len > 0 {
            reader.read_exact(&mut out).await.map_err(|e| {
                tracing::debug!(error = %e, "upstream read fixed body failed");
                DomainError::new("upstream_io", "read", "truncated HTTP body")
            })?;
        }
        (out, keep_alive_ok)
    } else {
        // Unframed HTTP body: read until EOF; connection cannot be reused.
        let mut out = Vec::with_capacity(8192);
        let mut chunk = [0u8; 8192];
        loop {
            let n = reader.read(&mut chunk).await.map_err(|e| {
                tracing::debug!(error = %e, "upstream read eof body failed");
                DomainError::new("upstream_io", "read", "failed to read HTTP response")
            })?;
            if n == 0 {
                break;
            }
            if out.len() + n > MAX_RESPONSE_BYTES {
                return Err(DomainError::new(
                    "upstream_io",
                    "limit",
                    "upstream HTTP response exceeds 4 MiB limit",
                )
                .into());
            }
            out.extend_from_slice(&chunk[..n]);
        }
        (out, false)
    };

    Ok(RoundTripOutcome::Response {
        status,
        body: body_bytes,
        reusable: can_reuse.then_some(reader),
    })
}

async fn http_request(
    base: &ParsedHttpUrl,
    pool: &HttpConnPool,
    method: &str,
    path_and_query: &str,
    json_body: Option<&[u8]>,
    req_timeout: Duration,
) -> Result<(u16, Vec<u8>)> {
    let addr = format!("{}:{}", base.host, base.port);
    let full_path = format!("{}{}", base.base_path, path_and_query);
    let body = json_body.unwrap_or(&[]);

    let mut req = format!(
        "{method} {full_path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json\r\nConnection: keep-alive\r\n"
    );
    if json_body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");

    let fut = async move {
        // Attempt 0 may reuse a pooled keep-alive socket; if stale, retry once on a fresh TCP socket.
        for attempt in 0..2u8 {
            let (reader, from_pool) = if attempt == 0
                && let Some(pooled) = pool.take()
            {
                (pooled, true)
            } else {
                let stream = TcpStream::connect(&addr).await.map_err(|e| {
                    tracing::debug!(addr = %addr, error = %e, "upstream tcp connect failed");
                    DomainError::new(
                        "upstream_unavailable",
                        "tcp",
                        "upstream service unreachable",
                    )
                })?;
                let _ = stream.set_nodelay(true);
                (BufReader::new(stream), false)
            };

            match send_and_read_once(reader, req.as_bytes(), body, method, from_pool).await? {
                RoundTripOutcome::Response {
                    status,
                    body,
                    reusable,
                } => {
                    if let Some(conn) = reusable {
                        pool.put(conn);
                    }
                    return Ok::<(u16, Vec<u8>), AppError>((status, body));
                }
                RoundTripOutcome::StaleIdleClosed if attempt == 0 => continue,
                RoundTripOutcome::StaleIdleClosed => {
                    return Err(DomainError::new(
                        "upstream_io",
                        "http",
                        "upstream closed connection unexpectedly",
                    )
                    .into());
                }
            }
        }
        Err(DomainError::new("upstream_io", "http", "HTTP retry exhausted").into())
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
    base: ParsedHttpUrl,
    timeout: Duration,
    pool: Arc<HttpConnPool>,
}

impl KnowledgeGateway {
    pub fn from_url(raw_url: &str) -> Result<Self> {
        Ok(Self {
            base: parse_http_url(raw_url)?,
            timeout: Duration::from_secs(20),
            pool: Arc::new(HttpConnPool::default()),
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
            let (status, resp_bytes) = http_request(
                &self.base,
                &self.pool,
                "POST",
                &path,
                Some(&body),
                self.timeout,
            )
            .await?;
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

    /// Call `knowledge-platform`'s domain-agnostic `POST /v2/extract` endpoint with a
    /// caller-declared rubric and JSON Schema (strictly over local HTTP, zero extra crates).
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
        let (status, resp_bytes) = http_request(
            &self.base,
            &self.pool,
            "POST",
            "/v2/extract",
            Some(&body),
            Duration::from_secs(30),
        )
        .await?;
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
    base: ParsedHttpUrl,
    timeout: Duration,
    pool: Arc<HttpConnPool>,
}

impl NewsFeedClient {
    pub fn from_url(raw_url: &str) -> Result<Self> {
        Ok(Self {
            base: parse_http_url(raw_url)?,
            timeout: Duration::from_secs(15),
            pool: Arc::new(HttpConnPool::default()),
        })
    }

    pub async fn get_cursor(&self, consumer_id: &str) -> Result<i64> {
        let path = format!("/v1/news/cdc-cursors/{consumer_id}");
        let (status, bytes) =
            http_request(&self.base, &self.pool, "GET", &path, None, self.timeout).await?;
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
        let (status, bytes) = http_request(
            &self.base,
            &self.pool,
            "PUT",
            &path,
            Some(&body),
            self.timeout,
        )
        .await?;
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
        let (status, bytes) =
            http_request(&self.base, &self.pool, "GET", &path, None, self.timeout).await?;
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
                let (status, bytes) =
                    http_request(&self.base, &self.pool, "GET", &path, None, self.timeout).await?;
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
        let (status, bytes) =
            http_request(&self.base, &self.pool, "GET", &path, None, self.timeout).await?;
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
        let (status, bytes) =
            http_request(&self.base, &self.pool, "GET", &path, None, self.timeout).await?;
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
