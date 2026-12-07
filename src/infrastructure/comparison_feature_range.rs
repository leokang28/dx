//! One bounded read-only snapshot for complete actual features and original cohorts.
use super::{
    comparison_feature_sources, facts::PgStore, research_batch_reads, research_market::retain,
    research_queries,
};
use crate::application::{
    comparison_cohorts::ComparisonCohortBuilder,
    comparison_feature_range::{
        ComparisonFeatureRange, ComparisonFeatureRangeRepository, RangeInputs,
    },
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonLedgerBuilder, size},
    error::{AppError, Result},
    history_inputs::capacity,
    research_pages::ResearchSamplePage,
    research_queries::ResearchView,
};
use sqlx::{Postgres, Transaction};
use std::time::{Duration, Instant};

async fn page(
    tx: &mut Transaction<'_, Postgres>,
    view: &ResearchView,
    ordinal: usize,
    remaining: &mut usize,
    available: usize,
) -> Result<ResearchSamplePage> {
    let batch = research_batch_reads::read_batch_bounded(
        tx,
        view.context.job_id,
        ordinal,
        available.min(*remaining),
    )
    .await?;
    retain(&batch, remaining)?;
    let page = ResearchSamplePage::new(view, batch)?;
    size(&page, available)?;
    Ok(page)
}

fn available(maximum: usize, first: usize, second: usize) -> Result<usize> {
    maximum
        .checked_sub(first)
        .and_then(|n| n.checked_sub(second))
        .ok_or_else(|| capacity("comparison_range_workspace").into())
}

impl ComparisonFeatureRangeRepository for PgStore {
    async fn comparison_feature_range(
        &self,
        request: &ComparisonRequest,
    ) -> Result<ComparisonFeatureRange> {
        read_range(self, request).await.map(|(_, range)| range)
    }
}

/// Registration reuses the same verified view and the single cumulative source budget.
pub(super) async fn read_range(
    store: &PgStore,
    request: &ComparisonRequest,
) -> Result<(ResearchView, ComparisonFeatureRange)> {
    request.validate()?;
    let deadline = Instant::now() + Duration::from_secs(request.retry.unit_timeout_seconds.into());
    let check = || {
        if Instant::now() < deadline {
            Ok(())
        } else {
            Err(AppError::WorkTimeout)
        }
    };
    // Preparation is one bounded operation under the registered unit timeout;
    // every original day also retains its established 120-second bound.
    tokio::time::timeout(
        Duration::from_secs(request.retry.unit_timeout_seconds.into()),
        async {
            let (view, registration) =
                research_queries::registered_view(store, &request.original.request()?).await?;
            request.validate_original(&view)?;
            let maximum = request.rules.maximum_frozen_bytes;
            let mut remaining = request.rules.maximum_source_bytes;
            retain(&(&view, &registration), &mut remaining)?;
            let held = size(&(request, &view, &registration), maximum)?;
            let mut inputs = RangeInputs::new(&view)?;
            let mut tx = store.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            research_batch_reads::limits(&mut tx).await?;
            for ordinal in 0..registration.prepared.source.day_sources.len() {
                check()?;
                let limit = available(maximum, held, 3)?;
                let day = tokio::time::timeout(
                    Duration::from_secs(120),
                    comparison_feature_sources::read_day(
                        &mut tx,
                        &view,
                        &registration,
                        ordinal,
                        &mut remaining,
                        inputs.remaining(limit)?,
                        deadline.min(Instant::now() + Duration::from_secs(120)),
                    ),
                )
                .await
                .map_err(|_| AppError::WorkTimeout)??;
                inputs = inputs.accept(day, &registration, limit)?;
                tokio::task::yield_now().await;
            }
            inputs.validate_complete()?;
            drop(registration);
            let sources = std::mem::take(&mut inputs.sources);
            let mut ledger = ComparisonLedgerBuilder::new(
                request,
                &view,
                crate::BUILD_FINGERPRINT,
                inputs.schema.definitions().to_vec(),
                sources,
            )?;
            for expected in &view.batches {
                check()?;
                let reserved = size(&(request, &view, &inputs), maximum)?;
                let budget = available(maximum, reserved, ledger.retained_bytes())?;
                let page = page(
                    &mut tx,
                    &view,
                    expected.plan.ordinal,
                    &mut remaining,
                    budget,
                )
                .await?;
                let values = inputs.take_page(&page)?;
                let reserved = size(&(request, &view, &inputs, &page), maximum)?;
                ledger.accept_reserved(&page, values, reserved)?;
                tokio::task::yield_now().await;
            }
            let features = ledger.finish()?;
            let mut cohorts =
                ComparisonCohortBuilder::new(request, &view, &features, crate::BUILD_FINGERPRINT)?;
            let held = size(&(request, &view, &inputs, cohorts.schema()), maximum)?;
            available(maximum, held, cohorts.retained_bytes()?)?;
            for expected in &view.batches {
                check()?;
                let budget = available(maximum, held, cohorts.retained_bytes()?)?;
                let page = page(
                    &mut tx,
                    &view,
                    expected.plan.ordinal,
                    &mut remaining,
                    budget,
                )
                .await?;
                let reserved = size(&(request, &view, &inputs, cohorts.schema(), &page), maximum)?;
                cohorts.accept_reserved(&page, reserved)?;
                tokio::task::yield_now().await;
            }
            let cohorts = cohorts.finish()?;
            let limit = available(maximum, size(&(request, &view), maximum)?, 3)?;
            let result = inputs.finish(features, cohorts, limit)?;
            check()?;
            tx.commit().await?;
            check()?;
            Ok((view, result))
        },
    )
    .await
    .map_err(|_| AppError::WorkTimeout)?
}
