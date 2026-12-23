//! Dual-gate Scoped Open API gateway, SHA-256 token store (`0600`), single-source-of-truth
//! route-scope table, and per-token 60-second sliding-window rate limiter per RFC-0011 §2.
mod middleware;
mod rules;
#[cfg(test)]
mod tests;
mod tokens;

pub use middleware::OpenApiGatewayState;
pub(super) use middleware::open_api_gate;
pub use rules::{
    ALL_SCOPES, DEFAULT_MCP_SCOPES, OPEN_API_RULES, OpenApiRule, SCOPE_AUDIT_LEDGER,
    SCOPE_READ_BRIEF, SCOPE_READ_MARKET, SCOPE_READ_RAG, required_scope,
};
pub use tokens::{StoredApiToken, TokenKind, generate_api_token, save_token_to_file, sha256_hex};
