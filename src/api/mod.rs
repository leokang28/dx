//! HTTP transport for DX post-close review terminal.
mod error;
pub mod open_gateway;
pub mod openapi;
mod v2;
use crate::infrastructure::{
    cache::{GZIP_MIN_BYTES, accepts_gzip, gzip_compress_bytes},
    store::PgStore,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderValue, StatusCode, header},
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

/// Transparent pure-Rust gzip compression middleware for dynamic/uncached responses >= 1 KiB.
/// Pre-compressed `CachedHttpBody` responses already set `Content-Encoding: gzip` and bypass this
/// middleware at zero CPU cost.
async fn compress_gzip(request: Request, next: Next) -> Response {
    let want_gzip = accepts_gzip(request.headers());
    let response = next.run(request).await;
    if !want_gzip
        || !response.status().is_success()
        || response.headers().contains_key(header::CONTENT_ENCODING)
    {
        return response;
    }
    let is_compressible = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| {
            ct.starts_with("application/json")
                || ct.starts_with("application/javascript")
                || ct.starts_with("text/")
                || ct.starts_with("image/svg+xml")
        });
    if !is_compressible {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(raw_bytes) = axum::body::to_bytes(body, 16 * 1024 * 1024).await else {
        return error::response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "response_body_limit",
            false,
            None,
        );
    };
    if raw_bytes.len() < GZIP_MIN_BYTES {
        return Response::from_parts(parts, Body::from(raw_bytes));
    }
    let compressed = if raw_bytes.len() >= 64 * 1024 {
        let owned = raw_bytes.clone();
        tokio::task::spawn_blocking(move || gzip_compress_bytes(&owned))
            .await
            .ok()
            .flatten()
    } else {
        gzip_compress_bytes(&raw_bytes)
    };
    if let Some(gz) = compressed {
        parts.headers.remove(header::CONTENT_LENGTH);
        parts
            .headers
            .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        parts
            .headers
            .insert(header::VARY, HeaderValue::from_static("accept-encoding"));
        Response::from_parts(parts, Body::from(gz))
    } else {
        Response::from_parts(parts, Body::from(raw_bytes))
    }
}

async fn observe(request: Request, next: Next) -> Response {
    let request_id = uuid::Uuid::new_v4().to_string();
    let start = Instant::now();
    let mut response = match tokio::time::timeout(Duration::from_secs(65), next.run(request)).await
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

pub fn spawn_startup_warmup(store: PgStore) {
    tokio::spawn(async move {
        let started = Instant::now();
        // Phase 1: warm CLS catalog, upstream stock_info catalog, and 120d legacy rotation metadata.
        let (cls_res, up_res, leg_res) = tokio::join!(
            store.get_cls_board_catalog(),
            store.get_upstream_stock_info_catalog(),
            store.warm_legacy_rotation_meta(120),
        );
        // Phase 2: warm default Tab 1 & Tab 3 hot responses so the very first user visit hits RAM.
        let (brief_res, rot25_res, rot60_res) = tokio::join!(
            v2::load_or_build_daily_brief_body(&store, None),
            store.get_mainline_rotation_cached_body(25, None),
            store.get_mainline_rotation_cached_body(60, None),
        );
        tracing::info!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            cls_boards = cls_res.map(|c| c.boards.len()).unwrap_or(0),
            upstream_stocks = up_res.map(|u| u.items.len()).unwrap_or(0),
            legacy_rot_warmed = leg_res.unwrap_or(0),
            brief_warmed = brief_res.is_ok(),
            rot25_warmed = rot25_res.is_ok(),
            rot60_warmed = rot60_res.is_ok(),
            "startup cache warmup completed"
        );
        // Phase 3: asynchronously pre-warm default Tab 5 full-history scorecard (2020-02+ / up to
        // 2500d) + immutable per-day summary cache & superset bar map so first visit, sub-window
        // changes, and regime switches hit RAM in milliseconds without touching PG TOAST or RDS.
        let sc_started = Instant::now();
        let sc_days = crate::infrastructure::daily_brief::DEFAULT_FULL_SCORECARD_DAYS;
        let sc_res = store.get_signal_scorecard_cached_body(sc_days).await;
        tracing::info!(
            elapsed_ms = sc_started.elapsed().as_millis() as u64,
            window_days = sc_days,
            scorecard_full_warmed = sc_res.is_ok(),
            "startup scorecard warmup completed"
        );
    });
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
        .layer(middleware::from_fn_with_state(
            store.clone(),
            open_gateway::open_api_gate,
        ))
        .layer(middleware::from_fn(compress_gzip))
        .layer(middleware::from_fn(observe))
        .with_state(store)
}
