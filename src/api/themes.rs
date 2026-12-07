use super::error::ApiError;
use crate::{
    application::{
        error::AppError, m1_worker::M1JobRepository, theme_queries::*, theme_runs::ThemeRepository,
    },
    domain::{
        daily_report::ReportReadContext, error::DomainError, m1_job::M1Job,
        theme_result::ThemeRunRequest,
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
use serde::Serialize;
use uuid::Uuid;
#[derive(Serialize)]
pub struct ThemeJobView {
    pub job_id: Uuid,
    pub state: String,
    pub completed_units: usize,
    pub total_units: usize,
    pub attempt_count: i32,
    pub last_error: Option<String>,
    pub run_id: Option<Uuid>,
    pub input_manifest_id: Uuid,
}
impl From<M1Job> for ThemeJobView {
    fn from(job: M1Job) -> Self {
        Self {
            job_id: job.id,
            run_id: (job.state == "succeeded").then_some(job.id),
            state: job.state,
            completed_units: job.checkpoint,
            total_units: job.total_units,
            attempt_count: job.attempt_count,
            last_error: job.last_error,
            input_manifest_id: job.manifest_id,
        }
    }
}
fn path_id(path: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, ApiError> {
    Ok(path
        .map_err(|_| ApiError(DomainError::invalid("id", "invalid ID").into()))?
        .0)
}
fn query_value<T>(query: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    Ok(query
        .map_err(|_| {
            ApiError(
                DomainError::invalid("query", "explicit valid historical context required").into(),
            )
        })?
        .0)
}
pub async fn create(
    State(store): State<PgStore>,
    body: Result<Json<ThemeRunRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<ThemeJobView>), ApiError> {
    let Json(request) =
        body.map_err(|_| ApiError(DomainError::invalid("body", "invalid request JSON").into()))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(store.create_theme_job(&request).await?.into()),
    ))
}
pub async fn status(
    State(store): State<PgStore>,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<ThemeJobView>, ApiError> {
    let job = store.m1_job(path_id(path)?).await?;
    if job.kind != "theme_evidence" {
        return Err(AppError::NotFound.into());
    }
    Ok(Json(job.into()))
}
pub async fn cancel(
    State(store): State<PgStore>,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<ThemeJobView>, ApiError> {
    let id = path_id(path)?;
    if store.m1_job(id).await?.kind != "theme_evidence" {
        return Err(AppError::NotFound.into());
    }
    Ok(Json(store.cancel_m1(id).await?.into()))
}
pub async fn result(
    State(store): State<PgStore>,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<ReportReadContext>, QueryRejection>,
) -> Result<Json<ThemeResultView>, ApiError> {
    Ok(Json(
        read_theme(&store, path_id(path)?, &query_value(query)?).await?,
    ))
}
macro_rules! page {
    ($name:ident,$collection:ident) => {
        pub async fn $name(
            State(store): State<PgStore>,
            path: Result<Path<Uuid>, PathRejection>,
            query: Result<Query<ThemePageQuery>, QueryRejection>,
        ) -> Result<Json<ThemePage>, ApiError> {
            Ok(Json(
                store
                    .theme_page(
                        path_id(path)?,
                        ThemeCollection::$collection,
                        query_value(query)?,
                    )
                    .await?,
            ))
        }
    };
}
page!(observations, Observations);
page!(links, Links);
