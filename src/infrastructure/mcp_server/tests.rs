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
