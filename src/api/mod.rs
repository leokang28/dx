//! HTTP transport for DX post-close review terminal.
mod error;
mod v2;
use crate::infrastructure::store::PgStore;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderValue, StatusCode},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use error::ApiError;
use serde::Serialize;
use std::time::{Duration, Instant};

#[derive(Serialize)]
struct Health {
    status: &'static str,
    build_fingerprint: &'static str,
}

async fn live() -> Json<Health> {
    Json(Health {
        status: "live",
        build_fingerprint: crate::BUILD_FINGERPRINT,
    })
}

async fn ready(State(store): State<PgStore>) -> Result<Json<Health>, ApiError> {
    store.ready().await?;
    Ok(Json(Health {
        status: "ready",
        build_fingerprint: crate::BUILD_FINGERPRINT,
    }))
}

async fn observe(request: Request, next: Next) -> Response {
    let request_id = uuid::Uuid::new_v4().to_string();
    let start = Instant::now();
    let mut response = match tokio::time::timeout(Duration::from_secs(15), next.run(request)).await
    {
        Ok(response) => response,
        Err(_) => error::response(
            StatusCode::SERVICE_UNAVAILABLE,
            "request_timeout",
            true,
            None,
        ),
    };
    response.headers_mut().insert(
        "x-request-id",
        HeaderValue::from_str(&request_id).expect("UUID header"),
    );
    tracing::info!(
        %request_id,
        status = response.status().as_u16(),
        elapsed_ms = start.elapsed().as_millis() as u64,
        "http request completed"
    );
    response
}

pub fn router(store: PgStore) -> Router {
    Router::new()
        .merge(v2::routes())
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .fallback(|| async { error::response(StatusCode::NOT_FOUND, "not_found", false, None) })
        .method_not_allowed_fallback(|| async {
            error::response(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                false,
                None,
            )
        })
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(middleware::from_fn(observe))
        .with_state(store)
}
