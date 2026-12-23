//! Mtime-cached token store, sliding-window rate limiter, and dual-gate Axum middleware.
use super::{
    rules::required_scope,
    tokens::{StoredApiToken, TokenFileEnvelope, TokenKind, sha256_hex},
};
use crate::{
    api::error,
    infrastructure::{deploy_config::OpenApiDeployConfig, store::PgStore},
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::Response,
};
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime},
};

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
        let tokens_path = config
            .tokens_file
            .as_ref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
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
    pub(super) fn check_rate_limit(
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
pub(in crate::api) async fn open_api_gate(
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
