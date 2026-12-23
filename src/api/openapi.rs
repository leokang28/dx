//! Dynamic Tier-A OpenAPI 3.1.0 specification generator derived directly from
//! `open_gateway::OPEN_API_RULES` (Single Source of Truth, RFC-0011 §2.3).
use super::open_gateway::OPEN_API_RULES;
use serde_json::{Map, Value, json};

/// Build OpenAPI 3.1.0 JSON filtered by `tier` (default `"a"`).
/// Every listed path and method mirrors `OPEN_API_RULES` verbatim so docs never drift from auth.
pub fn build_openapi_spec(tier_filter: Option<&str>) -> Value {
    let target_tier = tier_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("a")
        .to_ascii_lowercase();

    let mut paths = Map::new();
    for rule in OPEN_API_RULES {
        if rule.tier != target_tier && target_tier != "all" {
            continue;
        }
        let method_key = rule.method.to_ascii_lowercase();
        let mut op = json!({
            "summary": rule.summary,
            "x-tier": rule.tier,
            "x-required-scope": rule.required_scope,
            "x-mcp-exposed": rule.mcp_exposed,
            "security": [{ "bearerAuth": [rule.required_scope] }],
            "responses": {
                "200": { "description": "Success" },
                "401": { "description": "Unauthorized (invalid or revoked bearer token)" },
                "403": { "description": "Forbidden (network gate or insufficient scope)" },
                "429": { "description": "Rate limit exceeded (includes Retry-After)" }
            }
        });
        if rule.path_template.contains("{symbol}")
            && let Some(obj) = op.as_object_mut()
        {
            obj.insert(
                "parameters".into(),
                json!([
                    {
                        "name": "symbol",
                        "in": "path",
                        "required": true,
                        "schema": { "type": "string", "example": "000158.SZ" }
                    }
                ]),
            );
        }
        let path_entry = paths
            .entry(rule.path_template.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(p_obj) = path_entry.as_object_mut() {
            p_obj.insert(method_key, op);
        }
    }

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "DX Post-Close Review Open API",
            "version": "2.0.0",
            "description": "Scoped, PIT-safe post-close A-share review & mainline tracking API."
        },
        "components": {
            "securitySchemes": {
                "bearerAuth": {
                    "type": "http",
                    "scheme": "bearer",
                    "description": "Scoped token (`dx_` for general API, `dxmcp_` for direct loopback MCP only)."
                }
            }
        },
        "paths": paths
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openapi_tier_a_paths_match_open_api_rules_exactly() {
        let spec = build_openapi_spec(Some("a"));
        let paths = spec["paths"].as_object().unwrap();
        for rule in OPEN_API_RULES.iter().filter(|r| r.tier == "a") {
            let path_obj = paths
                .get(rule.path_template)
                .unwrap_or_else(|| panic!("missing path {}", rule.path_template));
            let op = &path_obj[rule.method.to_ascii_lowercase()];
            assert_eq!(op["x-required-scope"], rule.required_scope);
            assert_eq!(op["x-tier"], "a");
        }
    }
}
