#[path = "common/explanations.rs"]
mod fixture;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use dx::{api::router, application::explanations::explain_security};
use serde_json::{Value, json};
use sqlx::{ConnectOptions, PgPool};
use tower::ServiceExt;
async fn call(
    app: &axum::Router,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(
                    body.map(|v| Body::from(v.to_string()))
                        .unwrap_or_else(Body::empty),
                )
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.headers().contains_key("x-request-id"));
    let status = response.status();
    (
        status,
        serde_json::from_slice(
            &to_bytes(response.into_body(), 4 * 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap(),
    )
}
#[sqlx::test]
async fn api_returns_complete_bound_evidence_and_structured_failures(pool: PgPool) {
    let (store, r) = fixture::fixture(&pool, None).await;
    let before = fixture::snapshot(&pool).await;
    let app = router(store.clone());
    let (status, rules) = call(&app, "GET", "/explanations/rules", None).await;
    assert_eq!(status, StatusCode::OK);
    let request = serde_json::to_value(&r).unwrap();
    let (status, result) = call(&app, "POST", "/explanations/query", Some(request.clone())).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["content_hash"],
        explain_security(&store, &r).await.unwrap().content_hash
    );
    assert_eq!(result["rule_hash"], rules["rule_hash"]);
    assert_eq!(result["request"], request);
    assert_eq!(result["status"], "unknown");
    assert!(
        result["explanations"][0]["evidence"]
            .as_array()
            .is_some_and(|v| !v.is_empty())
    );
    for field in [
        "owner_token",
        "generation",
        "lease_until",
        "request_payload",
    ] {
        assert!(result.get(field).is_none());
    }
    for (key, value, expected) in [
        ("unknown", json!(true), StatusCode::BAD_REQUEST),
        ("security_id", json!("oops"), StatusCode::BAD_REQUEST),
        ("evidence_run_ids", json!([]), StatusCode::BAD_REQUEST),
        (
            "report_id",
            json!(uuid::Uuid::new_v4()),
            StatusCode::NOT_FOUND,
        ),
        ("rule_version", json!("unknown"), StatusCode::BAD_REQUEST),
        ("padding", json!("x".repeat(32768)), StatusCode::BAD_REQUEST),
    ] {
        let mut bad = request.clone();
        bad[key] = value;
        let (status, error) = call(&app, "POST", "/explanations/query", Some(bad)).await;
        assert_eq!(status, expected, "{error}");
        assert!(error["error"]["code"].is_string());
    }
    let mut bad = request.clone();
    bad["context"]["mode"] = "strict_live".into();
    assert_eq!(
        call(&app, "POST", "/explanations/query", Some(bad)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let mut bad = request.clone();
    bad["context"]["as_of"] = "2026-10-08T08:00:01Z".into();
    assert_eq!(
        call(&app, "POST", "/explanations/query", Some(bad)).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(fixture::snapshot(&pool).await, before);
}
async fn cli(pool: &PgPool, args: Vec<String>) -> std::process::Output {
    let url = pool.connect_options().to_url_lossy().to_string();
    tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_dx"))
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap())
            .env("DATABASE_URL", url)
            .args(args)
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}
#[sqlx::test]
async fn cli_keeps_original_context_works_without_source_credentials_and_fails_nonzero(
    pool: PgPool,
) {
    let (_store, r) = fixture::fixture(&pool, None).await;
    let before = fixture::snapshot(&pool).await;
    let out = cli(&pool, vec!["explanation-rules".into()]).await;
    assert!(out.status.success());
    let out = cli(
        &pool,
        vec![
            "explanation-request".into(),
            "--report-id".into(),
            r.report_id.to_string(),
            "--security-id".into(),
            r.security_id.clone(),
            "--evidence-run-ids".into(),
            r.evidence_run_ids[0].to_string(),
        ],
    )
    .await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let request: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(request, serde_json::to_value(&r).unwrap());
    let path = std::env::temp_dir().join(format!("dx-explain-{}.json", uuid::Uuid::new_v4()));
    std::fs::write(&path, out.stdout).unwrap();
    let args = vec!["explain".into(), path.to_str().unwrap().into()];
    let first = cli(&pool, args.clone()).await;
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(first.stdout, cli(&pool, args.clone()).await.stdout);
    let mut bad = request;
    bad["context"]["input_manifest_id"] = uuid::Uuid::new_v4().to_string().into();
    std::fs::write(&path, bad.to_string()).unwrap();
    assert!(!cli(&pool, args).await.status.success());
    std::fs::remove_file(path).unwrap();
    assert_eq!(fixture::snapshot(&pool).await, before);
}
