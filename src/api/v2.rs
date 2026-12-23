//! DX Post-Close Review Terminal HTTP `/api/v2/*` routes & embedded Web UI assets.
use super::error::{ApiError, json_rejection};
use crate::{
    domain::{
        daily_brief::{
            PrevDayReconciliation, PrevDayWatchReconciliationItem,
            build_compact_daily_brief_summary_with_policy, build_market_anchors,
            build_next_day_watchlist_full_with_policy, build_next_day_watchlist_with_policy,
            evaluate_charter_position_tier_with_policy, evaluate_macro_lights_with_policy,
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
    Json, Router,
    body::Bytes,
    extract::{
        DefaultBodyLimit, Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::HeaderMap,
    response::Response,
    routing::{get, post},
};
use chrono::NaiveDate;
use serde::Deserialize;
use std::{sync::OnceLock, time::Duration};

const INDEX_HTML: &str = include_str!("../web/index.html");
const STYLES_CSS: &str = include_str!("../web/styles.css");
const APP_JS_PARTS: &[(&str, &str)] = &[
    ("core.js", include_str!("../web/js/core.js")),
    ("daily.js", include_str!("../web/js/daily.js")),
    ("watchlist.js", include_str!("../web/js/watchlist.js")),
    ("sentiment.js", include_str!("../web/js/sentiment.js")),
    ("rotation.js", include_str!("../web/js/rotation.js")),
    ("xray.js", include_str!("../web/js/xray.js")),
    ("scorecard.js", include_str!("../web/js/scorecard.js")),
    ("audit.js", include_str!("../web/js/audit.js")),
];

fn cached_index_html() -> &'static CachedHttpBody {
    static ASSET: OnceLock<CachedHttpBody> = OnceLock::new();
    ASSET.get_or_init(|| CachedHttpBody::from_bytes(Bytes::from_static(INDEX_HTML.as_bytes())))
}

fn cached_styles_css() -> &'static CachedHttpBody {
    static ASSET: OnceLock<CachedHttpBody> = OnceLock::new();
    ASSET.get_or_init(|| CachedHttpBody::from_bytes(Bytes::from_static(STYLES_CSS.as_bytes())))
}

fn cached_app_js() -> &'static CachedHttpBody {
    static ASSET: OnceLock<CachedHttpBody> = OnceLock::new();
    ASSET.get_or_init(|| {
        let mut out = String::with_capacity(260_000);
        out.push_str("\"use strict\";\n(() => {\n");
        for (name, body) in APP_JS_PARTS {
            out.push_str("// ---- ");
            out.push_str(name);
            out.push_str(" ----\n");
            out.push_str(body);
            if !body.ends_with('\n') {
                out.push('\n');
            }
        }
        out.push_str("})();\n");
        CachedHttpBody::from_bytes(Bytes::from(out))
    })
}

async fn index_html(headers: HeaderMap) -> Response {
    cached_index_html().into_response("text/html; charset=utf-8", accepts_gzip(&headers))
}

async fn styles_css(headers: HeaderMap) -> Response {
    cached_styles_css().into_response("text/css; charset=utf-8", accepts_gzip(&headers))
}

async fn app_js(headers: HeaderMap) -> Response {
    cached_app_js().into_response(
        "application/javascript; charset=utf-8",
        accepts_gzip(&headers),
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
    end_date: Option<NaiveDate>,
    regime: Option<String>,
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
    headers: HeaderMap,
    q: Result<Query<RotationQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let q = query_ok(q)?;
    let body = store
        .get_mainline_rotation_cached_body(q.days.unwrap_or(25), q.end_date)
        .await?;
    Ok(body.into_response("application/json", accepts_gzip(&headers)))
}

async fn get_signal_scorecard(
    State(store): State<PgStore>,
    headers: HeaderMap,
    q: Result<Query<RotationQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let q = query_ok(q)?;
    let regime = crate::domain::scorecard::ScorecardRegimeFilter::parse(q.regime.as_deref());
    let body = store
        .get_signal_scorecard_cached_body_with_regime(q.days.unwrap_or(25), regime)
        .await?;
    Ok(body.into_response("application/json", accepts_gzip(&headers)))
}

/// Build and cache the enriched `/api/v2/daily-brief/latest` pre-compressed response body
/// (also callable from background startup warmup).
pub(crate) async fn load_or_build_daily_brief_body(
    store: &PgStore,
    date: Option<NaiveDate>,
) -> Result<CachedHttpBody, crate::application::error::AppError> {
    let probe = store.probe_daily_brief_cache_key(date).await?;
    let cache_key = (
        probe.content_hash.clone(),
        probe.prev_content_hash.clone(),
        probe.max_ingested,
    );
    if let Some(cached) = store.get_cached_brief_response(&cache_key) {
        return Ok(cached);
    }

    let flight_key = format!(
        "brief:{}:{:?}:{:?}",
        probe.content_hash, probe.prev_content_hash, probe.max_ingested
    );
    let _flight = store.singleflight.lock(&flight_key).await;
    if let Some(cached) = store.get_cached_brief_response(&cache_key) {
        return Ok(cached);
    }

    // Parallel cold path: fetch today's brief, previous brief, and 121-day scalar macro history together.
    let (brief_res, prev_res, macro_history) = tokio::join!(
        store.get_daily_brief(Some(probe.report_date)),
        store.get_prev_daily_brief(probe.report_date),
        store.load_recent_macro_history(probe.market_session_date, 121),
    );
    let brief = brief_res?;
    let prev_brief = prev_res.ok().flatten();
    let policy_cfg = store.loaded_policy().policy.clone();
    let macro_lights =
        evaluate_macro_lights_with_policy(&brief, &macro_history, &policy_cfg.macro_lights);
    let mut wl = build_next_day_watchlist_with_policy(&brief, Some(&macro_lights), &policy_cfg);
    let wl_ids: std::collections::BTreeSet<String> =
        wl.iter().map(|w| w.security_id.clone()).collect();
    let wl_id_refs: std::collections::BTreeSet<&str> = wl_ids.iter().map(String::as_str).collect();
    let market_anchors = build_market_anchors(&brief, &wl_id_refs);

    let wl_codes: Vec<String> = wl.iter().map(|w| w.security_id.clone()).collect();
    let prev_wl = prev_brief
        .as_ref()
        .map(|pb| build_next_day_watchlist_full_with_policy(pb, &policy_cfg.watchlist))
        .unwrap_or_default();
    let prev_codes: Vec<String> = prev_wl.iter().map(|w| w.security_id.clone()).collect();

    // Parallelize all enrichment lookups reusing the shared read-only `ifind_db` pool.
    let (anchors, recs, prev_quotes) = tokio::join!(
        store.load_execution_anchors_for_codes(brief.market_session_date, &wl_codes),
        store.load_recognition_profiles_for_codes(brief.market_session_date, &wl_codes),
        store.load_session_quotes_for_codes(brief.market_session_date, &prev_codes),
    );

    let mkt_degraded = store.has_market_source_configured()
        && ((!wl_codes.is_empty() && anchors.is_empty())
            || (!prev_codes.is_empty() && prev_quotes.is_empty()));

    // Offload 3 MB JSON assembly + serialization + gzip compression off Tokio async workers.
    let body = tokio::task::spawn_blocking(move || {
        for item in &mut wl {
            if let Some(&(ma5, low_px)) = anchors.get(&item.security_id) {
                item.ma5_px = ma5;
                item.today_low_px = low_px;
            }
            item.recognition = recs.get(&item.security_id).cloned();
        }

        let recon = prev_brief.as_ref().and_then(|pb| {
            if prev_wl.is_empty() {
                return None;
            }
            let mut today_map: std::collections::HashMap<String, Option<f64>> =
                std::collections::HashMap::new();
            for b in &brief.top_hot_concepts {
                for s in &b.top_stocks {
                    today_map
                        .entry(s.security_id.clone())
                        .or_insert(s.daily_ret);
                }
            }
            let items: Vec<PrevDayWatchReconciliationItem> = prev_wl
                .iter()
                .map(|w| {
                    let (today_open_ret, today_close_ret) = match prev_quotes.get(&w.security_id) {
                        Some(&(op, cl)) => (op, cl),
                        None => (None, today_map.get(&w.security_id).copied().flatten()),
                    };
                    let status = match today_close_ret {
                        Some(r) if r >= 0.08 => "强势连板/大涨".to_string(),
                        Some(r) if r >= 0.02 => "温和兑现".to_string(),
                        Some(r) if r <= -0.04 => "大幅回调/核按钮".to_string(),
                        Some(_) => "震荡分化".to_string(),
                        None => "待补行情".to_string(),
                    };
                    PrevDayWatchReconciliationItem {
                        security_id: w.security_id.clone(),
                        security_name: w.security_name.clone(),
                        board_name: w.board_name.clone(),
                        slot_label: w.slot_label.to_string(),
                        today_open_ret,
                        today_close_ret,
                        status,
                    }
                })
                .collect();
            Some(PrevDayReconciliation {
                prev_report_date: pb.report_date,
                items,
            })
        });

        let mut cg_val = serde_json::to_value(evaluate_charter_position_tier_with_policy(
            &brief,
            Some(&macro_lights),
            &policy_cfg,
        ))
        .unwrap();
        if let Some(cg_obj) = cg_val.as_object_mut() {
            if macro_lights.volume.code != "unknown" {
                cg_obj.insert(
                    "volume_regime".into(),
                    serde_json::json!(macro_lights.volume.label),
                );
            }
            if let Some(r60) = macro_lights.volume.amount_vs_60d_avg {
                cg_obj.insert(
                    "amount_vs_60d_avg".into(),
                    serde_json::json!((r60 * 100.0).round() / 100.0),
                );
            }
            if let Some(r5) = macro_lights.volume.amount_vs_5d_avg {
                cg_obj.insert(
                    "amount_vs_5d_avg".into(),
                    serde_json::json!((r5 * 100.0).round() / 100.0),
                );
            }
        }
        let mut val = serde_json::to_value(&brief).unwrap();
        if let Some(obj) = val.as_object_mut() {
            obj.insert("charter_guidance".into(), cg_val);
            obj.insert(
                "macro_lights".into(),
                serde_json::to_value(&macro_lights).unwrap(),
            );
            obj.insert(
                "next_day_watchlist".into(),
                serde_json::to_value(&wl).unwrap(),
            );
            if !market_anchors.is_empty() {
                obj.insert(
                    "market_anchors".into(),
                    serde_json::to_value(&market_anchors).unwrap(),
                );
            }
            if let Some(recon) = recon {
                obj.insert(
                    "prev_day_reconciliation".into(),
                    serde_json::to_value(recon).unwrap(),
                );
            }
        }
        let plain = Bytes::from(serde_json::to_vec(&val).unwrap_or_default());
        CachedHttpBody::from_bytes(plain)
    })
    .await
    .map_err(|_| DomainError::new("internal", "daily_brief", "brief encode task failed"))?;

    if !mkt_degraded {
        store.put_cached_brief_response(cache_key, body.clone());
    }
    Ok(body)
}

async fn get_daily_brief(
    State(store): State<PgStore>,
    headers: HeaderMap,
    q: Result<Query<DailyBriefQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let q = query_ok(q)?;
    let body = load_or_build_daily_brief_body(&store, q.date).await?;
    Ok(body.into_response("application/json", accepts_gzip(&headers)))
}

async fn get_daily_brief_compact(
    State(store): State<PgStore>,
    headers: HeaderMap,
    q: Result<Query<DailyBriefQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let q = query_ok(q)?;
    let probe = store.probe_daily_brief_cache_key(q.date).await?;
    let cache_key = (
        probe.content_hash.clone(),
        probe.prev_content_hash.clone(),
        probe.max_ingested,
    );
    if let Some(cached) = store.get_cached_compact_brief(&cache_key) {
        return Ok(cached.into_response("application/json", accepts_gzip(&headers)));
    }
    let flight_key = format!(
        "compact:{}:{:?}:{:?}",
        probe.content_hash, probe.prev_content_hash, probe.max_ingested
    );
    let _flight = store.singleflight.lock(&flight_key).await;
    if let Some(cached) = store.get_cached_compact_brief(&cache_key) {
        return Ok(cached.into_response("application/json", accepts_gzip(&headers)));
    }

    let (brief_res, macro_history) = tokio::join!(
        store.get_daily_brief(Some(probe.report_date)),
        store.load_recent_macro_history(probe.market_session_date, 121),
    );
    let brief = brief_res?;
    let policy_cfg = store.loaded_policy().policy.clone();
    let body = tokio::task::spawn_blocking(move || {
        let lights =
            evaluate_macro_lights_with_policy(&brief, &macro_history, &policy_cfg.macro_lights);
        let wl = build_next_day_watchlist_with_policy(&brief, Some(&lights), &policy_cfg);
        let summary =
            build_compact_daily_brief_summary_with_policy(&brief, &lights, &wl, &policy_cfg);
        let plain = Bytes::from(serde_json::to_vec(&summary).unwrap_or_default());
        CachedHttpBody::from_bytes(plain)
    })
    .await
    .map_err(|_| {
        ApiError(DomainError::new("internal", "daily_brief", "compact encode failed").into())
    })?;

    store.put_cached_compact_brief(cache_key, body.clone());
    Ok(body.into_response("application/json", accepts_gzip(&headers)))
}

async fn get_daily_brief_markdown(
    State(store): State<PgStore>,
    headers: HeaderMap,
    q: Result<Query<DailyBriefQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let q = query_ok(q)?;
    let body = store.get_daily_brief_markdown_cached_body(q.date).await?;
    Ok(body.into_response("text/markdown; charset=utf-8", accepts_gzip(&headers)))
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
    headers: HeaderMap,
    symbol: Result<Path<String>, PathRejection>,
    q: Result<Query<StockXrayQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Path(sym) =
        symbol.map_err(|_| ApiError(DomainError::invalid("symbol", "invalid symbol").into()))?;
    let q = query_ok(q)?;
    let body = store
        .get_stock_xray_cached_body(&sym, q.days.unwrap_or(60))
        .await?;
    Ok(body.into_response("application/json", accepts_gzip(&headers)))
}

#[derive(Deserialize)]
struct SimilarNewsRequest {
    query: String,
    before: Option<chrono::DateTime<chrono::Utc>>,
    exclude_public_id: Option<String>,
    limit: Option<usize>,
}

const SIMILAR_NEWS_CACHE_TTL: Duration = Duration::from_secs(600);

async fn search_similar_news(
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
struct LedgerAuditRequest {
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

async fn audit_charter_ledger(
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
struct OpenApiQuery {
    tier: Option<String>,
}

async fn get_openapi_spec(
    q: Result<Query<OpenApiQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    Ok(Json(super::openapi::build_openapi_spec(q.tier.as_deref())))
}

async fn get_system_capabilities(
    State(store): State<PgStore>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let matrix = store.get_capability_matrix().await?;
    Ok(Json(serde_json::to_value(matrix).unwrap()))
}

async fn get_system_policy(
    State(store): State<PgStore>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::to_value(store.loaded_policy()).unwrap()))
}

async fn get_system_config_schema() -> Json<serde_json::Value> {
    Json(crate::infrastructure::deploy_config::build_config_enum_catalog())
}

#[derive(Deserialize)]
struct AiBriefCommentaryRequest {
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

async fn stream_ai_brief_commentary(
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
struct AiLedgerConfirmTokenRequest {
    summary: DesensitizedLedgerSummary,
}

async fn issue_ai_ledger_confirm_token(
    State(store): State<PgStore>,
    body: Result<Json<AiLedgerConfirmTokenRequest>, JsonRejection>,
) -> Result<Json<HitlConfirmToken>, ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    let token = store.hitl_store().issue(req.summary, store.ai_config())?;
    Ok(Json(token))
}

#[derive(Deserialize)]
struct AiLedgerCoachRequest {
    confirm_nonce: String,
    summary: DesensitizedLedgerSummary,
    user_prompt: Option<String>,
}

async fn stream_ai_ledger_coach(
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

pub(super) fn routes() -> Router<PgStore> {
    Router::new()
        .route("/", get(index_html))
        .route("/assets/styles.css", get(styles_css))
        .route("/assets/app.js", get(app_js))
        .route("/api/v2/openapi.json", get(get_openapi_spec))
        .route("/api/v2/system/capabilities", get(get_system_capabilities))
        .route("/api/v2/system/policy", get(get_system_policy))
        .route(
            "/api/v2/system/config-schema",
            get(get_system_config_schema),
        )
        .route("/api/v2/daily-brief/list", get(list_daily_briefs))
        .route("/api/v2/daily-brief/rotation", get(get_mainline_rotation))
        .route("/api/v2/daily-brief/scorecard", get(get_signal_scorecard))
        .route("/api/v2/daily-brief/latest", get(get_daily_brief))
        .route("/api/v2/daily-brief/compact", get(get_daily_brief_compact))
        .route(
            "/api/v2/daily-brief/markdown",
            get(get_daily_brief_markdown),
        )
        .route("/api/v2/stocks/search", get(search_stocks))
        .route("/api/v2/stocks/{symbol}/xray", get(get_stock_xray))
        .route("/api/v2/rag/similar-news", post(search_similar_news))
        .route(
            "/api/v2/charter/audit-ledger",
            post(audit_charter_ledger).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route(
            "/api/v2/ai/brief-commentary",
            post(stream_ai_brief_commentary),
        )
        .route(
            "/api/v2/ai/ledger-coach/confirm-token",
            post(issue_ai_ledger_confirm_token),
        )
        .route("/api/v2/ai/ledger-coach", post(stream_ai_ledger_coach))
}
