use super::*;
use crate::infrastructure::{
    deploy_config::{DeployProfile, DxDeployConfig},
    http_client::OutboundAuth,
};
use axum::{
    Json, Router,
    routing::{get, post},
};
use chrono::{DateTime, Utc};

async fn spawn_mock(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), handle)
}

#[tokio::test]
async fn rag_pit_conformance_hard_blocks_leaky_server_and_passes_compliant_server() {
    let cutoff = DateTime::parse_from_rfc3339("2026-12-10T13:00:00Z")
        .unwrap()
        .with_timezone(&Utc);

    // 1. Leaky server returning an item published AFTER cutoff.
    let leaky_app = Router::new()
        .route(
            "/v1/search/similar-news",
            post(|| async {
                Json(serde_json::json!({
                    "items": [
                        {
                            "public_id": "ok-1",
                            "published_at": "2026-12-08T08:00:00Z",
                            "title": "past",
                            "snippet": "...",
                            "similarity_score": 0.81
                        },
                        {
                            "public_id": "future-leak",
                            "published_at": "2026-12-11T09:00:00Z",
                            "title": "FUTURE!",
                            "snippet": "...",
                            "similarity_score": 0.92
                        }
                    ]
                }))
            }),
        )
        .route(
            "/v1/search/themes",
            post(|| async { Json(serde_json::json!({"items": []})) }),
        );
    let (leaky_url, h1) = spawn_mock(leaky_app).await;
    let leaky_client = OutboundHttpClient::new(
        &leaky_url,
        OutboundAuth::None,
        OutboundRetryPolicy::default(),
    )
    .unwrap();
    let res_leaky = verify_rag_pit_conformance(&leaky_client, "wire_v1", cutoff).await;
    h1.abort();
    assert_eq!(res_leaky.status, VerifyCheckStatus::Fail);
    assert!(res_leaky.detail.contains("PIT LEAKAGE BLOCKED"));

    // 2. Compliant server strictly respecting `published_at < before` and `[0.0, 1.0]` scores.
    let ok_app = Router::new()
        .route(
            "/v1/search/similar-news",
            post(|| async {
                Json(serde_json::json!({
                    "items": [
                        {
                            "public_id": "ok-1",
                            "published_at": "2026-12-08T08:00:00Z",
                            "title": "past",
                            "snippet": "...",
                            "similarity_score": 0.85
                        }
                    ]
                }))
            }),
        )
        .route(
            "/v1/search/themes",
            post(|| async {
                Json(serde_json::json!({
                    "items": [
                        {"board_code": "cls82534", "board_name": "华为昇腾", "relevance_score": 0.91, "evidence": "hybrid"}
                    ]
                }))
            }),
        );
    let (ok_url, h2) = spawn_mock(ok_app).await;
    let ok_client =
        OutboundHttpClient::new(&ok_url, OutboundAuth::None, OutboundRetryPolicy::default())
            .unwrap();
    let res_ok = verify_rag_pit_conformance(&ok_client, "wire_v1", cutoff).await;
    h2.abort();
    assert_eq!(res_ok.status, VerifyCheckStatus::Pass, "{}", res_ok.detail);

    // 3. Raw unnormalized logit (> 1.0) on themes is rejected.
    let bad_score_app = Router::new()
        .route(
            "/v1/search/similar-news",
            post(|| async { Json(serde_json::json!({"items": []})) }),
        )
        .route(
            "/v1/search/themes",
            post(|| async {
                Json(serde_json::json!({
                    "items": [
                        {"board_code": "cls82534", "board_name": "华为昇腾", "relevance_score": 4.2, "evidence": "raw_logit"}
                    ]
                }))
            }),
        );
    let (bad_url, h3) = spawn_mock(bad_score_app).await;
    let bad_client =
        OutboundHttpClient::new(&bad_url, OutboundAuth::None, OutboundRetryPolicy::default())
            .unwrap();
    let res_bad = verify_rag_pit_conformance(&bad_client, "wire_v1", cutoff).await;
    h3.abort();
    assert_eq!(res_bad.status, VerifyCheckStatus::Fail);
    assert!(res_bad.detail.contains("relevance_score"));
}

#[tokio::test]
async fn news_feed_and_l2_extract_conformance_validate_bounds_and_enums() {
    let from = DateTime::parse_from_rfc3339("2026-12-10T01:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let to = DateTime::parse_from_rfc3339("2026-12-10T07:00:00Z")
        .unwrap()
        .with_timezone(&Utc);

    let app = Router::new()
        .route(
            "/v1/articles",
            get(|| async {
                Json(serde_json::json!({
                    "items": [
                        {"public_id": "n-1", "published_at": "2026-12-10T03:00:00Z", "title": "ok"}
                    ]
                }))
            }),
        )
        .route(
            "/v1/extract/news-signal",
            post(|| async {
                Json(serde_json::json!({
                    "authority_tier": "T2",
                    "horizon": "multi_day",
                    "novelty": "first_release",
                    "notice_flag": "none",
                    "reason": "部委正式文件"
                }))
            }),
        );
    let (url, h) = spawn_mock(app).await;
    let client =
        OutboundHttpClient::new(&url, OutboundAuth::None, OutboundRetryPolicy::default()).unwrap();
    let news_res = verify_news_feed_conformance(&client, "wire_v1", from, to).await;
    let l2_res = verify_l2_extract_conformance(&client, "wire_v1").await;
    h.abort();
    assert_eq!(
        news_res.status,
        VerifyCheckStatus::Pass,
        "{}",
        news_res.detail
    );
    assert_eq!(l2_res.status, VerifyCheckStatus::Pass, "{}", l2_res.detail);

    // Forbidden directional trade prediction key must fail L2 check.
    let bad_l2 = Router::new().route(
        "/v1/extract/news-signal",
        post(|| async {
            Json(serde_json::json!({
                "authority_tier": "T2",
                "horizon": "multi_day",
                "novelty": "first_release",
                "notice_flag": "none",
                "target_price": 88.8
            }))
        }),
    );
    let (url2, h2) = spawn_mock(bad_l2).await;
    let c2 =
        OutboundHttpClient::new(&url2, OutboundAuth::None, OutboundRetryPolicy::default()).unwrap();
    let bad_res = verify_l2_extract_conformance(&c2, "wire_v1").await;
    h2.abort();
    assert_eq!(bad_res.status, VerifyCheckStatus::Fail);
    assert!(bad_res.detail.contains("target_price"));
}

#[tokio::test]
async fn l0_profile_verify_deps_runs_offline_without_failure() {
    let deploy = DxDeployConfig::from_profile(DeployProfile::L0);
    let report = run_verify_deps(None, &deploy, None).await;
    assert_ne!(report.overall, VerifyCheckStatus::Fail);
    assert!(report.passed >= 1);
}
