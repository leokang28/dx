//! DX Post-Close Review Terminal HTTP `/api/v2/*` routes & embedded Web UI assets.
use super::error::{ApiError, json_rejection};
use crate::{
    domain::{daily_brief::render_daily_brief_markdown, error::DomainError},
    infrastructure::{knowledge_gateway::KnowledgeGateway, store::PgStore},
};
use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::header,
    response::IntoResponse,
    routing::{get, post},
};
use chrono::NaiveDate;
use serde::Deserialize;

const INDEX_HTML: &str = include_str!("../web/index.html");
const STYLES_CSS: &str = include_str!("../web/styles.css");
const APP_JS: &str = include_str!("../web/app.js");

async fn index_html() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        INDEX_HTML,
    )
}

async fn styles_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        STYLES_CSS,
    )
}

async fn app_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        APP_JS,
    )
}

fn query_ok<T>(q: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    Ok(
        q.map_err(|_| ApiError(DomainError::invalid("query", "invalid query parameters").into()))?
            .0,
    )
}

#[derive(Deserialize)]
struct LimitQuery {
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct DailyBriefQuery {
    date: Option<NaiveDate>,
}

#[derive(Deserialize)]
struct RotationQuery {
    days: Option<usize>,
}

#[derive(Deserialize)]
struct StockSearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct StockXrayQuery {
    days: Option<usize>,
}

async fn list_daily_briefs(
    State(store): State<PgStore>,
    q: Result<Query<LimitQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let items = store.list_daily_briefs(q.limit.unwrap_or(60)).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn get_mainline_rotation(
    State(store): State<PgStore>,
    q: Result<Query<RotationQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let res = store.get_mainline_rotation(q.days.unwrap_or(25)).await?;
    Ok(Json(serde_json::to_value(res).unwrap()))
}

async fn get_daily_brief(
    State(store): State<PgStore>,
    q: Result<Query<DailyBriefQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let brief = store.get_daily_brief(q.date).await?;
    Ok(Json(serde_json::to_value(brief).unwrap()))
}

async fn get_daily_brief_markdown(
    State(store): State<PgStore>,
    q: Result<Query<DailyBriefQuery>, QueryRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let q = query_ok(q)?;
    let brief = store.get_daily_brief(q.date).await?;
    let md = render_daily_brief_markdown(&brief);
    Ok(([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], md))
}

async fn search_stocks(
    State(store): State<PgStore>,
    q: Result<Query<StockSearchQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let items = store
        .search_stocks(q.q.as_deref().unwrap_or(""), q.limit.unwrap_or(15))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn get_stock_xray(
    State(store): State<PgStore>,
    symbol: Result<Path<String>, PathRejection>,
    q: Result<Query<StockXrayQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Path(sym) =
        symbol.map_err(|_| ApiError(DomainError::invalid("symbol", "invalid symbol").into()))?;
    let q = query_ok(q)?;
    let res = store.get_stock_xray(&sym, q.days.unwrap_or(60)).await?;
    Ok(Json(serde_json::to_value(res).unwrap()))
}

#[derive(Deserialize)]
struct SimilarNewsRequest {
    query: String,
    before: Option<chrono::DateTime<chrono::Utc>>,
    exclude_public_id: Option<String>,
    limit: Option<usize>,
}

async fn search_similar_news(
    body: Result<Json<SimilarNewsRequest>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    if req.query.trim().is_empty() {
        return Err(ApiError(
            DomainError::invalid("query", "query cannot be empty").into(),
        ));
    }
    let before = req.before.unwrap_or_else(chrono::Utc::now);
    let Some(gw) = KnowledgeGateway::from_env() else {
        return Ok(Json(serde_json::json!({
            "available": false,
            "before": before,
            "items": [],
            "note": "knowledge-platform gateway not configured"
        })));
    };
    match gw
        .search_similar_news(
            &req.query,
            before,
            req.limit.unwrap_or(8),
            req.exclude_public_id.as_deref(),
        )
        .await
    {
        Ok(items) => Ok(Json(serde_json::json!({
            "available": true,
            "before": before,
            "items": items,
        }))),
        Err(e) => Ok(Json(serde_json::json!({
            "available": false,
            "before": before,
            "items": [],
            "note": format!("knowledge-platform unavailable: {e}")
        }))),
    }
}

pub(super) fn routes() -> Router<PgStore> {
    Router::new()
        .route("/", get(index_html))
        .route("/assets/styles.css", get(styles_css))
        .route("/assets/app.js", get(app_js))
        .route("/api/v2/daily-brief/list", get(list_daily_briefs))
        .route("/api/v2/daily-brief/rotation", get(get_mainline_rotation))
        .route("/api/v2/daily-brief/latest", get(get_daily_brief))
        .route(
            "/api/v2/daily-brief/markdown",
            get(get_daily_brief_markdown),
        )
        .route("/api/v2/stocks/search", get(search_stocks))
        .route("/api/v2/stocks/{symbol}/xray", get(get_stock_xray))
        .route("/api/v2/rag/similar-news", post(search_similar_news))
}
