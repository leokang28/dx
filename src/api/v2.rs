//! M5 Post-Close Workbench HTTP `/api/v2/*` routes & embedded zero-Node Web UI assets.
use super::error::{ApiError, json_rejection};
use crate::{
    application::{m4_research::M4Repository, m5_pipeline::M5Repository},
    domain::{
        daily_brief::render_daily_brief_markdown,
        error::DomainError,
        m4_execution::SimulationRequest,
        m4_validation::{ExperimentRunRequest, render_markdown_report},
        m5_changes::Severity,
        m5_hypothesis::{
            CreateHypothesisRequest, HypothesisStatus, TargetKind, UpdateHypothesisRequest,
        },
        m5_snapshot::PublishSnapshotRequest,
        time::Mode,
    },
    infrastructure::{
        event_study::EventStudyCaseQuery, facts::PgStore, knowledge_gateway::KnowledgeGateway,
        m4_execution::M4ExecutionRepository, sector_study::SectorEventQuery,
    },
};
use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, patch, post},
};
use chrono::NaiveDate;
use serde::Deserialize;
use uuid::Uuid;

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

fn parse_mode(raw: Option<&str>) -> Result<Mode, ApiError> {
    match raw.unwrap_or("exploratory") {
        "strict_live" => Ok(Mode::StrictLive),
        "historical_public" => Ok(Mode::HistoricalPublic),
        "exploratory" => Ok(Mode::Exploratory),
        _ => Err(ApiError(
            DomainError::invalid("mode", "invalid mode").into(),
        )),
    }
}

fn query_ok<T>(q: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    Ok(
        q.map_err(|_| ApiError(DomainError::invalid("query", "invalid query parameters").into()))?
            .0,
    )
}

fn path_uuid(p: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, ApiError> {
    Ok(
        p.map_err(|_| ApiError(DomainError::invalid("id", "invalid UUID").into()))?
            .0,
    )
}

#[derive(Deserialize)]
struct DatesQuery {
    mode: Option<String>,
    limit: Option<usize>,
}

async fn list_dates(
    State(store): State<PgStore>,
    q: Result<Query<DatesQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let mode = q.mode.as_deref().map(|m| parse_mode(Some(m))).transpose()?;
    let items = store
        .list_snapshot_dates(mode, q.limit.unwrap_or(300))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

#[derive(Deserialize)]
struct SnapshotQuery {
    date: Option<NaiveDate>,
    mode: Option<String>,
    version: Option<i32>,
}

async fn market_snapshot(
    State(store): State<PgStore>,
    q: Result<Query<SnapshotQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let mode = parse_mode(q.mode.as_deref())?;
    let snap = store.get_snapshot(q.date, mode, q.version).await?;
    Ok(Json(serde_json::to_value(snap).unwrap()))
}

async fn publish_snapshot(
    State(store): State<PgStore>,
    body: Result<Json<PublishSnapshotRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    let res = store.publish_daily_snapshot(&req).await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(res).unwrap()),
    ))
}

#[derive(Deserialize)]
struct ThemesQuery {
    date: Option<NaiveDate>,
    mode: Option<String>,
    state: Option<String>,
}

async fn list_themes(
    State(store): State<PgStore>,
    q: Result<Query<ThemesQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let mode = parse_mode(q.mode.as_deref())?;
    let snap = store.get_snapshot(q.date, mode, None).await?;
    let items: Vec<_> = snap
        .themes_summary
        .into_iter()
        .filter(|t| {
            q.state
                .as_deref()
                .is_none_or(|st| t.state.as_deref() == Some(st))
        })
        .collect();
    Ok(Json(serde_json::json!({
        "snapshot_id": snap.id,
        "trade_date": snap.trade_date,
        "as_of": snap.as_of,
        "mode": snap.mode,
        "data_quality": snap.data_quality,
        "items": items,
    })))
}

#[derive(Deserialize)]
struct TimelineQuery {
    mode: Option<String>,
    limit: Option<usize>,
}

async fn theme_timeline(
    State(store): State<PgStore>,
    Path(theme_id): Path<String>,
    q: Result<Query<TimelineQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let mode = parse_mode(q.mode.as_deref())?;
    let items = store
        .theme_timeline(&theme_id, mode, q.limit.unwrap_or(60))
        .await?;
    Ok(Json(
        serde_json::json!({ "theme_id": theme_id, "items": items }),
    ))
}

#[derive(Deserialize)]
struct AttributionQuery {
    date: Option<NaiveDate>,
    mode: Option<String>,
}

async fn security_attribution(
    State(store): State<PgStore>,
    Path(symbol): Path<String>,
    q: Result<Query<AttributionQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let mode = parse_mode(q.mode.as_deref())?;
    let view = store.security_attribution(&symbol, q.date, mode).await?;
    Ok(Json(serde_json::to_value(view).unwrap()))
}

async fn event_detail(
    State(store): State<PgStore>,
    Path(event_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(store.event_detail(&event_id).await?))
}

#[derive(Deserialize)]
struct HypothesesQuery {
    status: Option<String>,
    target_kind: Option<String>,
    target_id: Option<String>,
}

async fn list_hypotheses(
    State(store): State<PgStore>,
    q: Result<Query<HypothesesQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let status = q
        .status
        .as_deref()
        .map(HypothesisStatus::parse)
        .transpose()
        .map_err(|e| ApiError(e.into()))?;
    let kind = q
        .target_kind
        .as_deref()
        .map(TargetKind::parse)
        .transpose()
        .map_err(|e| ApiError(e.into()))?;
    let items = store
        .list_hypotheses(status, kind, q.target_id.as_deref())
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn create_hypothesis(
    State(store): State<PgStore>,
    body: Result<Json<CreateHypothesisRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    let hyp = store.create_hypothesis(&req).await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(hyp).unwrap()),
    ))
}

async fn update_hypothesis(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    body: Result<Json<UpdateHypothesisRequest>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = path_uuid(id)?;
    let Json(req) = body.map_err(json_rejection)?;
    let hyp = store.update_hypothesis(id, &req).await?;
    Ok(Json(serde_json::to_value(hyp).unwrap()))
}

#[derive(Deserialize)]
struct LimitQuery {
    limit: Option<usize>,
}

async fn list_hypothesis_evaluations(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    q: Result<Query<LimitQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = path_uuid(id)?;
    let q = query_ok(q)?;
    let items = store
        .list_hypothesis_evaluations(id, q.limit.unwrap_or(50))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

#[derive(Deserialize)]
struct EvalRequest {
    snapshot_id: Uuid,
}

async fn evaluate_hypotheses(
    State(store): State<PgStore>,
    body: Result<Json<EvalRequest>, JsonRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    let (evaluations, changes) = store
        .evaluate_hypotheses_for_snapshot(req.snapshot_id)
        .await?;
    Ok(Json(serde_json::json!({
        "evaluations": evaluations,
        "changes": changes,
    })))
}

#[derive(Deserialize)]
struct ChangesQuery {
    date: Option<NaiveDate>,
    severity: Option<String>,
    limit: Option<usize>,
}

async fn list_changes(
    State(store): State<PgStore>,
    q: Result<Query<ChangesQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let severity = q
        .severity
        .as_deref()
        .map(Severity::parse)
        .transpose()
        .map_err(|e| ApiError(e.into()))?;
    let items = store
        .list_changes(q.date, severity, q.limit.unwrap_or(100))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn list_shadow(
    State(store): State<PgStore>,
    q: Result<Query<LimitQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let items = store
        .list_shadow_observations(q.limit.unwrap_or(50))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

#[derive(Deserialize)]
struct VerifyShadowRequest {
    snapshot_id: Uuid,
    replay_snapshot_id: Option<Uuid>,
    #[serde(default)]
    notes: String,
}

async fn verify_shadow(
    State(store): State<PgStore>,
    body: Result<Json<VerifyShadowRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    let obs = store
        .verify_replay_parity(req.snapshot_id, req.replay_snapshot_id, &req.notes)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(obs).unwrap()),
    ))
}

async fn list_experiments(
    State(store): State<PgStore>,
    q: Result<Query<LimitQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let items = store
        .list_research_experiments(q.limit.unwrap_or(50))
        .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn run_experiment(
    State(store): State<PgStore>,
    body: Result<Json<ExperimentRunRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    let exp = store.run_research_experiment(&req).await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(exp).unwrap()),
    ))
}

async fn get_experiment(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = path_uuid(id)?;
    let exp = store.get_research_experiment(id).await?;
    Ok(Json(serde_json::to_value(exp).unwrap()))
}

async fn experiment_report(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<impl IntoResponse, ApiError> {
    let id = path_uuid(id)?;
    let exp = store.get_research_experiment(id).await?;
    let md = render_markdown_report(&exp);
    Ok(([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], md))
}

async fn list_simulations(
    State(store): State<PgStore>,
    q: Result<Query<LimitQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let items = store.list_simulations(q.limit.unwrap_or(50)).await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn create_simulation(
    State(store): State<PgStore>,
    body: Result<Json<SimulationRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let Json(req) = body.map_err(json_rejection)?;
    let sim = store.run_simulation(&req).await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(sim).unwrap()),
    ))
}

async fn get_simulation(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let id = path_uuid(id)?;
    let sim = store.get_simulation(id).await?;
    Ok(Json(serde_json::to_value(sim).unwrap()))
}

#[derive(Deserialize)]
struct StudyKeyQuery {
    study_key: Option<String>,
}

async fn list_event_studies(
    State(store): State<PgStore>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let items = store.list_event_studies().await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn event_study_overview(
    State(store): State<PgStore>,
    q: Result<Query<StudyKeyQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let overview = store
        .get_event_study_overview(q.study_key.as_deref())
        .await?;
    Ok(Json(serde_json::to_value(overview).unwrap()))
}

async fn event_study_cases(
    State(store): State<PgStore>,
    q: Result<Query<EventStudyCaseQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let page = store.query_event_study_cases(&q).await?;
    Ok(Json(serde_json::to_value(page).unwrap()))
}

async fn event_study_case_detail(
    State(store): State<PgStore>,
    case_key: Result<Path<String>, PathRejection>,
    q: Result<Query<StudyKeyQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Path(case_key) = case_key
        .map_err(|_| ApiError(DomainError::invalid("case_key", "invalid case_key").into()))?;
    let q = query_ok(q)?;
    let detail = store
        .get_event_study_case_detail(q.study_key.as_deref(), &case_key)
        .await?;
    Ok(Json(serde_json::to_value(detail).unwrap()))
}

async fn list_sector_studies(
    State(store): State<PgStore>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let items = store.list_sector_studies().await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn sector_study_overview(
    State(store): State<PgStore>,
    q: Result<Query<StudyKeyQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let ov = store
        .get_sector_study_overview(q.study_key.as_deref())
        .await?;
    Ok(Json(serde_json::to_value(ov).unwrap()))
}

async fn sector_study_events(
    State(store): State<PgStore>,
    q: Result<Query<SectorEventQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let q = query_ok(q)?;
    let page = store.query_sector_study_events(&q).await?;
    Ok(Json(serde_json::to_value(page).unwrap()))
}

async fn sector_study_event_detail(
    State(store): State<PgStore>,
    event_key: Result<Path<String>, PathRejection>,
    q: Result<Query<StudyKeyQuery>, QueryRejection>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Path(event_key) = event_key
        .map_err(|_| ApiError(DomainError::invalid("event_key", "invalid event_key").into()))?;
    let q = query_ok(q)?;
    let detail = store
        .get_sector_study_event_detail(q.study_key.as_deref(), &event_key)
        .await?;
    Ok(Json(serde_json::to_value(detail).unwrap()))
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
        .route("/api/v2/dates", get(list_dates))
        .route("/api/v2/market/snapshot", get(market_snapshot))
        .route("/api/v2/snapshots/publish", post(publish_snapshot))
        .route("/api/v2/themes", get(list_themes))
        .route("/api/v2/themes/{theme_id}/timeline", get(theme_timeline))
        .route(
            "/api/v2/securities/{symbol}/attribution",
            get(security_attribution),
        )
        .route("/api/v2/events/{event_id}", get(event_detail))
        .route(
            "/api/v2/hypotheses",
            get(list_hypotheses).post(create_hypothesis),
        )
        .route("/api/v2/hypotheses/{id}", patch(update_hypothesis))
        .route(
            "/api/v2/hypotheses/{id}/evaluations",
            get(list_hypothesis_evaluations),
        )
        .route("/api/v2/hypotheses/evaluate", post(evaluate_hypotheses))
        .route("/api/v2/changes", get(list_changes))
        .route("/api/v2/shadow", get(list_shadow))
        .route("/api/v2/shadow/verify", post(verify_shadow))
        .route(
            "/api/v2/experiments",
            get(list_experiments).post(run_experiment),
        )
        .route("/api/v2/experiments/{id}", get(get_experiment))
        .route("/api/v2/experiments/{id}/report", get(experiment_report))
        .route(
            "/api/v2/simulations",
            get(list_simulations).post(create_simulation),
        )
        .route("/api/v2/simulations/{id}", get(get_simulation))
        .route("/api/v2/event-study/list", get(list_event_studies))
        .route("/api/v2/event-study/overview", get(event_study_overview))
        .route("/api/v2/event-study/cases", get(event_study_cases))
        .route(
            "/api/v2/event-study/cases/{case_key}",
            get(event_study_case_detail),
        )
        .route("/api/v2/sector-study/list", get(list_sector_studies))
        .route("/api/v2/sector-study/overview", get(sector_study_overview))
        .route("/api/v2/sector-study/events", get(sector_study_events))
        .route(
            "/api/v2/sector-study/events/{event_key}",
            get(sector_study_event_detail),
        )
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
