//! Daily brief, rotation, scorecard, stock search, and stock X-Ray HTTP handlers.
use crate::{
    api::error::ApiError,
    domain::{
        daily_brief::{
            PrevDayReconciliation, PrevDayWatchReconciliationItem,
            build_compact_daily_brief_summary_with_policy, build_market_anchors,
            build_next_day_watchlist_full_with_policy, build_next_day_watchlist_with_policy,
            evaluate_charter_position_tier_with_policy, evaluate_macro_lights_with_policy,
        },
        error::DomainError,
    },
    infrastructure::{
        cache::{CachedHttpBody, accepts_gzip},
        store::PgStore,
    },
};
use axum::{
    Json,
    body::Bytes,
    extract::{
        Path, Query, State,
        rejection::{PathRejection, QueryRejection},
    },
    http::HeaderMap,
    response::Response,
};
use chrono::NaiveDate;
use serde::Deserialize;

pub(super) fn query_ok<T>(q: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    Ok(
        q.map_err(|_| ApiError(DomainError::invalid("query", "invalid query parameters").into()))?
            .0,
    )
}

#[derive(Deserialize)]
pub(super) struct LimitQuery {
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub(super) struct DailyBriefQuery {
    date: Option<NaiveDate>,
}

#[derive(Deserialize)]
pub(super) struct RotationQuery {
    days: Option<usize>,
    end_date: Option<NaiveDate>,
    regime: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct StockSearchQuery {
    q: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub(super) struct StockXrayQuery {
    days: Option<usize>,
}

pub(super) async fn list_daily_briefs(
    State(store): State<PgStore>,
    q: Result<Query<LimitQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let items = store.list_daily_briefs(q.limit.unwrap_or(60)).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub(super) async fn get_mainline_rotation(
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

pub(super) async fn get_signal_scorecard(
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

pub(super) async fn get_daily_brief(
    State(store): State<PgStore>,
    headers: HeaderMap,
    q: Result<Query<DailyBriefQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let q = query_ok(q)?;
    let body = load_or_build_daily_brief_body(&store, q.date).await?;
    Ok(body.into_response("application/json", accepts_gzip(&headers)))
}

pub(super) async fn get_daily_brief_compact(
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

pub(super) async fn get_daily_brief_markdown(
    State(store): State<PgStore>,
    headers: HeaderMap,
    q: Result<Query<DailyBriefQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let q = query_ok(q)?;
    let body = store.get_daily_brief_markdown_cached_body(q.date).await?;
    Ok(body.into_response("text/markdown; charset=utf-8", accepts_gzip(&headers)))
}

pub(super) async fn search_stocks(
    State(store): State<PgStore>,
    q: Result<Query<StockSearchQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let items = store
        .search_stocks(q.q.as_deref().unwrap_or(""), q.limit.unwrap_or(15))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

pub(super) async fn get_stock_xray(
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
