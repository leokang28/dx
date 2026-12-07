//! Comparison task transport; durable preparation and execution remain in their ports.
use super::error::ApiError;
use crate::{
    application::{
        comparison_request::ComparisonRequest, comparison_runs::ComparisonRepository,
        error::AppError, m1_worker::M1JobRepository,
    },
    domain::{comparison_rules::ComparisonRules, error::DomainError, m1_job::M1Job},
    infrastructure::facts::PgStore,
};
use axum::{
    Json,
    extract::{
        Path, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::StatusCode,
};
use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize)]
pub struct ComparisonRulesView {
    rules: ComparisonRules,
    rule_hash: String,
    build_fingerprint: &'static str,
}
pub async fn rules() -> Result<Json<ComparisonRulesView>, ApiError> {
    let rules = ComparisonRules::baseline();
    let rule_hash = rules.content_hash().map_err(AppError::from)?;
    Ok(Json(ComparisonRulesView {
        rules,
        rule_hash,
        build_fingerprint: crate::BUILD_FINGERPRINT,
    }))
}

/// Engineering progress only; this does not assert a fitted or validated model.
#[derive(Serialize)]
pub struct ComparisonJobView {
    job_id: Uuid,
    state: String,
    completed_units: usize,
    total_units: usize,
    last_error: Option<String>,
    run_id: Option<Uuid>,
}
fn job_view(job: M1Job) -> Result<ComparisonJobView, ApiError> {
    if job.kind != "research_comparison" {
        return Err(AppError::NotFound.into());
    }
    Ok(ComparisonJobView {
        job_id: job.id,
        run_id: (job.state == "succeeded").then_some(job.id),
        state: job.state,
        completed_units: job.checkpoint,
        total_units: job.total_units,
        last_error: job.last_error,
    })
}
pub(super) fn path(value: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, ApiError> {
    Ok(value
        .map_err(|_| ApiError(DomainError::invalid("id", "invalid comparison ID").into()))?
        .0)
}
pub(super) fn body<T>(value: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    Ok(value
        .map_err(|error| {
            let error = if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
                DomainError::new(
                    "payload_too_large",
                    "body",
                    "comparison body limit exceeded",
                )
            } else {
                DomainError::invalid("body", "invalid comparison request JSON")
            };
            ApiError(error.into())
        })?
        .0)
}
pub async fn create(
    State(store): State<PgStore>,
    value: Result<Json<ComparisonRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<ComparisonJobView>), ApiError> {
    let request = body(value)?;
    let job = Box::pin(store.create_comparison_job(&request)).await?;
    Ok((StatusCode::ACCEPTED, Json(job_view(job)?)))
}
pub async fn status(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<ComparisonJobView>, ApiError> {
    Ok(Json(job_view(store.m1_job(path(id)?).await?)?))
}
pub async fn cancel(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<ComparisonJobView>, ApiError> {
    let id = path(id)?;
    job_view(store.m1_job(id).await?)?;
    Ok(Json(job_view(store.cancel_m1(id).await?)?))
}
