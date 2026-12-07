//! Fixed HTTP reads over original publication ports and the shared public projections.
use super::{
    comparison::{body, path},
    error::ApiError,
};
use crate::{
    application::{
        comparison_body_queries::{read_comparison_model, read_comparison_summary},
        comparison_page_queries::ComparisonPageReader,
        comparison_pages::ComparisonPageRequest,
        comparison_queries::{
            ComparisonQueryRepository, ComparisonReadContext, ComparisonViewRequest,
        },
        comparison_read_requests::{ComparisonExclusionReadRequest, ComparisonModelReadRequest},
        comparison_responses::{
            ComparisonResponse, directory_response, exclusion_response, model_response,
            prediction_response, summary_response,
        },
        comparison_samples::size,
        error::{AppError, Result},
    },
    domain::{comparison_rules::ComparisonRules, error::DomainError, state_inputs::conflict},
    infrastructure::facts::PgStore,
};
use axum::{
    Json,
    extract::{
        Path, Query, State,
        rejection::{JsonRejection, PathRejection, QueryRejection},
    },
    http::header,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonReadQuery {
    read_as_of: DateTime<Utc>,
    through_units: Option<usize>,
}
#[derive(Serialize)]
enum Read {
    View(ComparisonViewRequest),
    FixedView(ComparisonReadContext),
    Model(ComparisonModelReadRequest),
    Summary(ComparisonReadContext),
    Page(ComparisonPageRequest),
    Exclusions(ComparisonExclusionReadRequest),
}
impl Read {
    fn validate(&self, id: Uuid) -> Result<()> {
        let job_id = match self {
            Self::View(v) => {
                v.validate()?;
                v.job_id
            }
            Self::FixedView(v) | Self::Summary(v) => {
                v.validate()?;
                v.job_id
            }
            Self::Model(v) => {
                v.validate()?;
                v.context.job_id
            }
            Self::Page(v) => {
                v.validate()?;
                v.context.job_id
            }
            Self::Exclusions(v) => {
                v.validate()?;
                v.context.job_id
            }
        };
        if job_id != id {
            return Err(conflict("comparison_job_id").into());
        }
        Ok(())
    }
}

pub async fn view(
    State(store): State<PgStore>,
    id: std::result::Result<Path<Uuid>, PathRejection>,
    query: std::result::Result<Query<ComparisonReadQuery>, QueryRejection>,
) -> std::result::Result<Response, ApiError> {
    let id = path(id)?;
    let Query(query) = query.map_err(|_| {
        ApiError(
            DomainError::invalid("query", "explicit comparison read parameters required").into(),
        )
    })?;
    read(
        store,
        id,
        Read::View(ComparisonViewRequest {
            job_id: id,
            read_as_of: query.read_as_of,
            through_units: query.through_units,
        }),
    )
    .await
}
pub async fn fixed_view(
    State(store): State<PgStore>,
    id: std::result::Result<Path<Uuid>, PathRejection>,
    value: std::result::Result<Json<ComparisonReadContext>, JsonRejection>,
) -> std::result::Result<Response, ApiError> {
    read(store, path(id)?, Read::FixedView(body(value)?)).await
}
pub async fn model(
    State(store): State<PgStore>,
    id: std::result::Result<Path<Uuid>, PathRejection>,
    value: std::result::Result<Json<ComparisonModelReadRequest>, JsonRejection>,
) -> std::result::Result<Response, ApiError> {
    read(store, path(id)?, Read::Model(body(value)?)).await
}
pub async fn summary(
    State(store): State<PgStore>,
    id: std::result::Result<Path<Uuid>, PathRejection>,
    value: std::result::Result<Json<ComparisonReadContext>, JsonRejection>,
) -> std::result::Result<Response, ApiError> {
    read(store, path(id)?, Read::Summary(body(value)?)).await
}
pub async fn pages(
    State(store): State<PgStore>,
    id: std::result::Result<Path<Uuid>, PathRejection>,
    value: std::result::Result<Json<ComparisonPageRequest>, JsonRejection>,
) -> std::result::Result<Response, ApiError> {
    read(store, path(id)?, Read::Page(body(value)?)).await
}
pub async fn exclusions(
    State(store): State<PgStore>,
    id: std::result::Result<Path<Uuid>, PathRejection>,
    value: std::result::Result<Json<ComparisonExclusionReadRequest>, JsonRejection>,
) -> std::result::Result<Response, ApiError> {
    read(store, path(id)?, Read::Exclusions(body(value)?)).await
}

/// The projection already reserves encoding in the shared workspace. Writing into
/// its exact byte slice prevents a second growing buffer or a partial success body.
fn encoded<T: Serialize>(
    response: &ComparisonResponse<T>,
    check: &dyn Fn() -> Result<()>,
) -> Result<Response> {
    check()?;
    let mut bytes = vec![0; response.encoded_bytes()];
    let mut output = bytes.as_mut_slice();
    serde_json::to_writer(&mut output, response).map_err(|_| {
        DomainError::new(
            "invariant_violation",
            "comparison_response",
            "bounded response encoding failed",
        )
    })?;
    if !output.is_empty() {
        return Err(DomainError::new(
            "invariant_violation",
            "comparison_response",
            "response encoding length mismatch",
        )
        .into());
    }
    check()?;
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes).into_response())
}

async fn read(store: PgStore, id: Uuid, request: Read) -> std::result::Result<Response, ApiError> {
    let timeout = Duration::from_secs(300);
    let deadline = Instant::now() + timeout;
    let check = || {
        if Instant::now() < deadline {
            Ok(())
        } else {
            Err(AppError::WorkTimeout)
        }
    };
    request.validate(id)?;
    let reserved = size(&request, ComparisonRules::baseline().maximum_frozen_bytes)?;
    tokio::time::timeout(
        timeout,
        Box::pin(async {
            check()?;
            match request {
                Read::View(input) => {
                    let source = store.comparison_view(&input).await?;
                    encoded(&directory_response(&source, reserved, &check)?, &check)
                }
                Read::FixedView(input) => {
                    let source = store.comparison_fixed_view(&input).await?;
                    encoded(&directory_response(&source, reserved, &check)?, &check)
                }
                Read::Model(input) => {
                    let source =
                        read_comparison_model(&store, &input.context, input.baseline, &check)
                            .await?;
                    encoded(&model_response(&source, reserved, &check)?, &check)
                }
                Read::Summary(input) => {
                    let source = read_comparison_summary(&store, &input, &check).await?;
                    encoded(&summary_response(&source, reserved, &check)?, &check)
                }
                Read::Page(input) => {
                    let reader = ComparisonPageReader::open(&store, &input.context, &check).await?;
                    let source = reader
                        .prediction_page(input.input_page, reserved, &check)
                        .await?;
                    let held = held(&reader, reserved)?;
                    encoded(
                        &prediction_response(reader.view(), &source, held, &check)?,
                        &check,
                    )
                }
                Read::Exclusions(input) => {
                    let reader = ComparisonPageReader::open(&store, &input.context, &check).await?;
                    let source = reader
                        .exclusions(input.input_page, input.filter, reserved, &check)
                        .await?;
                    let held = held(&reader, reserved)?;
                    encoded(
                        &exclusion_response(reader.view(), &source, held, &check)?,
                        &check,
                    )
                }
            }
        }),
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
    .map_err(ApiError::from)
}
fn held(reader: &ComparisonPageReader<'_, PgStore>, reserved: usize) -> Result<usize> {
    reader
        .retained_bytes()?
        .checked_add(reserved)
        .ok_or_else(|| {
            DomainError::new(
                "capacity_exceeded",
                "comparison_read",
                "shared workspace exceeded",
            )
            .into()
        })
}
