use super::error::ApiError;
use crate::{
    application::replay::JobRepository,
    domain::{
        error::DomainError,
        policy::ReadContext,
        replay::{JobRequest, RetryPolicy},
    },
    infrastructure::facts::PgStore,
};
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateJobRequest {
    pub idempotency_key: String,
    pub context: ReadContext,
    pub range_start: DateTime<Utc>,
    pub range_end: DateTime<Utc>,
    #[serde(default)]
    pub retry: RetryPolicy,
    pub expected_build: Option<String>,
    pub output: Option<String>,
    pub granularity: Option<String>,
}
#[derive(Serialize)]
pub struct CreatedJob {
    pub run_id: Uuid,
    pub state: String,
    pub data_version: Uuid,
    pub tick_count: u32,
    pub build_fingerprint: String,
}

pub async fn status(
    State(store): State<PgStore>,
    path: Result<axum::extract::Path<Uuid>, axum::extract::rejection::PathRejection>,
) -> Result<Json<crate::application::queries::JobStatus>, ApiError> {
    use crate::application::queries::QueryRepository;
    let axum::extract::Path(id) =
        path.map_err(|_| ApiError(DomainError::invalid("id", "invalid job ID").into()))?;
    Ok(Json(store.job_status(id).await?))
}
pub async fn create(
    State(store): State<PgStore>,
    body: Result<Json<CreateJobRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<CreatedJob>), ApiError> {
    let Json(request) =
        body.map_err(|_| ApiError(DomainError::invalid("body", "invalid request JSON").into()))?;
    if request
        .output
        .as_deref()
        .is_some_and(|v| v != "input_snapshot")
        || request.granularity.as_deref().is_some_and(|v| v != "daily")
    {
        return Err(ApiError(
            DomainError::new(
                "capability_missing",
                "output",
                "M0 supports daily input snapshots only",
            )
            .into(),
        ));
    }
    let job = store
        .create_job(JobRequest {
            idempotency_key: request.idempotency_key,
            context: request.context,
            range_start: request.range_start,
            range_end: request.range_end,
            retry: request.retry,
            expected_build: request.expected_build,
        })
        .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(CreatedJob {
            run_id: job.id,
            state: job.state,
            data_version: job.frozen.request.context.data_version,
            tick_count: job.tick_count,
            build_fingerprint: job.frozen.build_fingerprint,
        }),
    ))
}
