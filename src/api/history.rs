use super::error::ApiError;
use crate::{
    application::{
        error::AppError,
        history_queries::{
            HistoryDayDetail, HistoryPage, HistoryPageRequest, HistoryQueryRepository,
            HistoryReadContext, HistoryRuleHashes, HistoryView, HistoryViewRequest,
        },
        history_runs::{HistoryProgress, HistoryRepository},
        m1_worker::M1JobRepository,
        queries::{QueryRepository, SnapshotPage, SnapshotsQuery},
    },
    domain::{
        episode_contract::EpisodeRules, error::DomainError, history_request::HistoryRunRequest,
        history_rules::HistoryRules, history_work::HistoryPhase, outcome_rules::OutcomeRules,
        state_rules::StateRules,
    },
    infrastructure::facts::PgStore,
};
use axum::{
    Json,
    extract::{
        Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
pub async fn quality(
    State(store): State<PgStore>,
    query: Result<Query<crate::application::queries::QualityQuery>, QueryRejection>,
) -> Result<Json<crate::application::queries::QualityView>, ApiError> {
    let Query(query) = query.map_err(|_| {
        ApiError(
            DomainError::invalid("query", "run_id, as_of and data_version are required").into(),
        )
    })?;
    Ok(Json(store.quality(query).await?))
}
pub async fn snapshots(
    State(store): State<PgStore>,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<SnapshotsQuery>, QueryRejection>,
) -> Result<Json<SnapshotPage>, ApiError> {
    let Path(id) =
        path.map_err(|_| ApiError(DomainError::invalid("id", "invalid job ID").into()))?;
    let Query(query) = query.map_err(|_| {
        ApiError(
            DomainError::invalid("query", "explicit valid historical parameters required").into(),
        )
    })?;
    Ok(Json(store.snapshots(id, query).await?))
}

#[derive(Serialize)]
pub struct HistoryRulesView {
    history: HistoryRules,
    episode: EpisodeRules,
    state: StateRules,
    outcome: OutcomeRules,
    rule_hashes: HistoryRuleHashes,
    build_fingerprint: &'static str,
}

pub async fn rules() -> Result<Json<HistoryRulesView>, ApiError> {
    let history = HistoryRules::baseline();
    let episode = EpisodeRules::baseline();
    let state = StateRules::history_compatible();
    let outcome = OutcomeRules::baseline();
    let rule_hashes = HistoryRuleHashes {
        history: history.content_hash().map_err(AppError::from)?,
        episode: episode.content_hash().map_err(AppError::from)?,
        state: state.content_hash().map_err(AppError::from)?,
        outcome: outcome.content_hash().map_err(AppError::from)?,
    };
    Ok(Json(HistoryRulesView {
        history,
        episode,
        state,
        outcome,
        rule_hashes,
        build_fingerprint: crate::BUILD_FINGERPRINT,
    }))
}

#[derive(Serialize)]
pub struct HistoryJobView {
    pub job_id: Uuid,
    pub state: String,
    pub completed_days: usize,
    pub total_days: usize,
    pub micro_steps: usize,
    pub current_phase: HistoryPhase,
    pub current_day: usize,
    pub waiting_child_id: Option<Uuid>,
    pub registered_work: usize,
    pub completed_work: usize,
    pub last_error: Option<String>,
    pub run_id: Option<Uuid>,
}

fn job_view(progress: HistoryProgress) -> Result<HistoryJobView, ApiError> {
    if progress.job.kind != "theme_history" {
        return Err(AppError::NotFound.into());
    }
    Ok(HistoryJobView {
        job_id: progress.job.id,
        run_id: (progress.job.state == "succeeded").then_some(progress.job.id),
        state: progress.job.state,
        completed_days: progress.job.checkpoint,
        total_days: progress.job.total_units,
        micro_steps: progress.cursor.micro_steps,
        current_phase: progress.cursor.phase,
        current_day: progress.cursor.day_index,
        waiting_child_id: progress.waiting_child_id,
        registered_work: progress.registered_work,
        completed_work: progress.completed_work,
        last_error: progress.job.last_error,
    })
}

fn path(value: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, ApiError> {
    Ok(value
        .map_err(|_| ApiError(DomainError::invalid("id", "invalid history ID").into()))?
        .0)
}

fn query<T>(value: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    Ok(value
        .map_err(|_| {
            ApiError(DomainError::invalid("query", "explicit valid history query required").into())
        })?
        .0)
}

fn body<T>(value: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    Ok(value
        .map_err(|_| ApiError(DomainError::invalid("body", "invalid history request JSON").into()))?
        .0)
}

fn matching_parent(id: Uuid, context: &HistoryReadContext) -> Result<(), ApiError> {
    if id != context.parent_id {
        return Err(ApiError(
            DomainError::new(
                "context_conflict",
                "history_parent_id",
                "history path and fixed context must identify the same parent",
            )
            .into(),
        ));
    }
    Ok(())
}

pub async fn create(
    State(store): State<PgStore>,
    value: Result<Json<HistoryRunRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<HistoryJobView>), ApiError> {
    let job = store.create_history_job(&body(value)?).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(job_view(store.history_progress(job.id).await?)?),
    ))
}

pub async fn status(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<HistoryJobView>, ApiError> {
    Ok(Json(job_view(store.history_progress(path(id)?).await?)?))
}

pub async fn cancel(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<HistoryJobView>, ApiError> {
    let id = path(id)?;
    if store.m1_job(id).await?.kind != "theme_history" {
        return Err(AppError::NotFound.into());
    }
    store.cancel_m1(id).await?;
    Ok(Json(job_view(store.history_progress(id).await?)?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryReadQuery {
    as_of: DateTime<Utc>,
    through_day: Option<usize>,
}

pub async fn result(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    q: Result<Query<HistoryReadQuery>, QueryRejection>,
) -> Result<Json<HistoryView>, ApiError> {
    let q = query(q)?;
    let request = HistoryViewRequest {
        parent_id: path(id)?,
        through_day: q.through_day,
        as_of: q.as_of,
    };
    request.validate()?;
    Ok(Json(store.history_view(&request).await?))
}

pub async fn pages(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<HistoryPageRequest>, JsonRejection>,
) -> Result<Json<HistoryPage>, ApiError> {
    let request = body(value)?;
    matching_parent(path(id)?, &request.context)?;
    request.validate()?;
    Ok(Json(store.history_page(&request).await?))
}

pub async fn day(
    State(store): State<PgStore>,
    coordinate: Result<Path<(Uuid, usize)>, PathRejection>,
    value: Result<Json<HistoryReadContext>, JsonRejection>,
) -> Result<Json<HistoryDayDetail>, ApiError> {
    let Path((id, day)) = coordinate.map_err(|_| {
        ApiError(DomainError::invalid("path", "valid history ID and day required").into())
    })?;
    let context = body(value)?;
    matching_parent(id, &context)?;
    context.validate()?;
    if day >= HistoryRules::baseline().maximum_sessions || day > context.through_day {
        return Err(ApiError(
            DomainError::invalid("history_day", "day must be inside the fixed history prefix")
                .into(),
        ));
    }
    Ok(Json(store.history_day_detail(&context, day).await?))
}
