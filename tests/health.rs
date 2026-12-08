use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use dx::{api::router, infrastructure::store::PgStore};
use sqlx::PgPool;
use tower::ServiceExt;

#[sqlx::test(migrations = "./migrations")]
async fn health_live_ready_and_legacy_routes_removed(pool: PgPool) {
    let app = router(PgStore::new(pool.clone()));

    let live = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health/live")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(live.status(), StatusCode::OK);
    assert!(live.headers().contains_key("x-request-id"));

    let ready = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ready.status(), StatusCode::OK);

    // Removed backtest & M0-M5 endpoints must cleanly return 404.
    for removed in [
        "/api/v2/sector-study/events",
        "/api/v2/event-study/overview",
        "/api/v2/hypotheses",
        "/api/v2/experiments",
        "/api/v2/simulations",
        "/api/v2/market/snapshot",
        "/history/rules",
    ] {
        let resp = app
            .clone()
            .oneshot(Request::builder().uri(removed).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::NOT_FOUND,
            "expected 404 for {removed}"
        );
    }

    // Wrong HTTP method returns 405.
    let bad_method = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/health/live")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_method.status(), StatusCode::METHOD_NOT_ALLOWED);

    // Corrupting schema_identity fails readiness check cleanly with 503.
    sqlx::query("ALTER TABLE schema_identity DROP CONSTRAINT schema_identity_schema_family_check")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE schema_identity SET schema_family = 'other'")
        .execute(&pool)
        .await
        .unwrap();
    let unready = app
        .oneshot(
            Request::builder()
                .uri("/health/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unready.status(), StatusCode::SERVICE_UNAVAILABLE);
}
