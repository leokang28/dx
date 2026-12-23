use crate::body_json;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use chrono::NaiveDate;
use dx::infrastructure::store::PgStore;
use serde_json::Value;
use tower::ServiceExt;

pub(crate) async fn verify_gateway_and_ai_routes(app: Router, store: &PgStore, day2: NaiveDate) {
    // Dual-Gate Scoped Open API + Dynamic OpenAPI Tier A (RFC-0011 §2)
    let oa_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/openapi.json?tier=a")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(oa_json["openapi"], "3.1.0");
    assert_eq!(
        oa_json["paths"]["/api/v2/daily-brief/compact"]["get"]["x-required-scope"],
        "read:brief"
    );

    // Register a scoped `dxmcp_` token (read:brief only, rate limit = 2/min).
    let (mcp_plain, mcp_stored) = dx::api::open_gateway::generate_api_token(
        dx::api::open_gateway::TokenKind::Mcp,
        "test-mcp",
        vec!["read:brief".into()],
        Some(2),
    )
    .unwrap();
    store.open_api_gateway().register_inline_token(mcp_stored);

    // Gate 1: dxmcp_ with proxy forwarding header MUST be blocked with 403 BEFORE token check!
    let proxied_mcp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v2/daily-brief/compact")
                .header("authorization", format!("Bearer {mcp_plain}"))
                .header("x-forwarded-for", "203.0.113.10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(proxied_mcp.status(), StatusCode::FORBIDDEN);

    // Gate 1: public IP under default local_only=true MUST be blocked with 403 BEFORE token check!
    let mut pub_req = Request::builder()
        .uri("/api/v2/daily-brief/compact")
        .header("authorization", "Bearer dx_nonexistent_public_probe")
        .body(Body::empty())
        .unwrap();
    pub_req
        .extensions_mut()
        .insert(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [203, 0, 113, 55],
            44321,
        ))));
    let pub_resp = app.clone().oneshot(pub_req).await.unwrap();
    assert_eq!(pub_resp.status(), StatusCode::FORBIDDEN);

    // Gate 2: invalid token on loopback -> 401
    let bad_tok = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v2/daily-brief/compact")
                .header("authorization", "Bearer dx_invalid_token_xyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_tok.status(), StatusCode::UNAUTHORIZED);

    // Gate 2: valid token missing `read:rag` calling /api/v2/rag/similar-news -> 403
    let wrong_scope = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/rag/similar-news")
                .header("authorization", format!("Bearer {mcp_plain}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"query":"昇腾"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_scope.status(), StatusCode::FORBIDDEN);

    // Gate 2: allowed calls succeed with X-RateLimit-* headers, 3rd call hits 429 + Retry-After!
    for expected_rem in ["1", "0"] {
        let ok_resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v2/daily-brief/compact")
                    .header("authorization", format!("Bearer {mcp_plain}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_resp.status(), StatusCode::OK);
        assert_eq!(ok_resp.headers().get("x-ratelimit-limit").unwrap(), "2");
        assert_eq!(
            ok_resp.headers().get("x-ratelimit-remaining").unwrap(),
            expected_rem
        );
    }
    let limited = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v2/daily-brief/compact")
                .header("authorization", format!("Bearer {mcp_plain}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(limited.headers().contains_key("retry-after"));

    // Fact-driven AI NDJSON streaming brief commentary (RFC-0011 §4.1-4.2)
    let ai_brief_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/ai/brief-commentary")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "date": day2.to_string() }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ai_brief_resp.status(), StatusCode::OK);
    assert!(
        ai_brief_resp
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("application/x-ndjson")
    );
    let ai_brief_raw = String::from_utf8(
        to_bytes(ai_brief_resp.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let ai_frames: Vec<Value> = ai_brief_raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(ai_frames[0]["type"], "meta");
    assert_eq!(ai_frames[0]["compliance_guardrail"], true);
    assert!(ai_frames.iter().any(|f| f["type"] == "delta"));
    assert_eq!(ai_frames.last().unwrap()["type"], "done");

    // Asymmetric HITL ledger coach (RFC-0011 §4.3): rejected without fresh nonce, succeeds once, rejects replay!
    let coach_summary = serde_json::json!({
        "stage": 1,
        "stage_name": "Stage 1 (验证期·3成)",
        "date_range": "2026-12-16 ~ 2026-12-17",
        "closed_trade_count": 1,
        "all_gates_passed": false,
        "verdict": "笔数不足30笔",
        "compliant_count": 1,
        "violated_count": 0,
        "severe_violation_trades": 0,
        "severe_violation_rate": 0.0,
        "compliant_win_rate": 1.0,
        "compliant_profit_factor": null,
        "violated_win_rate": null,
        "violated_profit_factor": null,
        "gate_summaries": [],
        "top_violations": [],
        "time_window_stats": [],
        "entry_style_stats": []
    });
    let rejected_no_nonce = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/ai/ledger-coach")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "confirm_nonce": "",
                        "summary": coach_summary
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rejected_no_nonce.status(), StatusCode::BAD_REQUEST);

    let tok_json = body_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v2/ai/ledger-coach/confirm-token")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "summary": coach_summary }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    let nonce = tok_json["confirm_nonce"].as_str().unwrap().to_string();
    assert!(nonce.starts_with("hitl_"));

    let coach_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/ai/ledger-coach")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "confirm_nonce": nonce,
                        "summary": coach_summary
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(coach_ok.status(), StatusCode::OK);
    let coach_raw = String::from_utf8(
        to_bytes(coach_ok.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    let coach_frames: Vec<Value> = coach_raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(coach_frames[0]["type"], "meta");
    assert_eq!(coach_frames[0]["mode"], "ledger_coach");
    assert_eq!(coach_frames.last().unwrap()["type"], "done");

    // Replaying the exact same confirm_nonce MUST fail closed!
    let replay_resp = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/v2/ai/ledger-coach")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "confirm_nonce": nonce,
                        "summary": coach_summary
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(replay_resp.status(), StatusCode::BAD_REQUEST);
}
