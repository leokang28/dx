//! Dual-gate Scoped Open API gateway, SHA-256 token store (`0600`), single-source-of-truth
//! route-scope table, and per-token 60-second sliding-window rate limiter per RFC-0011 §2.
use super::error;
use crate::{
    application::error::Result,
    domain::error::DomainError,
    infrastructure::{deploy_config::OpenApiDeployConfig, store::PgStore},
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::Response,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime},
};

pub const SCOPE_READ_BRIEF: &str = "read:brief";
pub const SCOPE_READ_MARKET: &str = "read:market";
pub const SCOPE_READ_RAG: &str = "read:rag";
pub const SCOPE_AUDIT_LEDGER: &str = "audit:ledger";

pub const ALL_SCOPES: &[&str] = &[
    SCOPE_READ_BRIEF,
    SCOPE_READ_MARKET,
    SCOPE_READ_RAG,
    SCOPE_AUDIT_LEDGER,
];

pub const DEFAULT_MCP_SCOPES: &[&str] = &[SCOPE_READ_BRIEF, SCOPE_READ_MARKET, SCOPE_READ_RAG];

#[derive(Clone, Copy, Debug)]
pub struct OpenApiRule {
    pub method: &'static str,
    pub path_template: &'static str,
    pub required_scope: &'static str,
    pub tier: &'static str,
    pub summary: &'static str,
    pub mcp_exposed: bool,
}

/// Single Source of Truth route-scope allowlist shared by the runtime HTTP middleware
/// AND the dynamic `GET /api/v2/openapi.json?tier=a` generator (RFC-0011 §2.2–2.3).
pub const OPEN_API_RULES: &[OpenApiRule] = &[
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/openapi.json",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "Dynamic Tier-A OpenAPI specification filtered from live route-scope rules",
        mcp_exposed: false,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/system/capabilities",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "11-capability dependency status matrix and catalog freshness",
        mcp_exposed: true,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/system/policy",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "Active business strategy policy (dx-policy) version and canonical hash",
        mcp_exposed: false,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/system/config-schema",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "Centralized catalog of all enumerable deploy/policy options, allowed providers and env vars",
        mcp_exposed: false,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/daily-brief/list",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "List recent trading-day sealed daily briefs (scalar metadata only)",
        mcp_exposed: false,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/daily-brief/compact",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "Compact daily brief summary (< 20 KiB) for Open API, MCP, and notifications",
        mcp_exposed: true,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/daily-brief/latest",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "Full post-close stock-sector-news linkage brief with macro lights and watchlist",
        mcp_exposed: true,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/daily-brief/markdown",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "Rendered Markdown report for a sealed trading-day brief",
        mcp_exposed: false,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/daily-brief/rotation",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "Multi-day mainline heat rotation matrix and churn diagnostics",
        mcp_exposed: true,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/daily-brief/scorecard",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "Rolling out-of-sample PIT signal scorecard and style guardian status",
        mcp_exposed: true,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/stocks/search",
        required_scope: SCOPE_READ_MARKET,
        tier: "a",
        summary: "Search A-share securities by code or name via local concept & stock catalogs",
        mcp_exposed: false,
    },
    OpenApiRule {
        method: "GET",
        path_template: "/api/v2/stocks/{symbol}/xray",
        required_scope: SCOPE_READ_MARKET,
        tier: "a",
        summary: "Single-stock post-close X-Ray (concepts, catalysts, mainline history)",
        mcp_exposed: true,
    },
    OpenApiRule {
        method: "POST",
        path_template: "/api/v2/rag/similar-news",
        required_scope: SCOPE_READ_RAG,
        tier: "a",
        summary: "Strictly PIT (published_at < before) historical similar news retrieval",
        mcp_exposed: true,
    },
    OpenApiRule {
        method: "POST",
        path_template: "/api/v2/charter/audit-ledger",
        required_scope: SCOPE_AUDIT_LEDGER,
        tier: "a",
        summary: "Stateless in-memory personal broker ledger discipline audit (never persisted)",
        mcp_exposed: false,
    },
    OpenApiRule {
        method: "POST",
        path_template: "/api/v2/ai/brief-commentary",
        required_scope: SCOPE_READ_BRIEF,
        tier: "a",
        summary: "Fact-driven NDJSON streaming post-close brief commentary with 15s heartbeat and compliance guardrail",
        mcp_exposed: false,
    },
    OpenApiRule {
        method: "POST",
        path_template: "/api/v2/ai/ledger-coach/confirm-token",
        required_scope: SCOPE_AUDIT_LEDGER,
        tier: "a",
        summary: "Issue single-use 60s asymmetric HITL confirmation nonce bound to desensitized ledger summary",
        mcp_exposed: false,
    },
    OpenApiRule {
        method: "POST",
        path_template: "/api/v2/ai/ledger-coach",
        required_scope: SCOPE_AUDIT_LEDGER,
        tier: "a",
        summary: "Asymmetric HITL-gated NDJSON streaming discipline coach over desensitized ledger summary",
        mcp_exposed: false,
    },
];

/// Match `(method, path)` against the single-source-of-truth Open API rule table.
/// Returns `None` for any unlisted/management route (default deny for bearer tokens).
pub fn required_scope(method: &str, path: &str) -> Option<&'static str> {
    let clean_path = path.split('?').next().unwrap_or(path);
    for rule in OPEN_API_RULES {
        if !rule.method.eq_ignore_ascii_case(method) {
            continue;
        }
        if rule.path_template == clean_path {
            return Some(rule.required_scope);
        }
        if rule.path_template == "/api/v2/stocks/{symbol}/xray"
            && let Some(rest) = clean_path.strip_prefix("/api/v2/stocks/")
            && let Some(sym) = rest.strip_suffix("/xray")
            && !sym.is_empty()
            && !sym.contains('/')
        {
            return Some(rule.required_scope);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Api,
    Mcp,
}

impl TokenKind {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Api => "dx_",
            Self::Mcp => "dxmcp_",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredApiToken {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub token_sha256: String,
    pub scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_min: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct TokenFileEnvelope {
    #[serde(default)]
    tokens: Vec<StoredApiToken>,
}

pub fn sha256_hex(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Generate a fresh 256-bit token with strict prefix and scope enforcement.
/// `dxmcp_` tokens strictly refuse `audit:ledger` (RFC-0011 §2.2).
pub fn generate_api_token(
    kind: TokenKind,
    name: &str,
    scopes: Vec<String>,
    rate_limit_per_min: Option<u32>,
) -> Result<(String, StoredApiToken)> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err(DomainError::invalid("name", "token name must not be empty").into());
    }
    if scopes.is_empty() {
        return Err(DomainError::invalid("scopes", "at least one scope is required").into());
    }
    for s in &scopes {
        if !ALL_SCOPES.contains(&s.as_str()) {
            return Err(DomainError::invalid("scopes", &format!("unknown scope '{s}'")).into());
        }
        if kind == TokenKind::Mcp && s == SCOPE_AUDIT_LEDGER {
            return Err(DomainError::invalid(
                "scopes",
                "MCP tokens (dxmcp_) are forbidden from receiving audit:ledger scope",
            )
            .into());
        }
    }

    let u1 = uuid::Uuid::new_v4().simple().to_string();
    let u2 = uuid::Uuid::new_v4().simple().to_string();
    let plaintext = format!("{}{u1}{u2}", kind.prefix());
    let hash = sha256_hex(&plaintext);
    let stored = StoredApiToken {
        id: uuid::Uuid::new_v4().to_string(),
        name: clean_name.to_string(),
        prefix: kind.prefix().to_string(),
        token_sha256: hash,
        scopes,
        created_at: Utc::now(),
        revoked: false,
        rate_limit_per_min,
    };
    Ok((plaintext, stored))
}

/// Persist a new hashed token into `tokens_file` with `0600` Unix permissions.
pub fn save_token_to_file(path: &Path, token: StoredApiToken) -> Result<()> {
    let mut env = if path.is_file() {
        let raw = std::fs::read_to_string(path).map_err(|e| {
            DomainError::invalid("tokens_file", &format!("failed to read tokens file: {e}"))
        })?;
        serde_json::from_str::<TokenFileEnvelope>(&raw).unwrap_or_default()
    } else {
        TokenFileEnvelope::default()
    };
    env.tokens.push(token);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| {
            DomainError::invalid("tokens_file", &format!("failed to create directory: {e}"))
        })?;
    }
    let body = serde_json::to_string_pretty(&env).expect("valid token json");
    std::fs::write(path, body).map_err(|e| {
        DomainError::invalid("tokens_file", &format!("failed to write tokens file: {e}"))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

#[derive(Default)]
struct CachedTokenMap {
    mtime: Option<SystemTime>,
    by_hash: HashMap<String, StoredApiToken>,
}

/// Thread-safe, mtime-cached SHA-256 token store + per-token 60s sliding-window rate limiter.
#[derive(Clone)]
pub struct OpenApiGatewayState {
    config: OpenApiDeployConfig,
    tokens_path: Option<PathBuf>,
    file_cache: Arc<RwLock<CachedTokenMap>>,
    inline_tokens: Arc<RwLock<HashMap<String, StoredApiToken>>>,
    rate_windows: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
}

impl OpenApiGatewayState {
    pub fn from_config(config: OpenApiDeployConfig) -> Self {
        let env_path = std::env::var("DX_API_TOKENS_FILE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        let tokens_path = env_path
            .or_else(|| config.tokens_file.as_ref().map(PathBuf::from))
            .or_else(|| {
                let default_p = PathBuf::from(".local/api_tokens.json");
                default_p.is_file().then_some(default_p)
            });
        Self {
            config,
            tokens_path,
            file_cache: Arc::new(RwLock::new(CachedTokenMap::default())),
            inline_tokens: Arc::new(RwLock::new(HashMap::new())),
            rate_windows: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn register_inline_token(&self, token: StoredApiToken) {
        if let Ok(mut guard) = self.inline_tokens.write() {
            guard.insert(token.token_sha256.clone(), token);
        }
    }

    fn lookup_token(&self, token_sha256: &str) -> Option<StoredApiToken> {
        if let Ok(guard) = self.inline_tokens.read()
            && let Some(t) = guard.get(token_sha256)
        {
            return Some(t.clone());
        }
        let path = self.tokens_path.as_deref()?;
        let meta_mtime = std::fs::metadata(path).ok()?.modified().ok();
        if let Ok(guard) = self.file_cache.read()
            && guard.mtime == meta_mtime
            && meta_mtime.is_some()
        {
            return guard.by_hash.get(token_sha256).cloned();
        }
        let raw = std::fs::read_to_string(path).ok()?;
        let env: TokenFileEnvelope = serde_json::from_str(&raw).ok()?;
        let by_hash: HashMap<String, StoredApiToken> = env
            .tokens
            .into_iter()
            .map(|t| (t.token_sha256.clone(), t))
            .collect();
        let found = by_hash.get(token_sha256).cloned();
        if let Ok(mut guard) = self.file_cache.write() {
            guard.mtime = meta_mtime;
            guard.by_hash = by_hash;
        }
        found
    }

    /// 60-second sliding-window rate limiter returning `Ok((limit, remaining))` or `Err((limit, retry_after_secs))`.
    fn check_rate_limit(
        &self,
        token_hash: &str,
        limit_per_min: u32,
    ) -> std::result::Result<(u32, u32), (u32, u64)> {
        let limit = limit_per_min.max(1);
        let now = Instant::now();
        let window = Duration::from_secs(60);
        let mut guard = self.rate_windows.lock().expect("rate limiter lock");
        let q = guard.entry(token_hash.to_string()).or_default();
        while let Some(&front) = q.front() {
            if now.duration_since(front) >= window {
                q.pop_front();
            } else {
                break;
            }
        }
        if q.len() >= limit as usize {
            let oldest = q.front().copied().unwrap_or(now);
            let elapsed = now.duration_since(oldest);
            let retry_after = window.saturating_sub(elapsed).as_secs().max(1);
            return Err((limit, retry_after));
        }
        q.push_back(now);
        let remaining = limit.saturating_sub(q.len() as u32);
        Ok((limit, remaining))
    }
}

fn has_proxy_forwarding_headers(headers: &HeaderMap) -> bool {
    for name in headers.keys() {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "forwarded"
            || lower == "via"
            || lower == "x-real-ip"
            || lower.starts_with("x-forwarded-")
        {
            return true;
        }
    }
    false
}

fn is_private_or_loopback(ip: IpAddr) -> bool {
    if ip.is_loopback() {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let seg0 = v6.segments()[0];
            // fc00::/7 Unique Local or fe80::/10 Link-Local
            (seg0 & 0xfe00) == 0xfc00 || (seg0 & 0xffc0) == 0xfe80
        }
    }
}

/// Dual-Gate Scoped Open API middleware (RFC-0011 §2.1):
/// - Requests without `Authorization` header pass through transparently for the local Web UI.
/// - Requests carrying `Authorization` pass Gate 1 (Network Gate BEFORE token lookup) and
///   Gate 2 (SHA-256 token validation + single-source-of-truth scope + 60s sliding-window rate limit).
pub(super) async fn open_api_gate(
    State(store): State<PgStore>,
    request: Request,
    next: Next,
) -> Response {
    let Some(auth_val) = request.headers().get(header::AUTHORIZATION) else {
        return next.run(request).await;
    };
    let Ok(auth_str) = auth_val.to_str() else {
        return error::response(StatusCode::UNAUTHORIZED, "invalid_auth_header", false, None);
    };
    let trimmed = auth_str.trim();
    let Some(raw_token) = trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return error::response(StatusCode::UNAUTHORIZED, "bearer_required", false, None);
    };

    let gw = store.open_api_gateway();
    let peer_ip: IpAddr = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip())
        .unwrap_or(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST));
    let has_proxy = has_proxy_forwarding_headers(request.headers());

    // ==================== GATE 1: Network Gate (strictly BEFORE token lookup!) ====================
    if raw_token.starts_with(TokenKind::Mcp.prefix()) && (!peer_ip.is_loopback() || has_proxy) {
        return error::response(StatusCode::FORBIDDEN, "mcp_loopback_required", false, None);
    }
    if gw.config.local_only && !is_private_or_loopback(peer_ip) {
        return error::response(StatusCode::FORBIDDEN, "local_only_forbidden", false, None);
    }

    // ==================== GATE 2: Token + Scope + Sliding-Window Rate Limit ====================
    let token_hash = sha256_hex(raw_token);
    let Some(stored) = gw.lookup_token(&token_hash) else {
        return error::response(StatusCode::UNAUTHORIZED, "invalid_token", false, None);
    };
    if stored.revoked || !raw_token.starts_with(&stored.prefix) {
        return error::response(
            StatusCode::UNAUTHORIZED,
            "token_revoked_or_invalid",
            false,
            None,
        );
    }

    let method = request.method().as_str();
    let path = request.uri().path();
    let Some(req_scope) = required_scope(method, path) else {
        return error::response(StatusCode::FORBIDDEN, "route_not_in_open_api", false, None);
    };
    if !stored.scopes.iter().any(|s| s == req_scope) {
        return error::response(
            StatusCode::FORBIDDEN,
            "insufficient_scope",
            false,
            Some(req_scope.to_string()),
        );
    }

    let limit_per_min = stored
        .rate_limit_per_min
        .unwrap_or(gw.config.rate_limit_per_min);
    let (limit, remaining) = match gw.check_rate_limit(&token_hash, limit_per_min) {
        Ok(pair) => pair,
        Err((lim, retry_after)) => {
            let mut resp =
                error::response(StatusCode::TOO_MANY_REQUESTS, "rate_limited", true, None);
            resp.headers_mut().insert(
                header::RETRY_AFTER,
                HeaderValue::from_str(&retry_after.to_string()).expect("int header"),
            );
            resp.headers_mut().insert(
                "x-ratelimit-limit",
                HeaderValue::from_str(&lim.to_string()).expect("int header"),
            );
            resp.headers_mut()
                .insert("x-ratelimit-remaining", HeaderValue::from_static("0"));
            return resp;
        }
    };

    let mut resp = next.run(request).await;
    resp.headers_mut().insert(
        "x-ratelimit-limit",
        HeaderValue::from_str(&limit.to_string()).expect("int header"),
    );
    resp.headers_mut().insert(
        "x-ratelimit-remaining",
        HeaderValue::from_str(&remaining.to_string()).expect("int header"),
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_scope_matches_static_and_parameterized_routes_and_denies_unknown() {
        assert_eq!(
            required_scope("GET", "/api/v2/daily-brief/compact"),
            Some(SCOPE_READ_BRIEF)
        );
        assert_eq!(
            required_scope("GET", "/api/v2/stocks/000158.SZ/xray"),
            Some(SCOPE_READ_MARKET)
        );
        assert_eq!(
            required_scope("POST", "/api/v2/rag/similar-news"),
            Some(SCOPE_READ_RAG)
        );
        assert_eq!(
            required_scope("POST", "/api/v2/charter/audit-ledger"),
            Some(SCOPE_AUDIT_LEDGER)
        );
        assert_eq!(required_scope("POST", "/api/v2/admin/shutdown"), None);
        assert_eq!(required_scope("GET", "/api/v2/stocks/a/b/xray"), None);
    }

    #[test]
    fn mcp_token_generation_forbids_audit_ledger_scope() {
        let err = generate_api_token(
            TokenKind::Mcp,
            "bad-mcp",
            vec![SCOPE_READ_BRIEF.into(), SCOPE_AUDIT_LEDGER.into()],
            None,
        );
        assert!(err.is_err());

        let (plain, stored) = generate_api_token(
            TokenKind::Mcp,
            "local-mcp",
            DEFAULT_MCP_SCOPES
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            Some(60),
        )
        .unwrap();
        assert!(plain.starts_with("dxmcp_"));
        assert_eq!(stored.token_sha256, sha256_hex(&plain));
        assert!(!stored.scopes.contains(&SCOPE_AUDIT_LEDGER.to_string()));
    }

    #[test]
    fn sliding_window_rate_limiter_blocks_over_quota() {
        let state = OpenApiGatewayState::from_config(OpenApiDeployConfig::default());
        assert_eq!(state.check_rate_limit("tok1", 2).unwrap(), (2, 1));
        assert_eq!(state.check_rate_limit("tok1", 2).unwrap(), (2, 0));
        let err = state.check_rate_limit("tok1", 2).unwrap_err();
        assert_eq!(err.0, 2);
        assert!(err.1 >= 1 && err.1 <= 60);
    }
}
