//! RAG similar-news, stateless charter ledger audit, system introspection, and AI NDJSON / HITL handlers.
use super::brief_handlers::query_ok;
use crate::{
    api::{
        error::{ApiError, json_rejection},
        openapi,
    },
    domain::{
        daily_brief::{
            build_compact_daily_brief_summary_with_policy, build_next_day_watchlist_with_policy,
            evaluate_macro_lights_with_policy,
        },
        error::DomainError,
        ledger_audit::LedgerAuditOptions,
    },
    infrastructure::{
        ai_assistant::{
            DesensitizedLedgerSummary, HitlConfirmToken, render_deterministic_brief_commentary,
            render_deterministic_ledger_coach, spawn_ai_ndjson_body,
        },
        cache::{CachedHttpBody, accepts_gzip},
        ledger_audit::run_ledger_audit_service,
        store::PgStore,
    },
};
use axum::{
    Json,
    body::Bytes,
    extract::{
        Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::HeaderMap,
    response::Response,
};
use chrono::NaiveDate;
use serde::Deserialize;
use std::time::Duration;

#[derive(Deserialize)]
pub(super) struct SimilarNewsRequest {
    query: String,
    before: Option<chrono::DateTime<chrono::Utc>>,
    exclude_public_id: Option<String>,
    limit: Option<usize>,
}

const SIMILAR_NEWS_CACHE_TTL: Duration = Duration::from_secs(600);

pub(super) async fn search_similar_news(
    State(store): State<PgStore>,
    headers: HeaderMap,
    body: Result<Json<SimilarNewsRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    let query_trimmed = req.query.trim();
    if query_trimmed.is_empty() {
        return Err(ApiError(
            DomainError::invalid("query", "query cannot be empty").into(),
        ));
    }
    let before = req.before.unwrap_or_else(chrono::Utc::now);
    let limit = req.limit.unwrap_or(8);
    let Some(gw) = store.knowledge_gateway() else {
        let payload = serde_json::json!({
            "available": false,
            "before": before,
            "items": [],
            "note": "knowledge-platform gateway not configured"
        });
        let resp_body = CachedHttpBody::from_bytes(Bytes::from(
            serde_json::to_vec(&payload).unwrap_or_default(),
        ));
        return Ok(resp_body.into_response("application/json", accepts_gzip(&headers)));
    };

    let cache_key = (
        query_trimmed.to_string(),
        before.timestamp() / 60,
        limit,
        req.exclude_public_id.clone(),
    );
    if let Some(hit) = store
        .similar_news_cache
        .get_within(&cache_key, SIMILAR_NEWS_CACHE_TTL)
    {
        return Ok(hit.into_response("application/json", accepts_gzip(&headers)));
    }
    let flight_key = format!(
        "simnews:{}:{}:{limit}:{:?}",
        cache_key.0, cache_key.1, cache_key.3
    );
    let _flight = store.singleflight.lock(&flight_key).await;
    if let Some(hit) = store
        .similar_news_cache
        .get_within(&cache_key, SIMILAR_NEWS_CACHE_TTL)
    {
        return Ok(hit.into_response("application/json", accepts_gzip(&headers)));
    }

    match gw
        .search_similar_news(
            query_trimmed,
            before,
            limit,
            req.exclude_public_id.as_deref(),
        )
        .await
    {
        Ok(items) => {
            let payload = serde_json::json!({
                "available": true,
                "before": before,
                "items": items,
            });
            let resp_body = CachedHttpBody::from_bytes(Bytes::from(
                serde_json::to_vec(&payload).unwrap_or_default(),
            ));
            store
                .similar_news_cache
                .insert(cache_key, resp_body.clone());
            Ok(resp_body.into_response("application/json", accepts_gzip(&headers)))
        }
        Err(e) => {
            let payload = serde_json::json!({
                "available": false,
                "before": before,
                "items": [],
                "note": format!("knowledge-platform unavailable: {e}")
            });
            let resp_body = CachedHttpBody::from_bytes(Bytes::from(
                serde_json::to_vec(&payload).unwrap_or_default(),
            ));
            Ok(resp_body.into_response("application/json", accepts_gzip(&headers)))
        }
    }
}

#[derive(Deserialize)]
pub(super) struct LedgerAuditRequest {
    ledger_text: String,
    since: Option<NaiveDate>,
    until: Option<NaiveDate>,
    stage: Option<u8>,
    capital: Option<f64>,
    #[serde(default = "default_true")]
    enrich_market: bool,
}

fn default_true() -> bool {
    true
}

pub(super) async fn audit_charter_ledger(
    State(store): State<PgStore>,
    body: Result<Json<LedgerAuditRequest>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    if req.ledger_text.trim().is_empty() {
        return Err(ApiError(
            DomainError::invalid("ledger_text", "请先上传有效的交割单文件").into(),
        ));
    }
    let opts = LedgerAuditOptions {
        since: req.since,
        until: req.until,
        stage: req.stage,
        capital: req.capital,
    };
    let report =
        run_ledger_audit_service(Some(&store), &req.ledger_text, &opts, req.enrich_market).await?;
    Ok(Json(serde_json::to_value(report).unwrap()))
}

#[derive(Deserialize)]
pub(super) struct OpenApiQuery {
    tier: Option<String>,
}

pub(super) async fn get_openapi_spec(
    q: Result<Query<OpenApiQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    Ok(Json(openapi::build_openapi_spec(q.tier.as_deref())))
}

pub(super) async fn get_system_capabilities(
    State(store): State<PgStore>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let matrix = store.get_capability_matrix().await?;
    Ok(Json(serde_json::to_value(matrix).unwrap()))
}

pub(super) async fn get_system_policy(
    State(store): State<PgStore>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::to_value(store.loaded_policy()).unwrap()))
}

pub(super) async fn get_system_config_schema() -> Json<serde_json::Value> {
    Json(crate::infrastructure::deploy_config::build_config_enum_catalog())
}

#[derive(Deserialize)]
pub(super) struct AiBriefCommentaryRequest {
    date: Option<NaiveDate>,
    user_prompt: Option<String>,
}

fn ndjson_response(body: axum::body::Body) -> Response {
    Response::builder()
        .status(axum::http::StatusCode::OK)
        .header(
            axum::http::header::CONTENT_TYPE,
            "application/x-ndjson; charset=utf-8",
        )
        .header(axum::http::header::CACHE_CONTROL, "no-cache, no-transform")
        .header("x-accel-buffering", "no")
        .body(body)
        .expect("valid NDJSON streaming response")
}

pub(super) async fn stream_ai_brief_commentary(
    State(store): State<PgStore>,
    body: Result<Json<AiBriefCommentaryRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    let probe = store.probe_daily_brief_cache_key(req.date).await?;
    let (brief_res, macro_history) = tokio::join!(
        store.get_daily_brief(Some(probe.report_date)),
        store.load_recent_macro_history(probe.market_session_date, 121),
    );
    let brief = brief_res?;
    let policy_cfg = store.loaded_policy().policy.clone();
    let (facts_hash, facts_json, fallback_chunks) = tokio::task::spawn_blocking(move || {
        let lights =
            evaluate_macro_lights_with_policy(&brief, &macro_history, &policy_cfg.macro_lights);
        let wl = build_next_day_watchlist_with_policy(&brief, Some(&lights), &policy_cfg);
        let summary =
            build_compact_daily_brief_summary_with_policy(&brief, &lights, &wl, &policy_cfg);
        let hash = summary.content_hash.clone();
        let json = serde_json::to_string(&summary).unwrap_or_else(|_| "{}".into());
        let fallback = render_deterministic_brief_commentary(&summary);
        (hash, json, fallback)
    })
    .await
    .map_err(|_| {
        ApiError(DomainError::new("internal", "ai_commentary", "compact build failed").into())
    })?;

    let stream_body = spawn_ai_ndjson_body(
        store.ai_config().clone(),
        "brief_commentary",
        facts_hash,
        facts_json,
        req.user_prompt,
        fallback_chunks,
    );
    Ok(ndjson_response(stream_body))
}

#[derive(Deserialize)]
pub(super) struct AiLedgerConfirmTokenRequest {
    summary: DesensitizedLedgerSummary,
}

pub(super) async fn issue_ai_ledger_confirm_token(
    State(store): State<PgStore>,
    body: Result<Json<AiLedgerConfirmTokenRequest>, JsonRejection>,
) -> Result<Json<HitlConfirmToken>, ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    let token = store.hitl_store().issue(req.summary, store.ai_config())?;
    Ok(Json(token))
}

#[derive(Deserialize)]
pub(super) struct AiLedgerCoachRequest {
    confirm_nonce: String,
    summary: DesensitizedLedgerSummary,
    user_prompt: Option<String>,
}

pub(super) async fn stream_ai_ledger_coach(
    State(store): State<PgStore>,
    body: Result<Json<AiLedgerCoachRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    req.summary.validate()?;
    let fp = req.summary.fingerprint();
    // Asymmetric HITL enforcement (RFC-0011 §4.3): single-use 60s nonce bound to exact payload preview.
    store.hitl_store().consume(&req.confirm_nonce, &fp)?;
    let facts_json = serde_json::to_string(&req.summary).unwrap_or_else(|_| "{}".into());
    let fallback_chunks = render_deterministic_ledger_coach(&req.summary);
    let stream_body = spawn_ai_ndjson_body(
        store.ai_config().clone(),
        "ledger_coach",
        fp,
        facts_json,
        req.user_prompt,
        fallback_chunks,
    );
    Ok(ndjson_response(stream_body))
}
