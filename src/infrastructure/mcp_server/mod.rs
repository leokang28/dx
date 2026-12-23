//! Pure-Rust zero-dependency local MCP (Model Context Protocol, JSON-RPC 2.0 over stdio) bridge
//! per RFC-0011 §3.
//!
//! Hard invariants:
//! - Strictly loopback-only (`127.0.0.1` / `localhost` / `[::1]`), zero proxies, zero redirects.
//! - Token (when provided) MUST carry the `dxmcp_` prefix.
//! - Exposes EXACTLY 8 compact read-only tools (`audit-ledger` is NEVER exposed).
//! - Deterministic `<= 24 KiB` output budget guard (`truncated: true`) protects LLM context windows.
//! - HTTP / validation errors return readable `isError: true` text without crashing the stdio session.
mod bridge;
#[cfg(test)]
mod tests;

pub use bridge::{McpBridge, run_mcp_stdio};

use crate::{application::error::Result, domain::error::DomainError};
use serde_json::{Value, json};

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

pub(super) fn percent_encode_seg(s: &str) -> String {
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
