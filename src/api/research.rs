//! Research transport over the existing durable preparation and fixed query ports.
use super::error::ApiError;
use crate::{
    application::{
        error::AppError,
        m1_worker::M1JobRepository,
        research_pages::{
            ResearchExclusionPage, ResearchPageRepository, ResearchPageRequest, ResearchSamplePage,
        },
        research_queries::{
            ResearchQueryRepository, ResearchReadContext, ResearchView, ResearchViewRequest,
            ResearchVisibleResult,
        },
        research_runs::ResearchRepository,
    },
    domain::{
        error::DomainError, m1_job::M1Job, research_request::ResearchRunRequest,
        research_rules::ResearchRules, state_inputs::conflict,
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
pub struct ResearchRulesView {
    rules: ResearchRules,
    rule_hash: String,
    build_fingerprint: &'static str,
}
pub async fn rules() -> Result<Json<ResearchRulesView>, ApiError> {
    let rules = ResearchRules::baseline();
    let rule_hash = rules.content_hash().map_err(AppError::from)?;
    Ok(Json(ResearchRulesView {
        rules,
        rule_hash,
        build_fingerprint: crate::BUILD_FINGERPRINT,
    }))
}

#[derive(Serialize)]
pub struct ResearchJobView {
    job_id: Uuid,
    state: String,
    completed_units: usize,
    total_units: usize,
    last_error: Option<String>,
    run_id: Option<Uuid>,
}
fn job_view(job: M1Job) -> Result<ResearchJobView, ApiError> {
    if job.kind != "research_experiment" {
        return Err(AppError::NotFound.into());
    }
    Ok(ResearchJobView {
        job_id: job.id,
        run_id: (job.state == "succeeded").then_some(job.id),
        state: job.state,
        completed_units: job.checkpoint,
        total_units: job.total_units,
        last_error: job.last_error,
    })
}
fn path(value: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, ApiError> {
    Ok(value
        .map_err(|_| ApiError(DomainError::invalid("id", "invalid experiment ID").into()))?
        .0)
}
fn body<T>(value: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    Ok(value
        .map_err(|error| {
            let error = if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
                DomainError::new("payload_too_large", "body", "research body limit exceeded")
            } else {
                DomainError::invalid("body", "invalid research request JSON")
            };
            ApiError(error.into())
        })?
        .0)
}
fn matching_job(id: Uuid, context: &ResearchReadContext) -> Result<(), ApiError> {
    if id != context.job_id {
        return Err(ApiError(conflict("research_job_id").into()));
    }
    Ok(())
}

pub async fn create(
    State(store): State<PgStore>,
    value: Result<Json<ResearchRunRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<ResearchJobView>), ApiError> {
    Ok((
        StatusCode::ACCEPTED,
        Json(job_view(store.create_research_job(&body(value)?).await?)?),
    ))
}
pub async fn status(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<ResearchJobView>, ApiError> {
    Ok(Json(job_view(store.m1_job(path(id)?).await?)?))
}
pub async fn cancel(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<ResearchJobView>, ApiError> {
    let id = path(id)?;
    job_view(store.m1_job(id).await?)?;
    Ok(Json(job_view(store.cancel_m1(id).await?)?))
}

fn include_result() -> bool {
    true
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchReadQuery {
    read_as_of: DateTime<Utc>,
    through_batches: Option<usize>,
    #[serde(default = "include_result")]
    include_result: bool,
}
pub async fn view(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<ResearchReadQuery>, QueryRejection>,
) -> Result<Json<ResearchView>, ApiError> {
    let Query(query) = query.map_err(|_| {
        ApiError(DomainError::invalid("query", "explicit research read parameters required").into())
    })?;
    let request = ResearchViewRequest {
        job_id: path(id)?,
        read_as_of: query.read_as_of,
        through_batches: query.through_batches,
        include_result: query.include_result,
    };
    Ok(Json(store.research_view(&request).await?))
}
pub async fn result(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<ResearchReadContext>, JsonRejection>,
) -> Result<Json<ResearchVisibleResult>, ApiError> {
    let context = body(value)?;
    matching_job(path(id)?, &context)?;
    Ok(Json(
        store
            .research_fixed_view(&context)
            .await?
            .result
            .ok_or(AppError::NotFound)?,
    ))
}
pub async fn pages(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<ResearchPageRequest>, JsonRejection>,
) -> Result<Json<ResearchSamplePage>, ApiError> {
    let request = body(value)?;
    matching_job(path(id)?, &request.context)?;
    Ok(Json(store.research_sample_page(&request).await?))
}
pub async fn exclusions(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    value: Result<Json<ResearchPageRequest>, JsonRejection>,
) -> Result<Json<ResearchExclusionPage>, ApiError> {
    let request = body(value)?;
    matching_job(path(id)?, &request.context)?;
    Ok(Json(store.research_exclusion_page(&request).await?))
}
