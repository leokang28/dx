//! `OutboundHttpClient` request execution, Keep-Alive/TLS framing, and response parsing.
use super::url_auth::{
    CircuitBreakerState, HttpScheme, MAX_HEADER_BYTES, MAX_RESPONSE_BYTES, OutboundAuth,
    OutboundRetryPolicy, ParsedUrl, TcpConnPool, redact_secrets, shared_tls_connector,
};
use crate::{
    application::error::{AppError, Result},
    domain::error::DomainError,
};
use rustls_pki_types::ServerName;
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};
use uuid::Uuid;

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
