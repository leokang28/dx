mod common;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use dx::{api::router, application::worker::run_worker, infrastructure::facts::PgStore};
use sqlx::PgPool;
use tower::ServiceExt;
#[sqlx::test]
async fn status_exposes_progress_and_attempts_without_ownership_secrets(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "status").await;
    let app = router(store.clone());
    let request = |id: String| {
        Request::builder()
            .uri(format!("/replay/jobs/{id}"))
            .body(Body::empty())
            .unwrap()
    };
    let queued = app
        .clone()
        .oneshot(request(job.id.to_string()))
        .await
        .unwrap();
    let queued: serde_json::Value =
        serde_json::from_slice(&to_bytes(queued.into_body(), 32768).await.unwrap()).unwrap();
    assert_eq!(queued["state"], "queued");
    assert_eq!(queued["attempt_count"], 0);
    let (_send, stop) = tokio::sync::watch::channel(false);
    run_worker(&store, stop, true).await.unwrap();
    let done = app
        .clone()
        .oneshot(request(job.id.to_string()))
        .await
        .unwrap();
    let done: serde_json::Value =
        serde_json::from_slice(&to_bytes(done.into_body(), 32768).await.unwrap()).unwrap();
    assert_eq!(done["state"], "succeeded");
    assert_eq!(done["checkpoint"], 1);
    assert_eq!(done["attempts"][0]["outcome"], "succeeded");
    assert_eq!(done["quality_summary"]["research_blocked_ticks"], 1);
    assert!(!done.to_string().contains("owner_token"));
    assert!(!done.to_string().contains("generation"));
    assert_eq!(
        app.clone()
            .oneshot(request(uuid::Uuid::new_v4().to_string()))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.clone()
            .oneshot(request("bad".into()))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    pool.close().await;
    assert_eq!(
        app.oneshot(request(job.id.to_string()))
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
}
