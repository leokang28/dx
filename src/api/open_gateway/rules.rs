//! Single-source-of-truth route-scope allowlist shared by HTTP middleware and OpenAPI Tier-A spec.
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
