//! Fixed publication reads. No source reload, task claim or progress mutation.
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
            directory_response, exclusion_response, model_response, prediction_response,
            summary_response,
        },
        error::{AppError, Result},
    },
    domain::error::DomainError,
    infrastructure::facts::PgStore,
};
use serde::Serialize;
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tokio::sync::watch;

#[derive(Debug, Serialize)]
pub enum ComparisonRead {
    View(ComparisonViewRequest),
    FixedView(ComparisonReadContext),
    Model(ComparisonModelReadRequest),
    Summary(ComparisonReadContext),
    Prediction(ComparisonPageRequest),
    Exclusions(ComparisonExclusionReadRequest),
}
#[derive(Clone, Copy, Debug)]
pub enum ComparisonReadKind {
    View,
    FixedView,
    Model,
    Summary,
    Prediction,
    Exclusions,
}
impl ComparisonReadKind {
    /// Use the existing bounded regular-file reader before database access.
    pub fn read(self, path: &Path) -> Result<ComparisonRead> {
        let input = match self {
            Self::View => ComparisonRead::View(super::read_json(path)?),
            Self::FixedView => ComparisonRead::FixedView(super::read_json(path)?),
            Self::Model => ComparisonRead::Model(super::read_json(path)?),
            Self::Summary => ComparisonRead::Summary(super::read_json(path)?),
            Self::Prediction => ComparisonRead::Prediction(super::read_json(path)?),
            Self::Exclusions => ComparisonRead::Exclusions(super::read_json(path)?),
        };
        input.validate()?;
        Ok(input)
    }
}
impl ComparisonRead {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::View(input) => input.validate(),
            Self::FixedView(input) | Self::Summary(input) => input.validate(),
            Self::Model(input) => input.validate(),
            Self::Prediction(input) => input.validate(),
            Self::Exclusions(input) => input.validate(),
        }
    }
}

pub async fn execute(
    store: PgStore,
    request: ComparisonRead,
    stop: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let timeout = Duration::from_secs(300);
    let deadline = Instant::now() + timeout;
    let check = || -> Result<()> {
        if *stop.borrow() {
            return Err(DomainError::new(
                "cancelled",
                "comparison_read",
                "read interrupted; stored publications unchanged",
            )
            .into());
        }
        if Instant::now() >= deadline {
            return Err(AppError::WorkTimeout);
        }
        Ok(())
    };
    check()?;
    request.validate()?;
    let reserved = crate::application::comparison_samples::size(
        &request,
        crate::domain::comparison_rules::ComparisonRules::baseline().maximum_frozen_bytes,
    )?;
    let read = tokio::time::timeout(
        timeout,
        Box::pin(async {
            match request {
                ComparisonRead::View(input) => {
                    let source = store.comparison_view(&input).await?;
                    let response = directory_response(&source, reserved, &check)?;
                    super::comparison::write_json(&response)?;
                }
                ComparisonRead::FixedView(input) => {
                    let source = store.comparison_fixed_view(&input).await?;
                    let response = directory_response(&source, reserved, &check)?;
                    super::comparison::write_json(&response)?;
                }
                ComparisonRead::Model(input) => {
                    let source =
                        read_comparison_model(&store, &input.context, input.baseline, &check)
                            .await?;
                    let response = model_response(&source, reserved, &check)?;
                    super::comparison::write_json(&response)?;
                }
                ComparisonRead::Summary(input) => {
                    let source = read_comparison_summary(&store, &input, &check).await?;
                    let response = summary_response(&source, reserved, &check)?;
                    super::comparison::write_json(&response)?;
                }
                ComparisonRead::Prediction(input) => {
                    let reader = ComparisonPageReader::open(&store, &input.context, &check).await?;
                    let source = reader
                        .prediction_page(input.input_page, reserved, &check)
                        .await?;
                    let held = reader
                        .retained_bytes()?
                        .checked_add(reserved)
                        .ok_or_else(|| {
                            DomainError::new(
                                "capacity_exceeded",
                                "comparison_read",
                                "shared workspace exceeded",
                            )
                        })?;
                    let response = prediction_response(reader.view(), &source, held, &check)?;
                    super::comparison::write_json(&response)?;
                }
                ComparisonRead::Exclusions(input) => {
                    let reader = ComparisonPageReader::open(&store, &input.context, &check).await?;
                    let source = reader
                        .exclusions(input.input_page, input.filter, reserved, &check)
                        .await?;
                    let held = reader
                        .retained_bytes()?
                        .checked_add(reserved)
                        .ok_or_else(|| {
                            DomainError::new(
                                "capacity_exceeded",
                                "comparison_read",
                                "shared workspace exceeded",
                            )
                        })?;
                    let response = exclusion_response(reader.view(), &source, held, &check)?;
                    super::comparison::write_json(&response)?;
                }
            }
            check()?;
            Ok::<(), anyhow::Error>(())
        }),
    );
    tokio::select! {
        result = read => result.map_err(|_| AppError::WorkTimeout)?,
        _ = interrupted(stop.clone()) => Err(DomainError::new(
            "cancelled", "comparison_read", "read interrupted; stored publications unchanged"
        ).into()),
    }
}

async fn interrupted(mut stop: watch::Receiver<bool>) {
    if stop.wait_for(|stopped| *stopped).await.is_err() {
        // Dropping a false signal channel is not a cancellation request.
        std::future::pending::<()>().await;
    }
}
