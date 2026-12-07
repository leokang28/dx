#[path = "common/roles.rs"]
mod fixture;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use dx::{api::router, application::roles::query_roles};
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
            &to_bytes(response.into_body(), 16 * 1024 * 1024)
                .await
                .unwrap(),
        )
        .unwrap(),
    )
}
#[sqlx::test]
async fn api_exposes_six_roles_and_bound_context_with_structured_failures(pool: PgPool) {
    let (store, r) = fixture::fixture(&pool).await;
    let before = fixture::base::snapshot(&pool).await;
    let app = router(store.clone());
    let (status, rules) = call(&app, "GET", "/roles/rules", None).await;
    assert_eq!(status, StatusCode::OK);
    let request = serde_json::to_value(&r).unwrap();
    let (status, result) = call(&app, "POST", "/roles/query", Some(request.clone())).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["content_hash"],
        query_roles(&store, &r).await.unwrap().content_hash
    );
    assert_eq!(result["request"], request);
    assert_eq!(result["rule_hash"], rules["rule_hash"]);
    assert_eq!(result["counts"]["evidence"], 18);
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
        (
            "member_run_id",
            json!(uuid::Uuid::new_v4()),
            StatusCode::NOT_FOUND,
        ),
        ("rule_version", json!("future"), StatusCode::BAD_REQUEST),
        ("padding", json!("x".repeat(8192)), StatusCode::BAD_REQUEST),
    ] {
        let mut bad = request.clone();
        bad[key] = value;
        let (status, error) = call(&app, "POST", "/roles/query", Some(bad)).await;
        assert_eq!(status, expected, "{error}");
        assert!(error["error"]["code"].is_string());
    }
    for (key, value, expected) in [
        (
            "mode",
            json!("strict_live"),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        ("as_of", json!("2026-10-08T08:00:01Z"), StatusCode::CONFLICT),
    ] {
        let mut bad = request.clone();
        bad["context"][key] = value;
        assert_eq!(
            call(&app, "POST", "/roles/query", Some(bad)).await.0,
            expected
        );
    }
    assert_eq!(fixture::base::snapshot(&pool).await, before);
    sqlx::raw_sql("ALTER TABLE theme_member_run DISABLE TRIGGER member_run_guard; UPDATE theme_member_run SET expected_members=1025; ALTER TABLE theme_member_run ENABLE TRIGGER member_run_guard;").execute(&pool).await.unwrap();
    let (status, error) = call(&app, "POST", "/roles/query", Some(request)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["code"], "capacity_exceeded");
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
async fn cli_preserves_original_context_without_source_credentials_and_fails_nonzero(pool: PgPool) {
    let (_, r) = fixture::fixture(&pool).await;
    let before = fixture::base::snapshot(&pool).await;
    let rules = std::process::Command::new(env!("CARGO_BIN_EXE_dx"))
        .env_clear()
        .arg("role-rules")
        .output()
        .unwrap();
    assert!(rules.status.success());
    let out = cli(
        &pool,
        vec![
            "role-request".into(),
            "--member-run-id".into(),
            r.member_run_id.to_string(),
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
    let path = std::env::temp_dir().join(format!("dx-roles-{}.json", uuid::Uuid::new_v4()));
    std::fs::write(&path, out.stdout).unwrap();
    let args = vec!["roles".into(), path.to_str().unwrap().into()];
    let first = cli(&pool, args.clone()).await;
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(first.stdout, cli(&pool, args.clone()).await.stdout);
    let mut bad = request;
    bad["context"]["input_manifest_id"] = json!(uuid::Uuid::new_v4());
    std::fs::write(&path, bad.to_string()).unwrap();
    assert!(!cli(&pool, args).await.status.success());
    std::fs::remove_file(path).unwrap();
    assert_eq!(fixture::base::snapshot(&pool).await, before);
}
