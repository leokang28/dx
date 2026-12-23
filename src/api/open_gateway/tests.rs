use super::*;
use crate::infrastructure::deploy_config::OpenApiDeployConfig;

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
