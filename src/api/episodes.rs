use super::error::ApiError;
use crate::{
    application::{
        episode_queries::*,
        episode_runs::{EpisodeRepository, EpisodeRun, read_episode},
        error::AppError,
        m1_worker::M1JobRepository,
    },
    domain::{
        episode_contract::EpisodeRules, episode_request::EpisodeRunRequest, error::DomainError,
        m1_job::M1Job,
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
pub struct EpisodeJobView {
    pub job_id: Uuid,
    pub state: String,
    pub completed_units: usize,
    pub total_units: usize,
    pub last_error: Option<String>,
    pub run_id: Option<Uuid>,
}
impl From<M1Job> for EpisodeJobView {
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
pub struct EpisodeRulesView {
    rules: EpisodeRules,
    rule_hash: String,
    build_fingerprint: &'static str,
}
pub async fn rules() -> Result<Json<EpisodeRulesView>, ApiError> {
    let rules = EpisodeRules::baseline();
    let rule_hash = rules.content_hash().map_err(AppError::from)?;
    Ok(Json(EpisodeRulesView {
        rules,
        rule_hash,
        build_fingerprint: crate::BUILD_FINGERPRINT,
    }))
}
fn path(path: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, ApiError> {
    Ok(path
        .map_err(|_| ApiError(DomainError::invalid("id", "invalid episode ID").into()))?
        .0)
}
fn query<T>(value: Result<Query<T>, QueryRejection>) -> Result<T, ApiError> {
    Ok(value
        .map_err(|_| {
            ApiError(DomainError::invalid("query", "explicit valid episode query required").into())
        })?
        .0)
}
pub async fn create(
    State(store): State<PgStore>,
    body: Result<Json<EpisodeRunRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<EpisodeJobView>), ApiError> {
    let Json(request) = body.map_err(|_| {
        ApiError(DomainError::invalid("body", "invalid episode request JSON").into())
    })?;
    Ok((
        StatusCode::ACCEPTED,
        Json(store.create_episode_job(&request).await?.into()),
    ))
}
pub async fn status(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<EpisodeJobView>, ApiError> {
    let job = store.m1_job(path(id)?).await?;
    if job.kind != "theme_episodes" {
        return Err(AppError::NotFound.into());
    }
    Ok(Json(job.into()))
}
pub async fn cancel(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<EpisodeJobView>, ApiError> {
    let id = path(id)?;
    if store.m1_job(id).await?.kind != "theme_episodes" {
        return Err(AppError::NotFound.into());
    }
    Ok(Json(store.cancel_m1(id).await?.into()))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeReadQuery {
    as_of: DateTime<Utc>,
}
pub async fn result(
    State(store): State<PgStore>,
    id: Result<Path<Uuid>, PathRejection>,
    q: Result<Query<EpisodeReadQuery>, QueryRejection>,
) -> Result<Json<EpisodeRun>, ApiError> {
    Ok(Json(
        read_episode(&store, path(id)?, query(q)?.as_of).await?,
    ))
}
fn limit() -> usize {
    20
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeHttpPage {
    as_of: DateTime<Utc>,
    #[serde(default = "limit")]
    limit: usize,
    after: Option<String>,
}
macro_rules! page {
    ($name:ident,$collection:ident) => {
        pub async fn $name(
            State(store): State<PgStore>,
            id: Result<Path<Uuid>, PathRejection>,
            q: Result<Query<EpisodeHttpPage>, QueryRejection>,
        ) -> Result<Json<EpisodePage>, ApiError> {
            let q = query(q)?;
            Ok(Json(
                store
                    .episode_page(&EpisodePageRequest {
                        run_id: path(id)?,
                        as_of: q.as_of,
                        collection: EpisodeCollection::$collection,
                        limit: q.limit,
                        after: q.after,
                    })
                    .await?,
            ))
        }
    };
}
page!(snapshots, Snapshots);
page!(relations, Relations);
page!(absences, Absences);
page!(timeline, Timeline);
