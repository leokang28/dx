//! Unified Outbound HTTP/HTTPS Transport Layer (RFC-0007 §2).
//!
//! Pure safe Rust (`unsafe_code = "forbid"`):
//! - Supports both `http://` (Keep-Alive pooled TCP) and `https://` (`tokio-rustls` + `webpki-roots`).
//! - Supports `None`, `Bearer`, and custom `ApiKey` auth headers + `X-Request-Id` propagation.
//! - Distinguishes retryable failures (transport/timeout/408/429/5xx) from non-retryable 4xx.
//! - Lightweight per-client circuit breaker (`Closed -> Open -> HalfOpen`).
//! - Secret redaction (`redact_secrets`) for safe logs and user-facing diagnostics.
use crate::{
    application::error::{AppError, Result},
    domain::error::DomainError,
};
use rustls::{ClientConfig, RootCertStore};
use rustls_pki_types::ServerName;
use std::{
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::TlsConnector;
use uuid::Uuid;

const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_IDLE_CONNS: usize = 8;
const IDLE_CONN_TTL: Duration = Duration::from_secs(45);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpScheme {
    Http,
    Https,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedUrl {
    pub scheme: HttpScheme,
    pub host: String,
    pub port: u16,
    pub base_path: String,
}

impl ParsedUrl {
    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed = raw.trim().trim_end_matches('/');
        let (scheme, rest, default_port) = if let Some(r) = trimmed.strip_prefix("https://") {
            (HttpScheme::Https, r, 443u16)
        } else if let Some(r) = trimmed.strip_prefix("http://") {
            (HttpScheme::Http, r, 80u16)
        } else {
            return Err(DomainError::invalid(
                "service_url",
                "URL must start with http:// or https://",
            )
            .into());
        };
        let (authority, base_path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], rest[idx..].to_string()),
            None => (rest, String::new()),
        };
        if authority.contains('@') {
            return Err(DomainError::invalid(
                "service_url",
                "URL userinfo credentials are not permitted; use auth headers",
            )
            .into());
        }
        let (host, port) = if authority.starts_with('[') {
            // IPv6 literal [::1]:port
            let end_bracket = authority
                .find(']')
                .ok_or_else(|| DomainError::invalid("service_url", "malformed IPv6 host"))?;
            let h = &authority[1..end_bracket];
            let tail = &authority[end_bracket + 1..];
            let p = if let Some(port_str) = tail.strip_prefix(':') {
                port_str
                    .parse::<u16>()
                    .map_err(|_| DomainError::invalid("service_url", "invalid port"))?
            } else if tail.is_empty() {
                default_port
            } else {
                return Err(DomainError::invalid("service_url", "invalid authority").into());
            };
            (h.to_string(), p)
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => {
                    let port: u16 = p
                        .parse()
                        .map_err(|_| DomainError::invalid("service_url", "invalid port"))?;
                    (h.to_string(), port)
                }
                None => (authority.to_string(), default_port),
            }
        };
        if host.is_empty() {
            return Err(DomainError::invalid("service_url", "missing host").into());
        }
        Ok(Self {
            scheme,
            host,
            port,
            base_path,
        })
    }

    pub fn host_header(&self) -> String {
        let is_default = matches!(
            (&self.scheme, self.port),
            (HttpScheme::Http, 80) | (HttpScheme::Https, 443)
        );
        let formatted_host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if is_default {
            formatted_host
        } else {
            format!("{formatted_host}:{}", self.port)
        }
    }
}

#[derive(Clone, Debug, Default)]
pub enum OutboundAuth {
    #[default]
    None,
    Bearer(String),
    ApiKey {
        header: String,
        value: String,
    },
}

#[derive(Clone, Debug)]
pub struct OutboundRetryPolicy {
    pub timeout: Duration,
    pub max_retries: u8,
    pub base_backoff: Duration,
    pub cb_threshold: u32,
    pub cb_cooldown: Duration,
}

impl Default for OutboundRetryPolicy {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(20),
            max_retries: 2,
            base_backoff: Duration::from_millis(200),
            cb_threshold: 5,
            cb_cooldown: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Default)]
struct CircuitBreakerState {
    consecutive_failures: u32,
    open_until: Option<Instant>,
}

struct PooledTcp {
    reader: BufReader<TcpStream>,
    idle_since: Instant,
}

#[derive(Default)]
struct TcpConnPool {
    idle: Mutex<Vec<PooledTcp>>,
}

impl TcpConnPool {
    fn take(&self) -> Option<BufReader<TcpStream>> {
        let mut guard = self.idle.lock().ok()?;
        while let Some(c) = guard.pop() {
            if c.idle_since.elapsed() < IDLE_CONN_TTL {
                return Some(c.reader);
            }
        }
        None
    }

    fn put(&self, reader: BufReader<TcpStream>) {
        if let Ok(mut guard) = self.idle.lock() {
            guard.retain(|c| c.idle_since.elapsed() < IDLE_CONN_TTL);
            if guard.len() < MAX_IDLE_CONNS {
                guard.push(PooledTcp {
                    reader,
                    idle_since: Instant::now(),
                });
            }
        }
    }
}

pub(crate) fn shared_tls_connector() -> &'static TlsConnector {
    static CONNECTOR: OnceLock<TlsConnector> = OnceLock::new();
    CONNECTOR.get_or_init(|| {
        let mut root_store = RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("safe TLS versions")
            .with_root_certificates(root_store)
            .with_no_client_auth();
        TlsConnector::from(Arc::new(cfg))
    })
}

/// Scrub Bearer tokens, common API key prefixes, URL userinfo, and secret query parameters.
pub fn redact_secrets(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let rest: String = chars[i..].iter().collect();
        let lower_rest = rest.to_ascii_lowercase();
        if lower_rest.starts_with("bearer ") {
            out.push_str("Bearer [REDACTED]");
            i += 7;
            while i < chars.len()
                && !chars[i].is_whitespace()
                && chars[i] != '"'
                && chars[i] != '\''
            {
                i += 1;
            }
            continue;
        }
        let mut matched_prefix = false;
        for pref in ["sk-", "dx_", "dxmcp_", "tsp_", "tspmcp_"] {
            if rest.starts_with(pref) {
                out.push_str(pref);
                out.push_str("[REDACTED]");
                i += pref.len();
                while i < chars.len()
                    && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '-')
                {
                    i += 1;
                }
                matched_prefix = true;
                break;
            }
        }
        if matched_prefix {
            continue;
        }
        let mut matched_q = false;
        for qk in [
            "token=",
            "secret=",
            "api_key=",
            "key=",
            "password=",
            "sign=",
        ] {
            if lower_rest.starts_with(qk) {
                let prefix_len = qk.len();
                for c in &chars[i..i + prefix_len] {
                    out.push(*c);
                }
                out.push_str("[REDACTED]");
                i += prefix_len;
                while i < chars.len()
                    && !matches!(chars[i], '&' | ' ' | '\t' | '\r' | '\n' | '"' | '\'' | ')')
                {
                    i += 1;
                }
                matched_q = true;
                break;
            }
        }
        if matched_q {
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

#[derive(Clone)]
pub struct OutboundHttpClient {
    base: ParsedUrl,
    auth: OutboundAuth,
    policy: OutboundRetryPolicy,
    pool: Arc<TcpConnPool>,
    breaker: Arc<Mutex<CircuitBreakerState>>,
}

impl std::fmt::Debug for OutboundHttpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutboundHttpClient")
            .field("scheme", &self.base.scheme)
            .field("host", &self.base.host)
            .field("port", &self.base.port)
            .field("base_path", &self.base.base_path)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

impl OutboundHttpClient {
    pub fn new(raw_url: &str, auth: OutboundAuth, policy: OutboundRetryPolicy) -> Result<Self> {
        let base = ParsedUrl::parse(raw_url)?;
        Ok(Self {
            base,
            auth,
            policy,
            pool: Arc::new(TcpConnPool::default()),
            breaker: Arc::new(Mutex::new(CircuitBreakerState::default())),
        })
    }

    pub fn is_circuit_open(&self) -> bool {
        let guard = self.breaker.lock().unwrap_or_else(|e| e.into_inner());
        guard.open_until.is_some_and(|until| Instant::now() < until)
    }

    fn record_success(&self) {
        let mut guard = self.breaker.lock().unwrap_or_else(|e| e.into_inner());
        guard.consecutive_failures = 0;
        guard.open_until = None;
    }

    fn record_failure(&self) {
        let mut guard = self.breaker.lock().unwrap_or_else(|e| e.into_inner());
        guard.consecutive_failures = guard.consecutive_failures.saturating_add(1);
        if guard.consecutive_failures >= self.policy.cb_threshold {
            guard.open_until = Some(Instant::now() + self.policy.cb_cooldown);
        }
    }

    pub async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        extra_headers: &[(&str, &str)],
    ) -> Result<HttpResponse> {
        if self.is_circuit_open() {
            return Err(DomainError::new(
                "circuit_open",
                "outbound_http",
                "upstream circuit breaker is open",
            )
            .into());
        }

        let req_id = Uuid::new_v4().to_string();
        let total_attempts = usize::from(self.policy.max_retries) + 1;
        let mut last_err: Option<AppError> = None;

        for attempt in 0..total_attempts {
            match self
                .request_once(method, path, body, extra_headers, &req_id)
                .await
            {
                Ok(resp) => {
                    let retryable_status = resp.status == 408
                        || resp.status == 429
                        || (500..=599).contains(&resp.status);
                    if retryable_status {
                        self.record_failure();
                        if attempt + 1 < total_attempts {
                            let wait = self.policy.base_backoff * (1u32 << attempt.min(4));
                            tokio::time::sleep(wait).await;
                            continue;
                        }
                        return Ok(resp);
                    }
                    // 2xx/3xx and non-retryable 4xx (400/401/403/404/422) return immediately.
                    if (200..400).contains(&resp.status) {
                        self.record_success();
                    }
                    return Ok(resp);
                }
                Err(err) => {
                    self.record_failure();
                    last_err = Some(err);
                    if attempt + 1 < total_attempts {
                        let wait = self.policy.base_backoff * (1u32 << attempt.min(4));
                        tokio::time::sleep(wait).await;
                    }
                }
            }
        }

        Err(last_err.unwrap_or_else(|| {
            DomainError::new("outbound_http", "transport", "outbound request failed").into()
        }))
    }

    async fn request_once(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        extra_headers: &[(&str, &str)],
        req_id: &str,
    ) -> Result<HttpResponse> {
        let full_path = if path.is_empty() {
            if self.base.base_path.is_empty() {
                "/".to_string()
            } else {
                self.base.base_path.clone()
            }
        } else if path.starts_with('/') {
            format!("{}{}", self.base.base_path, path)
        } else {
            format!("{}/{}", self.base.base_path, path)
        };

        let mut req_buf = Vec::with_capacity(512 + body.map_or(0, <[u8]>::len));
        let keep_alive = self.base.scheme == HttpScheme::Http;
        req_buf.extend_from_slice(format!("{method} {full_path} HTTP/1.1\r\n").as_bytes());
        req_buf.extend_from_slice(format!("Host: {}\r\n", self.base.host_header()).as_bytes());
        req_buf.extend_from_slice(b"User-Agent: dx-v2\r\n");
        req_buf.extend_from_slice(b"Accept: application/json\r\n");
        req_buf.extend_from_slice(format!("X-Request-Id: {req_id}\r\n").as_bytes());
        if keep_alive {
            req_buf.extend_from_slice(b"Connection: keep-alive\r\n");
        } else {
            req_buf.extend_from_slice(b"Connection: close\r\n");
        }
        match &self.auth {
            OutboundAuth::None => {}
            OutboundAuth::Bearer(tok) => {
                req_buf.extend_from_slice(format!("Authorization: Bearer {tok}\r\n").as_bytes());
            }
            OutboundAuth::ApiKey { header, value } => {
                req_buf.extend_from_slice(format!("{header}: {value}\r\n").as_bytes());
            }
        }
        let mut has_content_type = false;
        for &(k, v) in extra_headers {
            if k.eq_ignore_ascii_case("content-type") {
                has_content_type = true;
            }
            req_buf.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
        }
        if let Some(payload) = body {
            if !has_content_type {
                req_buf.extend_from_slice(b"Content-Type: application/json\r\n");
            }
            req_buf.extend_from_slice(format!("Content-Length: {}\r\n", payload.len()).as_bytes());
            req_buf.extend_from_slice(b"\r\n");
            req_buf.extend_from_slice(payload);
        } else {
            req_buf.extend_from_slice(b"\r\n");
        }

        match self.base.scheme {
            HttpScheme::Http => self.send_plain(&req_buf).await,
            HttpScheme::Https => self.send_tls(&req_buf).await,
        }
    }

    async fn send_plain(&self, req_buf: &[u8]) -> Result<HttpResponse> {
        let addr = format!("{}:{}", self.base.host, self.base.port);
        for attempt in 0..2u8 {
            let (mut reader, reused) = if attempt == 0 {
                if let Some(conn) = self.pool.take() {
                    (conn, true)
                } else {
                    let stream = timeout(self.policy.timeout, TcpStream::connect(&addr))
                        .await
                        .map_err(|_| {
                            DomainError::new("timeout", "outbound_http", "connect timeout")
                        })?
                        .map_err(|e| {
                            DomainError::new(
                                "connect",
                                "outbound_http",
                                &redact_secrets(&format!("connect failed: {e}")),
                            )
                        })?;
                    let _ = stream.set_nodelay(true);
                    (BufReader::new(stream), false)
                }
            } else {
                let stream = timeout(self.policy.timeout, TcpStream::connect(&addr))
                    .await
                    .map_err(|_| DomainError::new("timeout", "outbound_http", "connect timeout"))?
                    .map_err(|e| {
                        DomainError::new(
                            "connect",
                            "outbound_http",
                            &redact_secrets(&format!("connect failed: {e}")),
                        )
                    })?;
                let _ = stream.set_nodelay(true);
                (BufReader::new(stream), false)
            };

            let write_res = timeout(self.policy.timeout, async {
                reader.get_mut().write_all(req_buf).await?;
                reader.get_mut().flush().await
            })
            .await;
            if write_res.is_err() || matches!(write_res, Ok(Err(_))) {
                if reused {
                    continue;
                }
                return Err(DomainError::new(
                    "write",
                    "outbound_http",
                    "failed writing HTTP request",
                )
                .into());
            }

            match timeout(self.policy.timeout, read_http_response(&mut reader)).await {
                Ok(Ok((status, body, can_reuse))) => {
                    if can_reuse {
                        self.pool.put(reader);
                    }
                    return Ok(HttpResponse { status, body });
                }
                Ok(Err(_)) if reused => continue,
                Ok(Err(e)) => return Err(e),
                Err(_) => {
                    return Err(DomainError::new("timeout", "outbound_http", "read timeout").into());
                }
            }
        }
        Err(DomainError::new("io", "outbound_http", "exhausted HTTP retries").into())
    }

    async fn send_tls(&self, req_buf: &[u8]) -> Result<HttpResponse> {
        let addr = format!("{}:{}", self.base.host, self.base.port);
        let tcp = timeout(self.policy.timeout, TcpStream::connect(&addr))
            .await
            .map_err(|_| DomainError::new("timeout", "outbound_https", "TLS connect timeout"))?
            .map_err(|e| {
                DomainError::new(
                    "connect",
                    "outbound_https",
                    &redact_secrets(&format!("TLS TCP connect failed: {e}")),
                )
            })?;
        let _ = tcp.set_nodelay(true);
        let server_name = ServerName::try_from(self.base.host.clone())
            .map_err(|_| DomainError::invalid("service_url", "invalid TLS server name"))?;
        let tls_stream = timeout(
            self.policy.timeout,
            shared_tls_connector().connect(server_name, tcp),
        )
        .await
        .map_err(|_| DomainError::new("timeout", "outbound_https", "TLS handshake timeout"))?
        .map_err(|e| {
            DomainError::new(
                "tls",
                "outbound_https",
                &redact_secrets(&format!("TLS handshake failed: {e}")),
            )
        })?;
        let mut reader = BufReader::new(tls_stream);
        timeout(self.policy.timeout, async {
            reader.get_mut().write_all(req_buf).await?;
            reader.get_mut().flush().await
        })
        .await
        .map_err(|_| DomainError::new("timeout", "outbound_https", "TLS write timeout"))?
        .map_err(|e| {
            DomainError::new(
                "write",
                "outbound_https",
                &redact_secrets(&format!("TLS write failed: {e}")),
            )
        })?;

        let (status, body, _) = timeout(self.policy.timeout, read_http_response(&mut reader))
            .await
            .map_err(|_| DomainError::new("timeout", "outbound_https", "TLS read timeout"))??;
        Ok(HttpResponse { status, body })
    }
}

async fn read_http_response<S: AsyncRead + AsyncWrite + Unpin>(
    reader: &mut BufReader<S>,
) -> Result<(u16, Vec<u8>, bool)> {
    let mut status_line = String::new();
    let n = reader
        .read_line(&mut status_line)
        .await
        .map_err(|_| DomainError::new("read", "outbound_http", "failed reading status line"))?;
    if n == 0 {
        return Err(
            DomainError::new("eof", "outbound_http", "connection closed before status").into(),
        );
    }
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| DomainError::new("decode", "outbound_http", "invalid HTTP status line"))?;

    let mut header_bytes = n;
    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    let mut close_requested = false;

    loop {
        let mut line = String::new();
        let read = reader
            .read_line(&mut line)
            .await
            .map_err(|_| DomainError::new("read", "outbound_http", "failed reading headers"))?;
        if read == 0 {
            return Err(DomainError::new("eof", "outbound_http", "truncated HTTP headers").into());
        }
        header_bytes += read;
        if header_bytes > MAX_HEADER_BYTES {
            return Err(DomainError::new(
                "overflow",
                "outbound_http",
                "HTTP headers exceeded 64 KiB",
            )
            .into());
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.parse().ok();
            } else if k.eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            } else if k.eq_ignore_ascii_case("connection")
                && v.to_ascii_lowercase().contains("close")
            {
                close_requested = true;
            }
        }
    }

    let (body, can_reuse) = if chunked {
        let mut out = Vec::new();
        loop {
            let mut size_line = String::new();
            let r = reader
                .read_line(&mut size_line)
                .await
                .map_err(|_| DomainError::new("read", "outbound_http", "chunk size read failed"))?;
            if r == 0 {
                return Err(
                    DomainError::new("eof", "outbound_http", "truncated chunk size").into(),
                );
            }
            let hex_part = size_line.split(';').next().unwrap_or("").trim();
            let sz = usize::from_str_radix(hex_part, 16)
                .map_err(|_| DomainError::new("decode", "outbound_http", "invalid chunk size"))?;
            if sz == 0 {
                let mut tail = String::new();
                let _ = reader.read_line(&mut tail).await;
                break;
            }
            if out.len().saturating_add(sz) > MAX_RESPONSE_BYTES {
                return Err(DomainError::new(
                    "overflow",
                    "outbound_http",
                    "HTTP response exceeded 4 MiB",
                )
                .into());
            }
            let prev = out.len();
            out.resize(prev + sz, 0);
            reader
                .read_exact(&mut out[prev..])
                .await
                .map_err(|_| DomainError::new("read", "outbound_http", "truncated chunk body"))?;
            let mut crlf = [0u8; 2];
            reader
                .read_exact(&mut crlf)
                .await
                .map_err(|_| DomainError::new("read", "outbound_http", "missing chunk CRLF"))?;
        }
        (out, !close_requested)
    } else if let Some(len) = content_length {
        if len > MAX_RESPONSE_BYTES {
            return Err(DomainError::new(
                "overflow",
                "outbound_http",
                "HTTP response exceeded 4 MiB",
            )
            .into());
        }
        let mut buf = vec![0u8; len];
        if len > 0 {
            reader
                .read_exact(&mut buf)
                .await
                .map_err(|_| DomainError::new("read", "outbound_http", "truncated body"))?;
        }
        (buf, !close_requested)
    } else {
        let mut buf = Vec::new();
        reader
            .take((MAX_RESPONSE_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .await
            .map_err(|_| DomainError::new("read", "outbound_http", "EOF body read failed"))?;
        if buf.len() > MAX_RESPONSE_BYTES {
            return Err(DomainError::new(
                "overflow",
                "outbound_http",
                "HTTP response exceeded 4 MiB",
            )
            .into());
        }
        (buf, false)
    };

    Ok((status, body, can_reuse))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    #[test]
    fn parses_http_and_https_urls_and_rejects_userinfo() {
        let u1 = ParsedUrl::parse("https://api.example.com/v1/").unwrap();
        assert_eq!(u1.scheme, HttpScheme::Https);
        assert_eq!(u1.host, "api.example.com");
        assert_eq!(u1.port, 443);
        assert_eq!(u1.base_path, "/v1");
        assert_eq!(u1.host_header(), "api.example.com");

        let u2 = ParsedUrl::parse("http://[::1]:18090/base").unwrap();
        assert_eq!(u2.scheme, HttpScheme::Http);
        assert_eq!(u2.host, "::1");
        assert_eq!(u2.port, 18090);
        assert_eq!(u2.host_header(), "[::1]:18090");

        assert!(ParsedUrl::parse("https://user:pass@example.com").is_err());
        assert!(ParsedUrl::parse("ftp://example.com").is_err());
        // Verify TLS connector initializes cleanly with ring + webpki-roots.
        let _ = shared_tls_connector();
    }

    #[test]
    fn redacts_tokens_keys_and_query_secrets() {
        let raw = "Authorization: Bearer secret123 failed on https://x.io?token=abc&ok=1 with sk-test99 and dxmcp_999";
        let red = redact_secrets(raw);
        assert!(!red.contains("secret123"));
        assert!(!red.contains("abc"));
        assert!(!red.contains("test99"));
        assert!(!red.contains("999"));
        assert!(red.contains("ok=1"));
        assert!(red.contains("Bearer [REDACTED]"));
    }

    #[tokio::test]
    async fn client_does_not_retry_4xx_retries_5xx_and_opens_circuit_breaker() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let c = hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let req = String::from_utf8_lossy(&buf);
                let resp = if req.contains("GET /bad") {
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno"
                } else if req.contains("GET /flaky") && c < 2 {
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 3\r\nConnection: close\r\n\r\nerr"
                } else if req.contains("GET /always500") {
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 3\r\nConnection: close\r\n\r\nerr"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
                };
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let client = OutboundHttpClient::new(
            &format!("http://{addr}"),
            OutboundAuth::Bearer("test-token".into()),
            OutboundRetryPolicy {
                timeout: Duration::from_secs(2),
                max_retries: 2,
                base_backoff: Duration::from_millis(10),
                cb_threshold: 3,
                cb_cooldown: Duration::from_secs(10),
            },
        )
        .unwrap();

        // 403 must NOT retry (hits increments by exactly 1).
        let r403 = client.request("GET", "/bad", None, &[]).await.unwrap();
        assert_eq!(r403.status, 403);
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // /flaky fails once (c=1 -> 503) then succeeds on retry (c=2 -> 200).
        let r200 = client.request("GET", "/flaky", None, &[]).await.unwrap();
        assert_eq!(r200.status, 200);
        assert_eq!(r200.body, b"ok");
        assert!(!client.is_circuit_open());

        // /always500 fails 3 times -> opens circuit breaker.
        let r500 = client
            .request("GET", "/always500", None, &[])
            .await
            .unwrap();
        assert_eq!(r500.status, 500);
        assert!(client.is_circuit_open());
        let blocked = client.request("GET", "/ok", None, &[]).await;
        assert!(blocked.is_err());
    }
}
