use super::error::ApiError;
use crate::{
    application::{
        error::AppError,
        m1_worker::M1JobRepository,
        outcome_queries::{OutcomePage, OutcomePageRequest, OutcomeQueryRepository},
        outcome_runs::{
            OutcomeDetail, OutcomeRepository, OutcomeRun, read_outcome, read_outcome_detail,
        },
    },
    domain::{
        error::DomainError, m1_job::M1Job, outcome_request::OutcomeRunRequest,
        outcome_rules::OutcomeRules,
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
pub struct OutcomeJobView {
    pub job_id: Uuid,
    pub state: String,
    pub completed_units: usize,
    pub total_units: usize,
    pub last_error: Option<String>,
    pub run_id: Option<Uuid>,
    pub evaluation_as_of: Option<DateTime<Utc>>,
}
async fn job_view(store: &PgStore, job: M1Job) -> Result<OutcomeJobView, ApiError> {
    let evaluation_as_of = if job.state == "succeeded" {
        let run = store.outcome_run(job.id).await?;
        if !run.sealed || run.content_hash.is_none() {
            return Err(ApiError(
                DomainError::new("not_ready", "outcome_run", "outcome output is not sealed").into(),
            ));
        }
        Some(run.evaluation_as_of)
    } else {
        None
    };
    Ok(OutcomeJobView {
        job_id: job.id,
        run_id: (job.state == "succeeded").then_some(job.id),
        evaluation_as_of,
        state: job.state,
        completed_units: job.checkpoint,
        total_units: job.total_units,
        last_error: job.last_error,
    })
}

#[derive(Serialize)]
pub struct OutcomeRulesView {
    rules: OutcomeRules,
    rule_hash: String,
    build_fingerprint: &'static str,
}
pub async fn rules() -> Result<Json<OutcomeRulesView>, ApiError> {
    let rules = OutcomeRules::baseline();
    let rule_hash = rules.content_hash().map_err(AppError::from)?;
    Ok(Json(OutcomeRulesView {
        rules,
        rule_hash,
        build_fingerprint: crate::BUILD_FINGERPRINT,
    }))
}

fn path(path: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, ApiError> {
    Ok(path
        .map_err(|_| ApiError(DomainError::invalid("id", "invalid outcome ID").into()))?
        .0)
}
fn query<T>(value: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    Ok(value
        .map_err(|_| {
            ApiError(DomainError::invalid("query", "explicit valid outcome query required").into())
        })?
        .0)
}

pub async fn create(
    State(store): State<PgStore>,
    body: Result<Json<OutcomeRunRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<OutcomeJobView>), ApiError> {
    let Json(request) = body.map_err(|_| {
        ApiError(DomainError::invalid("body", "invalid outcome request JSON").into())
    })?;
    let job = store.create_outcome_job(&request).await?;
    Ok((StatusCode::ACCEPTED, Json(job_view(&store, job).await?)))
}

pub async fn status(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<OutcomeJobView>, ApiError> {
    let job = store.m1_job(path(id)?).await?;
    if job.kind != "theme_outcomes" {
        return Err(AppError::NotFound.into());
    }
    Ok(Json(job_view(&store, job).await?))
}

pub async fn cancel(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<OutcomeJobView>, ApiError> {
    let id = path(id)?;
    if store.m1_job(id).await?.kind != "theme_outcomes" {
        return Err(AppError::NotFound.into());
    }
    let job = store.cancel_m1(id).await?;
    Ok(Json(job_view(&store, job).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeReadQuery {
    as_of: DateTime<Utc>,
}
pub async fn result(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    q: Result<Query<OutcomeReadQuery>, QueryRejection>,
) -> Result<Json<OutcomeRun>, ApiError> {
    Ok(Json(
        read_outcome(&store, path(id)?, query(q)?.as_of).await?,
    ))
}

pub async fn detail(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    q: Result<Query<OutcomeReadQuery>, QueryRejection>,
) -> Result<Json<OutcomeDetail>, ApiError> {
    Ok(Json(
        read_outcome_detail(&store, path(id)?, query(q)?.as_of).await?,
    ))
}

fn limit() -> usize {
    4
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeHttpPage {
    as_of: DateTime<Utc>,
    #[serde(default = "limit")]
    limit: usize,
    after: Option<String>,
}
pub async fn windows(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    q: Result<Query<OutcomeHttpPage>, QueryRejection>,
) -> Result<Json<OutcomePage>, ApiError> {
    let q = query(q)?;
    Ok(Json(
        store
            .outcome_page(&OutcomePageRequest {
                run_id: path(id)?,
                as_of: q.as_of,
                limit: q.limit,
                after: q.after,
            })
            .await?,
    ))
}
