//! `McpBridge` JSON-RPC 2.0 dispatcher, HTTP loopback client, and stdio transport loop.
use super::{
    MCP_MAX_OUTPUT_BYTES, MCP_PROTOCOL_VERSION, cap_tool_json_output, mcp_tool_definitions,
    percent_encode_seg, validate_loopback_base_url,
};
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
