use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use dx::{api::router, infrastructure::facts::PgStore};
use sqlx::PgPool;
use tower::ServiceExt;
#[sqlx::test]
async fn readiness_requires_matching_migrations_and_live_does_not_require_database(pool: PgPool) {
    let app = router(PgStore::new(pool.clone()));
    let request = |path: &str| Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = app.clone().oneshot(request("/health/ready")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers().contains_key("x-request-id"));
    sqlx::query("UPDATE _sqlx_migrations SET checksum='\\x00' WHERE version=1")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        app.clone()
            .oneshot(request("/health/ready"))
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    pool.close().await;
    assert_eq!(
        app.clone()
            .oneshot(request("/health/live"))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    let response = app.oneshot(request("/health/ready")).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(body["error"]["code"], "storage_unavailable");
}
