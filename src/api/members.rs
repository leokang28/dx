use super::error::ApiError;
use crate::{
    application::{
        error::AppError, m1_worker::M1JobRepository, member_queries::*,
        member_runs::MemberRepository,
    },
    domain::{
        daily_report::ReportReadContext, error::DomainError, m1_job::M1Job,
        member_request::MemberRunRequest, member_rules::MemberRules,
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
pub struct MemberJobView {
    pub job_id: Uuid,
    pub state: String,
    pub completed_units: usize,
    pub total_units: usize,
    pub attempt_count: i32,
    pub last_error: Option<String>,
    pub run_id: Option<Uuid>,
    pub input_manifest_id: Uuid,
}
impl From<M1Job> for MemberJobView {
    fn from(j: M1Job) -> Self {
        Self {
            job_id: j.id,
            run_id: (j.state == "succeeded").then_some(j.id),
            state: j.state,
            completed_units: j.checkpoint,
            total_units: j.total_units,
            attempt_count: j.attempt_count,
            last_error: j.last_error,
            input_manifest_id: j.manifest_id,
        }
    }
}
#[derive(Serialize)]
pub struct MemberRulesView {
    pub rules: MemberRules,
    pub rule_hash: String,
    pub numeric_environment: &'static str,
    pub build_fingerprint: &'static str,
}
pub async fn rules() -> Result<Json<MemberRulesView>, ApiError> {
    let rules = MemberRules::baseline();
    let hash = rules.content_hash().map_err(AppError::from)?;
    Ok(Json(MemberRulesView {
        rules,
        rule_hash: hash,
        numeric_environment: env!("DX_NUMERIC_ENV"),
        build_fingerprint: crate::BUILD_FINGERPRINT,
    }))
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
                DomainError::invalid("query", "explicit valid evaluation context required").into(),
            )
        })?
        .0)
}
pub async fn create(
    State(store): State<PgStore>,
    body: Result<Json<MemberRunRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<MemberJobView>), ApiError> {
    let Json(request) =
        body.map_err(|_| ApiError(DomainError::invalid("body", "invalid request JSON").into()))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(store.create_member_job(&request).await?.into()),
    ))
}
pub async fn status(
    State(store): State<PgStore>,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<MemberJobView>, ApiError> {
    let job = store.m1_job(path_id(path)?).await?;
    if job.kind != "theme_members" {
        return Err(AppError::NotFound.into());
    }
    Ok(Json(job.into()))
}
pub async fn cancel(
    State(store): State<PgStore>,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<MemberJobView>, ApiError> {
    let id = path_id(path)?;
    if store.m1_job(id).await?.kind != "theme_members" {
        return Err(AppError::NotFound.into());
    }
    Ok(Json(store.cancel_m1(id).await?.into()))
}
pub async fn result(
    State(store): State<PgStore>,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<ReportReadContext>, QueryRejection>,
) -> Result<Json<MemberResultView>, ApiError> {
    Ok(Json(
        read_member(&store, path_id(path)?, &query_value(query)?).await?,
    ))
}
macro_rules! page {
    ($name:ident,$collection:ident) => {
        pub async fn $name(
            State(store): State<PgStore>,
            path: Result<Path<Uuid>, PathRejection>,
            query: Result<Query<MemberPageQuery>, QueryRejection>,
        ) -> Result<Json<MemberPage>, ApiError> {
            Ok(Json(
                store
                    .member_page(
                        path_id(path)?,
                        MemberCollection::$collection,
                        query_value(query)?,
                    )
                    .await?,
            ))
        }
    };
}
page!(securities, Securities);
page!(pool, Pool);
