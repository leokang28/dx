//! Pure-Rust zero-dependency local MCP (Model Context Protocol, JSON-RPC 2.0 over stdio) bridge
//! per RFC-0011 §3.
//!
//! Hard invariants:
//! - Strictly loopback-only (`127.0.0.1` / `localhost` / `[::1]`), zero proxies, zero redirects.
//! - Token (when provided) MUST carry the `dxmcp_` prefix.
//! - Exposes EXACTLY 8 compact read-only tools (`audit-ledger` is NEVER exposed).
//! - Deterministic `<= 24 KiB` output budget guard (`truncated: true`) protects LLM context windows.
//! - HTTP / validation errors return readable `isError: true` text without crashing the stdio session.
use crate::{
    application::error::Result,
    domain::error::DomainError,
    infrastructure::http_client::{
        OutboundAuth, OutboundHttpClient, OutboundRetryPolicy, redact_secrets,
    },
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write},
    time::Duration,
};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
pub const DEFAULT_MCP_BASE_URL: &str = "http://127.0.0.1:18080";
pub const MCP_MAX_OUTPUT_BYTES: usize = 24 * 1024;

/// Strictly validate that `base_url` points ONLY to local loopback (`127.0.0.1`, `localhost`, `[::1]`).
pub fn validate_loopback_base_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .ok_or_else(|| {
            DomainError::invalid(
                "DX_BASE",
                "MCP bridge base URL must start with http:// or https://",
            )
        })?;
    if rest.contains('@') {
        return Err(
            DomainError::invalid("DX_BASE", "userinfo is forbidden in MCP base URL").into(),
        );
    }
    let authority = rest.split('/').next().unwrap_or("");
    let host = if authority.starts_with('[') {
        authority
            .split(']')
            .next()
            .map(|h| format!("{h}]"))
            .unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or("").to_string()
    };
    let is_loopback =
        host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]";
    if !is_loopback {
        return Err(DomainError::invalid(
            "DX_BASE",
            &format!(
                "MCP bridge only permits loopback hosts (127.0.0.1/localhost/[::1]), got '{host}'"
            ),
        )
        .into());
    }
    Ok(trimmed.to_string())
}

fn percent_encode_seg(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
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

/// Deterministic UTF-8 byte cap for tool JSON responses (`<= max_bytes`, RFC-0011 §3.1).
pub fn cap_tool_json_output(val: Value, max_bytes: usize) -> String {
    let raw = serde_json::to_string(&val).unwrap_or_else(|_| "{}".into());
    if raw.len() <= max_bytes {
        return raw;
    }
    let preview_budget = max_bytes.saturating_sub(256).max(64);
    let mut end = preview_budget.min(raw.len());
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    serde_json::to_string(&json!({
        "truncated": true,
        "original_bytes": raw.len(),
        "max_bytes": max_bytes,
        "note": "Response exceeded MCP context budget; narrow parameters (date/days/board_code) for full detail.",
        "preview": &raw[..end]
    }))
    .unwrap_or_else(|_| r#"{"truncated":true}"#.into())
}

pub fn mcp_tool_definitions() -> Value {
    json!([
        {
            "name": "dx_daily_brief_summary",
            "description": "Preferred entry point (~8-15 KiB): fetch post-close market pulse, 3-light macro gate & charter position cap, top mainlines, next-day watchlist, and emerging dark-line clues.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "Optional trading session date (YYYY-MM-DD). Omit for latest." }
                }
            }
        },
        {
            "name": "dx_board_detail",
            "description": "Drill down into a single mainline/concept board's heat breakdown, trap verdict, top leaders, microstructure, and direct news catalysts.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "board_code": { "type": "string", "description": "Board code (e.g. cls82534) or exact/partial board name." },
                    "date": { "type": "string", "description": "Optional report date (YYYY-MM-DD)." }
                },
                "required": ["board_code"]
            }
        },
        {
            "name": "dx_darkline_clues",
            "description": "Fetch exploratory emerging dark-line clues (unlisted or outside Top mainlines) with explicit non-mainline disclosures.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "Optional report date (YYYY-MM-DD)." }
                }
            }
        },
        {
            "name": "dx_mainline_rotation",
            "description": "Fetch multi-day mainline heat rotation matrix, leader continuity, and fan-churn vs persistence diagnostics.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "days": { "type": "integer", "minimum": 5, "maximum": 60, "default": 20 },
                    "end_date": { "type": "string", "description": "Optional PIT cutoff date (YYYY-MM-DD)." },
                    "limit": { "type": "integer", "minimum": 3, "maximum": 25, "default": 12 }
                }
            }
        },
        {
            "name": "dx_stock_xray",
            "description": "Single-stock post-close X-Ray: recent price/turnover, core concept memberships, direct news catalysts, and historical mainline appearances.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "symbol": { "type": "string", "description": "A-share security code (e.g. 000158.SZ) or stock name." },
                    "days": { "type": "integer", "minimum": 10, "maximum": 120, "default": 60 }
                },
                "required": ["symbol"]
            }
        },
        {
            "name": "dx_signal_scorecard",
            "description": "Rolling strictly-PIT out-of-sample post-hoc signal scorecard (T+1/T+3 win rates, drawdowns, and Style Guardian badges).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "days": { "type": "integer", "minimum": 10, "maximum": 2500, "default": 60 },
                    "regime": { "type": "string", "enum": ["all", "attack", "thermometer", "defense"], "default": "all" }
                }
            }
        },
        {
            "name": "dx_similar_news",
            "description": "Strictly point-in-time (published_at < before) historical similar news retrieval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Headline or catalyst query text." },
                    "before": { "type": "string", "description": "Optional RFC 3339 upper timestamp cutoff." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 10, "default": 6 }
                },
                "required": ["query"]
            }
        },
        {
            "name": "dx_capabilities_status",
            "description": "Inspect live status (usable/fallback/degraded/disabled) of all 11 DX data/service capabilities and concept catalog freshness.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }
    ])
}

#[derive(Clone)]
pub struct McpBridge {
    client: OutboundHttpClient,
    max_output_bytes: usize,
}

impl McpBridge {
    pub fn new(base_url: &str, token: Option<&str>) -> Result<Self> {
        let valid_base = validate_loopback_base_url(base_url)?;
        let auth = match token.map(str::trim).filter(|s| !s.is_empty()) {
            Some(tok) => {
                if !tok.starts_with("dxmcp_") {
                    return Err(DomainError::invalid(
                        "DX_TOKEN",
                        "MCP bridge requires a loopback-scoped token starting with 'dxmcp_'",
                    )
                    .into());
                }
                OutboundAuth::Bearer(tok.to_string())
            }
            None => OutboundAuth::None,
        };
        let policy = OutboundRetryPolicy {
            timeout: Duration::from_secs(20),
            max_retries: 0,
            base_backoff: Duration::from_millis(200),
            cb_threshold: 8,
            cb_cooldown: Duration::from_secs(10),
        };
        let client = OutboundHttpClient::new(&valid_base, auth, policy)?;
        Ok(Self {
            client,
            max_output_bytes: MCP_MAX_OUTPUT_BYTES,
        })
    }

    async fn api_get_json(&self, path: &str) -> std::result::Result<Value, String> {
        let resp = self
            .client
            .request("GET", path, None, &[])
            .await
            .map_err(|e| format!("DX API request failed: {}", redact_secrets(&e.to_string())))?;
        if resp.status != 200 {
            let snippet: String = String::from_utf8_lossy(&resp.body)
                .chars()
                .take(240)
                .collect();
            return Err(format!(
                "DX API GET {path} returned HTTP {}: {}",
                resp.status,
                redact_secrets(&snippet)
            ));
        }
        serde_json::from_slice(&resp.body).map_err(|e| format!("invalid JSON from GET {path}: {e}"))
    }

    async fn api_post_json(&self, path: &str, body: &Value) -> std::result::Result<Value, String> {
        let raw = serde_json::to_vec(body).map_err(|e| format!("serialize failed: {e}"))?;
        let resp = self
            .client
            .request("POST", path, Some(&raw), &[])
            .await
            .map_err(|e| format!("DX API request failed: {}", redact_secrets(&e.to_string())))?;
        if resp.status != 200 {
            let snippet: String = String::from_utf8_lossy(&resp.body)
                .chars()
                .take(240)
                .collect();
            return Err(format!(
                "DX API POST {path} returned HTTP {}: {}",
                resp.status,
                redact_secrets(&snippet)
            ));
        }
        serde_json::from_slice(&resp.body)
            .map_err(|e| format!("invalid JSON from POST {path}: {e}"))
    }

    async fn call_tool(&self, name: &str, args: &Value) -> std::result::Result<Value, String> {
        match name {
            "dx_daily_brief_summary" => {
                let path = match args.get("date").and_then(Value::as_str).map(str::trim) {
                    Some(d) if !d.is_empty() => {
                        format!("/api/v2/daily-brief/compact?date={}", percent_encode_seg(d))
                    }
                    _ => "/api/v2/daily-brief/compact".to_string(),
                };
                self.api_get_json(&path).await
            }
            "dx_board_detail" => {
                let target = args
                    .get("board_code")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "missing required parameter 'board_code'".to_string())?;
                let path = match args.get("date").and_then(Value::as_str).map(str::trim) {
                    Some(d) if !d.is_empty() => {
                        format!("/api/v2/daily-brief/latest?date={}", percent_encode_seg(d))
                    }
                    _ => "/api/v2/daily-brief/latest".to_string(),
                };
                let full = self.api_get_json(&path).await?;
                extract_compact_board_detail(&full, target)
            }
            "dx_darkline_clues" => {
                let path = match args.get("date").and_then(Value::as_str).map(str::trim) {
                    Some(d) if !d.is_empty() => {
                        format!("/api/v2/daily-brief/latest?date={}", percent_encode_seg(d))
                    }
                    _ => "/api/v2/daily-brief/latest".to_string(),
                };
                let full = self.api_get_json(&path).await?;
                Ok(json!({
                    "report_date": full.get("report_date").cloned().unwrap_or(Value::Null),
                    "market_session_date": full.get("market_session_date").cloned().unwrap_or(Value::Null),
                    "emerging_clues": full.get("emerging_clues").cloned().unwrap_or_else(|| json!([])),
                    "note": "Exploratory dark-line clues outside confirmed Top mainlines; verify liquidity and catalyst authenticity before acting."
                }))
            }
            "dx_mainline_rotation" => {
                let days = args
                    .get("days")
                    .and_then(Value::as_u64)
                    .unwrap_or(20)
                    .clamp(5, 60);
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(12)
                    .clamp(3, 25) as usize;
                let mut path = format!("/api/v2/daily-brief/rotation?days={days}");
                if let Some(end_d) = args
                    .get("end_date")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    path.push_str(&format!("&end_date={}", percent_encode_seg(end_d)));
                }
                let mut rot = self.api_get_json(&path).await?;
                if let Some(arr) = rot.get_mut("boards").and_then(Value::as_array_mut) {
                    arr.truncate(limit);
                }
                Ok(rot)
            }
            "dx_stock_xray" => {
                let sym = args
                    .get("symbol")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "missing required parameter 'symbol'".to_string())?;
                let days = args
                    .get("days")
                    .and_then(Value::as_u64)
                    .unwrap_or(60)
                    .clamp(10, 120);
                let path = format!(
                    "/api/v2/stocks/{}/xray?days={days}",
                    percent_encode_seg(sym)
                );
                self.api_get_json(&path).await
            }
            "dx_signal_scorecard" => {
                let days = args
                    .get("days")
                    .and_then(Value::as_u64)
                    .unwrap_or(60)
                    .clamp(10, 2500);
                let mut path = format!("/api/v2/daily-brief/scorecard?days={days}");
                if let Some(reg) = args
                    .get("regime")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != "all")
                {
                    path.push_str(&format!("&regime={}", percent_encode_seg(reg)));
                }
                let mut sc = self.api_get_json(&path).await?;
                // Trim verbose historical case arrays to keep MCP payload strictly compact.
                for group in ["mainline_buckets", "evening_buckets", "carrier_buckets"] {
                    if let Some(buckets) = sc.get_mut(group).and_then(Value::as_array_mut) {
                        for b in buckets {
                            if let Some(cases) = b.get_mut("cases").and_then(Value::as_array_mut) {
                                cases.truncate(3);
                            }
                        }
                    }
                }
                if let Some(rc) = sc.get_mut("recent_cases").and_then(Value::as_array_mut) {
                    rc.truncate(10);
                }
                Ok(sc)
            }
            "dx_similar_news" => {
                let query = args
                    .get("query")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "missing required parameter 'query'".to_string())?;
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(6)
                    .clamp(1, 10);
                let mut body = json!({ "query": query, "limit": limit });
                if let Some(before) = args.get("before").and_then(Value::as_str)
                    && let Some(obj) = body.as_object_mut()
                {
                    obj.insert("before".into(), json!(before));
                }
                self.api_post_json("/api/v2/rag/similar-news", &body).await
            }
            "dx_capabilities_status" => self.api_get_json("/api/v2/system/capabilities").await,
            other => Err(format!(
                "unknown tool '{other}'. Call tools/list to inspect the 8 read-only DX tools."
            )),
        }
    }

    /// Process a single JSON-RPC 2.0 message, returning `None` for notifications.
    pub async fn handle_message(&self, msg: Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        if method == "notifications/initialized" || id.is_none() {
            return None;
        }
        let id = id.unwrap();

        match method {
            "initialize" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "dx-mcp-bridge",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            })),
            "ping" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {}
            })),
            "tools/list" => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": mcp_tool_definitions()
                }
            })),
            "tools/call" => {
                let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let tool_args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let (text, is_error) = match self.call_tool(tool_name, &tool_args).await {
                    Ok(val) => (cap_tool_json_output(val, self.max_output_bytes), false),
                    Err(err_msg) => (err_msg, true),
                };
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": text }],
                        "isError": is_error
                    }
                }))
            }
            _ => Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {method}")
                }
            })),
        }
    }
}

fn extract_compact_board_detail(full: &Value, target: &str) -> std::result::Result<Value, String> {
    let target_lower = target.to_ascii_lowercase();
    let lists = [
        "top_hot_concepts",
        "top_strong_concepts",
        "evening_buzz_concepts",
        "silent_news_concepts",
        "top_weak_concepts",
        "all_sw_industries",
    ];
    let mut found: Option<&Value> = None;
    for key in lists {
        if let Some(arr) = full.get(key).and_then(Value::as_array) {
            for b in arr {
                let code = b.get("board_code").and_then(Value::as_str).unwrap_or("");
                let name = b.get("board_name").and_then(Value::as_str).unwrap_or("");
                if code.eq_ignore_ascii_case(target)
                    || name.eq_ignore_ascii_case(target)
                    || name.to_ascii_lowercase().contains(&target_lower)
                {
                    found = Some(b);
                    break;
                }
            }
        }
        if found.is_some() {
            break;
        }
    }
    let Some(board) = found else {
        return Err(format!(
            "board '{target}' not found in report {}; check dx_daily_brief_summary for valid board_code values",
            full.get("report_date")
                .and_then(Value::as_str)
                .unwrap_or("latest")
        ));
    };

    let mut compact = board.clone();
    if let Some(obj) = compact.as_object_mut() {
        if let Some(arr) = obj.get_mut("top_stocks").and_then(Value::as_array_mut) {
            arr.truncate(10);
        }
        if let Some(arr) = obj.get_mut("weak_stocks").and_then(Value::as_array_mut) {
            arr.truncate(5);
        }
        if let Some(arr) = obj.get_mut("latest_news").and_then(Value::as_array_mut) {
            arr.truncate(6);
        }
    }
    Ok(json!({
        "report_date": full.get("report_date").cloned().unwrap_or(Value::Null),
        "board": compact
    }))
}

/// Run the JSON-RPC 2.0 MCP bridge over stdin/stdout until EOF.
/// Uses a dedicated blocking reader thread feeding a bounded channel so Tokio async workers
/// are never blocked and no extra `tokio/io-std` feature is required.
pub async fn run_mcp_stdio(base_url: &str, token: Option<&str>) -> Result<()> {
    let bridge = McpBridge::new(base_url, token)?;
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(32);

    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        let locked = stdin.lock();
        for line in locked.lines() {
            match line {
                Ok(l) => {
                    if tx.blocking_send(l).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    while let Some(line) = rx.recv().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp_opt = match serde_json::from_str::<Value>(trimmed) {
            Ok(msg) => bridge.handle_message(msg).await,
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {
                    "code": -32700,
                    "message": format!("Parse error: {e}")
                }
            })),
        };
        if let Some(resp) = resp_opt {
            let mut out = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into());
            out.push('\n');
            let mut stdout = std::io::stdout().lock();
            if stdout.write_all(out.as_bytes()).is_err() {
                break;
            }
            let _ = stdout.flush();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, http::StatusCode, routing::get};

    #[test]
    fn loopback_validator_and_token_prefix_reject_unsafe_inputs() {
        assert!(validate_loopback_base_url("http://127.0.0.1:18080").is_ok());
        assert!(validate_loopback_base_url("http://localhost:18080/").is_ok());
        assert!(validate_loopback_base_url("http://[::1]:18080").is_ok());
        assert!(validate_loopback_base_url("https://api.example.com").is_err());
        assert!(validate_loopback_base_url("http://192.168.1.20:18080").is_err());
        assert!(validate_loopback_base_url("http://user:pass@127.0.0.1:18080").is_err());

        // Non-dxmcp_ token must be rejected by MCP bridge constructor.
        assert!(McpBridge::new("http://127.0.0.1:18080", Some("dx_regular_token")).is_err());
        assert!(McpBridge::new("http://127.0.0.1:18080", Some("dxmcp_valid_local")).is_ok());
    }

    #[test]
    fn tool_list_exposes_exact_8_read_only_tools_and_forbids_audit_ledger() {
        let defs = mcp_tool_definitions();
        let arr = defs.as_array().unwrap();
        assert_eq!(arr.len(), 8);
        let names: Vec<&str> = arr.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"dx_daily_brief_summary"));
        assert!(names.contains(&"dx_board_detail"));
        assert!(names.contains(&"dx_darkline_clues"));
        assert!(names.contains(&"dx_mainline_rotation"));
        assert!(names.contains(&"dx_stock_xray"));
        assert!(names.contains(&"dx_signal_scorecard"));
        assert!(names.contains(&"dx_similar_news"));
        assert!(names.contains(&"dx_capabilities_status"));
        assert!(
            !names
                .iter()
                .any(|n| n.contains("ledger") || n.contains("audit"))
        );
    }

    #[test]
    fn output_budget_guard_truncates_oversized_payload_deterministically() {
        let huge = json!({ "blob": "算力主线".repeat(5000) });
        let capped = cap_tool_json_output(huge, 4096);
        assert!(capped.len() <= 4096);
        let parsed: Value = serde_json::from_str(&capped).unwrap();
        assert_eq!(parsed["truncated"], true);
    }

    #[tokio::test]
    async fn mcp_bridge_roundtrips_jsonrpc_against_local_server() {
        let app = Router::new()
            .route(
                "/api/v2/daily-brief/compact",
                get(|| async {
                    Json(json!({
                        "schema_version": "dx-brief-compact-v1",
                        "report_date": "2026-12-23",
                        "top_mainlines": [{"board_code": "cls82534", "board_name": "华为昇腾"}]
                    }))
                }),
            )
            .route(
                "/api/v2/daily-brief/latest",
                get(|| async {
                    Json(json!({
                        "report_date": "2026-12-23",
                        "emerging_clues": [{"clue_phrase": "液冷连接器", "stock_count": 3}],
                        "top_hot_concepts": [{
                            "board_code": "cls82534",
                            "board_name": "华为昇腾",
                            "top_stocks": [{"security_id": "000158.SZ"}],
                            "weak_stocks": [],
                            "latest_news": []
                        }]
                    }))
                }),
            )
            .route(
                "/api/v2/system/capabilities",
                get(|| async { (StatusCode::FORBIDDEN, "insufficient_scope") }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let bridge = McpBridge::new(&format!("http://{addr}"), Some("dxmcp_test123")).unwrap();

        let init = bridge
            .handle_message(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
            .await
            .unwrap();
        assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

        assert!(
            bridge
                .handle_message(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
                .await
                .is_none()
        );

        let list = bridge
            .handle_message(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .await
            .unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 8);

        let call_sum = bridge
            .handle_message(json!({
                "jsonrpc":"2.0",
                "id":3,
                "method":"tools/call",
                "params":{"name":"dx_daily_brief_summary","arguments":{}}
            }))
            .await
            .unwrap();
        assert_eq!(call_sum["result"]["isError"], false);
        let sum_txt = call_sum["result"]["content"][0]["text"].as_str().unwrap();
        assert!(sum_txt.contains("dx-brief-compact-v1"));

        let call_board = bridge
            .handle_message(json!({
                "jsonrpc":"2.0",
                "id":4,
                "method":"tools/call",
                "params":{"name":"dx_board_detail","arguments":{"board_code":"cls82534"}}
            }))
            .await
            .unwrap();
        assert_eq!(call_board["result"]["isError"], false);
        assert!(
            call_board["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("000158.SZ")
        );

        // HTTP 403 returns readable self-correction error text (isError=true) without crashing.
        let call_err = bridge
            .handle_message(json!({
                "jsonrpc":"2.0",
                "id":5,
                "method":"tools/call",
                "params":{"name":"dx_capabilities_status","arguments":{}}
            }))
            .await
            .unwrap();
        assert_eq!(call_err["result"]["isError"], true);
        assert!(
            call_err["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("HTTP 403")
        );

        handle.abort();
    }
}
