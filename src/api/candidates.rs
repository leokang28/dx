use super::error::ApiError;
use crate::{
    application::{daily_report::ReportRepository, m1_worker::M1JobRepository, report_queries::*},
    domain::{daily_report::*, error::DomainError, m1_job::M1Job},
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
pub struct CandidateJobView {
    pub job_id: Uuid,
    pub state: String,
    pub completed_units: usize,
    pub total_units: usize,
    pub attempt_count: i32,
    pub last_error: Option<String>,
    pub report_id: Option<Uuid>,
    pub input_manifest_id: Uuid,
}
impl From<M1Job> for CandidateJobView {
    fn from(j: M1Job) -> Self {
        Self {
            job_id: j.id,
            report_id: (j.state == "succeeded").then_some(j.id),
            state: j.state,
            completed_units: j.checkpoint,
            total_units: j.total_units,
            attempt_count: j.attempt_count,
            last_error: j.last_error,
            input_manifest_id: j.manifest_id,
        }
    }
}
fn path_id(path: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, ApiError> {
    Ok(path
        .map_err(|_| ApiError(DomainError::invalid("id", "invalid ID").into()))?
        .0)
}
fn query_value<T>(q: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    Ok(q.map_err(|_| {
        ApiError(DomainError::invalid("query", "explicit valid historical context required").into())
    })?
    .0)
}
pub async fn create(
    State(store): State<PgStore>,
    body: Result<Json<DailyReportRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<CandidateJobView>), ApiError> {
    let Json(request) =
        body.map_err(|_| ApiError(DomainError::invalid("body", "invalid request JSON").into()))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(store.create_report_job(&request).await?.into()),
    ))
}
pub async fn status(
    State(store): State<PgStore>,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<CandidateJobView>, ApiError> {
    let job = store.m1_job(path_id(path)?).await?;
    if job.kind != "candidate_report" {
        return Err(crate::application::error::AppError::NotFound.into());
    }
    Ok(Json(job.into()))
}
pub async fn cancel(
    State(store): State<PgStore>,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<CandidateJobView>, ApiError> {
    let id = path_id(path)?;
    if store.m1_job(id).await?.kind != "candidate_report" {
        return Err(crate::application::error::AppError::NotFound.into());
    }
    Ok(Json(store.cancel_m1(id).await?.into()))
}
pub async fn report(
    State(store): State<PgStore>,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<ReportReadContext>, QueryRejection>,
) -> Result<Json<CandidateReport>, ApiError> {
    let context = query_value(query)?;
    let r = store.sealed_report(path_id(path)?).await?;
    context
        .validate_report(&r)
        .map_err(|e| ApiError(e.into()))?;
    Ok(Json(r))
}
macro_rules! page_handler {
    ($name:ident,$collection:ident) => {
        pub async fn $name(
            State(store): State<PgStore>,
            path: Result<Path<Uuid>, PathRejection>,
            query: Result<Query<ReportPageQuery>, QueryRejection>,
        ) -> Result<Json<ReportPage>, ApiError> {
            Ok(Json(
                store
                    .report_page(
                        path_id(path)?,
                        ReportCollection::$collection,
                        query_value(query)?,
                    )
                    .await?,
            ))
        }
    };
}
page_handler!(news, News);
page_handler!(securities, Securities);
page_handler!(groups, Groups);
page_handler!(edges, Edges);
pub async fn evidence(
    State(store): State<PgStore>,
    path: Result<Path<(Uuid, u32)>, PathRejection>,
    query: Result<Query<ReportPageQuery>, QueryRejection>,
) -> Result<Json<ReportPage>, ApiError> {
    let Path((id, ordinal)) = path
        .map_err(|_| ApiError(DomainError::invalid("id", "invalid report/candidate ID").into()))?;
    Ok(Json(
        store
            .report_page(
                id,
                ReportCollection::Evidence { ordinal },
                query_value(query)?,
            )
            .await?,
    ))
}
