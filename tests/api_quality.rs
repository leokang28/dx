mod common;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use dx::{api::router, application::worker::run_worker, infrastructure::facts::PgStore};
use sqlx::PgPool;
use tower::ServiceExt;
#[sqlx::test]
async fn quality_requires_exact_run_clock_version_and_preserves_unknowns(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let job = common::create_job(&store, "quality-api").await;
    let (_send, stop) = tokio::sync::watch::channel(false);
    run_worker(&store, stop, true).await.unwrap();
    let app = router(store);
    let request = |query: String| {
        Request::builder()
            .uri(format!("/data-quality?{query}"))
            .body(Body::empty())
            .unwrap()
    };
    let query = format!(
        "run_id={}&data_version={}&as_of=2026-01-05T07:00:00Z",
        job.id, job.frozen.request.context.data_version
    );
    let response = app.clone().oneshot(request(query.clone())).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 32768).await.unwrap()).unwrap();
    assert_eq!(body["report"]["status"], "unknown");
    assert_eq!(body["report"]["research_blocked"], true);
    assert_eq!(
        body["report"]["market"]["expected"],
        serde_json::Value::Null
    );
    assert!(!body["report"]["reasons"].as_array().unwrap().is_empty());
    assert_eq!(
        app.clone()
            .oneshot(request(format!("run_id={}", job.id)))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.clone()
            .oneshot(request(query.replace("07:00", "06:00")))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.oneshot(request(query.replace(
            &job.frozen.request.context.data_version.to_string(),
            &uuid::Uuid::new_v4().to_string()
        )))
        .await
        .unwrap()
        .status(),
        StatusCode::CONFLICT
    );
}
