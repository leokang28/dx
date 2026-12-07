mod common;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use dx::{api::router, infrastructure::facts::PgStore};
use sqlx::PgPool;
use tower::ServiceExt;
#[sqlx::test]
async fn creation_retries_conflicts_validation_and_capabilities(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let setup = common::create_job(&store, "setup").await;
    let app = router(store);
    let mut body = serde_json::to_value(setup.frozen.request).unwrap();
    body["idempotency_key"] = "api-create".into();
    let request = |body: &str| {
        Request::builder()
            .method("POST")
            .uri("/replay/jobs")
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap()
    };
    let first = app
        .clone()
        .oneshot(request(&body.to_string()))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::ACCEPTED);
    let first: serde_json::Value =
        serde_json::from_slice(&to_bytes(first.into_body(), 4096).await.unwrap()).unwrap();
    let second = app
        .clone()
        .oneshot(request(&body.to_string()))
        .await
        .unwrap();
    let second: serde_json::Value =
        serde_json::from_slice(&to_bytes(second.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(first["run_id"], second["run_id"]);
    body["range_end"] = "2026-01-05T09:00:00Z".into();
    assert_eq!(
        app.clone()
            .oneshot(request(&body.to_string()))
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    body["output"] = "prediction".into();
    assert_eq!(
        app.clone()
            .oneshot(request(&body.to_string()))
            .await
            .unwrap()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        app.clone()
            .oneshot(request("{broken"))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    body.as_object_mut().unwrap().remove("context");
    assert_eq!(
        app.oneshot(request(&body.to_string()))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
}
