use super::error::ApiError;
use crate::{
    application::{
        error::AppError,
        m1_worker::M1JobRepository,
        state_queries::*,
        state_runs::{StateRepository, StateRun, read_state},
    },
    domain::{
        error::DomainError, m1_job::M1Job, state_request::StateRunRequest, state_rules::StateRules,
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

#[derive(Serialize)]
pub struct StateJobView {
    pub job_id: Uuid,
    pub state: String,
    pub completed_units: usize,
    pub total_units: usize,
    pub last_error: Option<String>,
    pub run_id: Option<Uuid>,
}
impl From<M1Job> for StateJobView {
    fn from(j: M1Job) -> Self {
        Self {
            job_id: j.id,
            run_id: (j.state == "succeeded").then_some(j.id),
            state: j.state,
            completed_units: j.checkpoint,
            total_units: j.total_units,
            last_error: j.last_error,
        }
    }
}
#[derive(Serialize)]
pub struct StateRulesView {
    rules: StateRules,
    rule_hash: String,
    build_fingerprint: &'static str,
}
fn default_version() -> String {
    crate::domain::state_rules::STATE_VERSION.into()
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateRulesQuery {
    #[serde(default = "default_version")]
    version: String,
}
pub async fn rules(
    q: Result<Query<StateRulesQuery>, QueryRejection>,
) -> Result<Json<StateRulesView>, ApiError> {
    let rules = StateRules::registered(&query(q)?.version).map_err(AppError::from)?;
    let rule_hash = rules.content_hash().map_err(AppError::from)?;
    Ok(Json(StateRulesView {
        rules,
        rule_hash,
        build_fingerprint: crate::BUILD_FINGERPRINT,
    }))
}
fn path(path: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, ApiError> {
    Ok(path
        .map_err(|_| ApiError(DomainError::invalid("id", "invalid state ID").into()))?
        .0)
}
fn query<T>(value: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    Ok(value
        .map_err(|_| {
            ApiError(DomainError::invalid("query", "explicit valid state query required").into())
        })?
        .0)
}
pub async fn create(
    State(store): State<PgStore>,
    body: Result<Json<StateRunRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<StateJobView>), ApiError> {
    let Json(request) = body
        .map_err(|_| ApiError(DomainError::invalid("body", "invalid state request JSON").into()))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(store.create_state_job(&request).await?.into()),
    ))
}
pub async fn status(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<StateJobView>, ApiError> {
    let job = store.m1_job(path(id)?).await?;
    if job.kind != "theme_states" {
        return Err(AppError::NotFound.into());
    }
    Ok(Json(job.into()))
}
pub async fn cancel(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<StateJobView>, ApiError> {
    let id = path(id)?;
    if store.m1_job(id).await?.kind != "theme_states" {
        return Err(AppError::NotFound.into());
    }
    Ok(Json(store.cancel_m1(id).await?.into()))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateReadQuery {
    as_of: DateTime<Utc>,
}
pub async fn result(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    q: Result<Query<StateReadQuery>, QueryRejection>,
) -> Result<Json<StateRun>, ApiError> {
    Ok(Json(read_state(&store, path(id)?, query(q)?.as_of).await?))
}
fn limit() -> usize {
    20
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateHttpPage {
    as_of: DateTime<Utc>,
    #[serde(default = "limit")]
    limit: usize,
    after: Option<String>,
}
pub async fn snapshots(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    q: Result<Query<StateHttpPage>, QueryRejection>,
) -> Result<Json<StatePage>, ApiError> {
    let q = query(q)?;
    Ok(Json(
        store
            .state_page(&StatePageRequest {
                run_id: path(id)?,
                as_of: q.as_of,
                limit: q.limit,
                after: q.after,
            })
            .await?,
    ))
}
