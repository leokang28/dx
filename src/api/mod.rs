//! HTTP transport and response mapping. This local-only M0 service has no user accounts.
mod candidates;
mod comparison;
mod comparison_reads;
mod episodes;
mod error;
mod explanations;
mod history;
mod jobs;
mod members;
mod outcomes;
mod research;
mod roles;
mod states;
mod themes;
use crate::infrastructure::facts::PgStore;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, MatchedPath, Request, State},
    http::{HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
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
    let matched = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    let seconds = if (request.method() == Method::POST
        && matches!(matched, Some("/research/jobs" | "/comparison/jobs")))
        || matches!(
            matched,
            Some(
                "/comparison/runs/{id}"
                    | "/comparison/runs/{id}/view"
                    | "/comparison/runs/{id}/model"
                    | "/comparison/runs/{id}/summary"
                    | "/comparison/runs/{id}/pages"
                    | "/comparison/runs/{id}/exclusions"
            )
        ) {
        330
    } else if matches!(
        matched,
        Some(
            "/research/runs/{id}"
                | "/research/runs/{id}/result"
                | "/research/runs/{id}/pages"
                | "/research/runs/{id}/exclusions"
        )
    ) {
        130
    } else if matches!(request.uri().path(), "/explanations/query" | "/roles/query") {
        25
    } else {
        15
    };
    let mut response =
        match tokio::time::timeout(Duration::from_secs(seconds), next.run(request)).await {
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
    tracing::info!(%request_id,status=response.status().as_u16(),elapsed_ms=start.elapsed().as_millis() as u64,"http request completed");
    response
}
pub fn router(store: PgStore) -> Router {
    Router::new()
        .route("/comparison/rules", get(comparison::rules))
        .route(
            "/comparison/jobs",
            post(comparison::create).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route("/comparison/jobs/{id}", get(comparison::status))
        .route("/comparison/jobs/{id}/cancel", post(comparison::cancel))
        .route("/comparison/runs/{id}", get(comparison_reads::view))
        .route(
            "/comparison/runs/{id}/view",
            post(comparison_reads::fixed_view).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/comparison/runs/{id}/model",
            post(comparison_reads::model).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/comparison/runs/{id}/summary",
            post(comparison_reads::summary).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/comparison/runs/{id}/pages",
            post(comparison_reads::pages).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/comparison/runs/{id}/exclusions",
            post(comparison_reads::exclusions).layer(DefaultBodyLimit::max(8192)),
        )
        .route("/research/rules", get(research::rules))
        .route(
            "/research/jobs",
            post(research::create).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route("/research/jobs/{id}", get(research::status))
        .route("/research/jobs/{id}/cancel", post(research::cancel))
        .route("/research/runs/{id}", get(research::view))
        .route(
            "/research/runs/{id}/result",
            post(research::result).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/research/runs/{id}/pages",
            post(research::pages).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/research/runs/{id}/exclusions",
            post(research::exclusions).layer(DefaultBodyLimit::max(8192)),
        )
        .route("/history/rules", get(history::rules))
        .route(
            "/history/jobs",
            post(history::create).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route("/history/jobs/{id}", get(history::status))
        .route("/history/jobs/{id}/cancel", post(history::cancel))
        .route("/history/runs/{id}", get(history::result))
        .route(
            "/history/runs/{id}/pages",
            post(history::pages).layer(DefaultBodyLimit::max(8192)),
        )
        .route(
            "/history/runs/{id}/days/{day}",
            post(history::day).layer(DefaultBodyLimit::max(8192)),
        )
        .route("/outcomes/rules", get(outcomes::rules))
        .route(
            "/outcomes/jobs",
            post(outcomes::create).layer(DefaultBodyLimit::max(65536)),
        )
        .route("/outcomes/jobs/{id}", get(outcomes::status))
        .route("/outcomes/jobs/{id}/cancel", post(outcomes::cancel))
        .route("/outcomes/runs/{id}", get(outcomes::result))
        .route("/outcomes/runs/{id}/detail", get(outcomes::detail))
        .route("/outcomes/runs/{id}/windows", get(outcomes::windows))
        .route("/states/rules", get(states::rules))
        .route(
            "/states/jobs",
            post(states::create).layer(DefaultBodyLimit::max(65536)),
        )
        .route("/states/jobs/{id}", get(states::status))
        .route("/states/jobs/{id}/cancel", post(states::cancel))
        .route("/states/runs/{id}", get(states::result))
        .route("/states/runs/{id}/snapshots", get(states::snapshots))
        .route("/episodes/rules", get(episodes::rules))
        .route(
            "/episodes/jobs",
            post(episodes::create).layer(DefaultBodyLimit::max(32768)),
        )
        .route("/episodes/jobs/{id}", get(episodes::status))
        .route("/episodes/jobs/{id}/cancel", post(episodes::cancel))
        .route("/episodes/runs/{id}", get(episodes::result))
        .route("/episodes/runs/{id}/snapshots", get(episodes::snapshots))
        .route("/episodes/runs/{id}/relations", get(episodes::relations))
        .route("/episodes/runs/{id}/absences", get(episodes::absences))
        .route("/episodes/runs/{id}/timeline", get(episodes::timeline))
        .route("/roles/rules", get(roles::rules))
        .route(
            "/roles/query",
            post(roles::query).layer(DefaultBodyLimit::max(8192)),
        )
        .route("/explanations/rules", get(explanations::rules))
        .route(
            "/explanations/query",
            post(explanations::query).layer(DefaultBodyLimit::max(32768)),
        )
        .route("/members/rules", get(members::rules))
        .route(
            "/members/jobs",
            post(members::create).layer(DefaultBodyLimit::max(32768)),
        )
        .route("/members/jobs/{id}", get(members::status))
        .route("/members/jobs/{id}/cancel", post(members::cancel))
        .route("/members/runs/{id}", get(members::result))
        .route("/members/runs/{id}/securities", get(members::securities))
        .route("/members/runs/{id}/pool", get(members::pool))
        .route(
            "/themes/jobs",
            post(themes::create).layer(DefaultBodyLimit::max(32768)),
        )
        .route("/themes/jobs/{id}", get(themes::status))
        .route("/themes/jobs/{id}/cancel", post(themes::cancel))
        .route("/themes/runs/{id}", get(themes::result))
        .route("/themes/runs/{id}/observations", get(themes::observations))
        .route("/themes/runs/{id}/links", get(themes::links))
        .route(
            "/candidate/jobs",
            post(candidates::create).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route("/candidate/jobs/{id}", get(candidates::status))
        .route("/candidate/jobs/{id}/cancel", post(candidates::cancel))
        .route("/candidate/reports/{id}", get(candidates::report))
        .route("/candidate/reports/{id}/news", get(candidates::news))
        .route(
            "/candidate/reports/{id}/securities",
            get(candidates::securities),
        )
        .route("/candidate/reports/{id}/groups", get(candidates::groups))
        .route("/candidate/reports/{id}/edges", get(candidates::edges))
        .route(
            "/candidate/reports/{id}/news/{ordinal}/evidence",
            get(candidates::evidence),
        )
        .route("/data-quality", get(history::quality))
        .route("/replay/jobs", post(jobs::create))
        .route("/replay/jobs/{id}", get(jobs::status))
        .route("/replay/jobs/{id}/snapshots", get(history::snapshots))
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
