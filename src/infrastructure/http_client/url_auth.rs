//! URL parsing, outbound authentication, retry policy, circuit breaker state, TCP pool, TLS & redaction.
use crate::{application::error::Result, domain::error::DomainError};
use rustls::{ClientConfig, RootCertStore};
use std::{
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::{io::BufReader, net::TcpStream};
use tokio_rustls::TlsConnector;

pub(super) const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
pub(super) const MAX_HEADER_BYTES: usize = 64 * 1024;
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
pub(super) struct CircuitBreakerState {
    pub(super) consecutive_failures: u32,
    pub(super) open_until: Option<Instant>,
}

struct PooledTcp {
    reader: BufReader<TcpStream>,
    idle_since: Instant,
}

#[derive(Default)]
pub(super) struct TcpConnPool {
    idle: Mutex<Vec<PooledTcp>>,
}

impl TcpConnPool {
    pub(super) fn take(&self) -> Option<BufReader<TcpStream>> {
        let mut guard = self.idle.lock().ok()?;
        while let Some(c) = guard.pop() {
            if c.idle_since.elapsed() < IDLE_CONN_TTL {
                return Some(c.reader);
            }
        }
        None
    }

    pub(super) fn put(&self, reader: BufReader<TcpStream>) {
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
