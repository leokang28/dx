//! Full immutable experiment binding and a bounded read-only original B1 market window.
use super::{
    facts::PgStore, research_batch_reads, research_market, research_queries,
    state_sources::SourceBudget,
};
use crate::{
    application::{
        comparison_price_sources::{ComparisonPriceDay, ComparisonPriceRepository, selection},
        comparison_request::ComparisonRequest,
        error::{AppError, Result},
    },
    domain::state_inputs::conflict,
};
use std::time::Duration;

/// Read the same original bodies inside the caller's snapshot and shared allowances.
pub(super) async fn read_material(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    plan: &crate::application::comparison_price_sources::PriceSelection,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<Vec<crate::application::research_market_report::ResearchMarketReport>> {
    let mut reports = Vec::with_capacity(plan.window.len());
    for source in &plan.window {
        let mut budget = SourceBudget::with_remaining(*remaining);
        let (report, report_request) = research_market::report(tx, source, &mut budget).await?;
        *remaining = budget.remaining();
        let material = super::research_market_report::report_material(
            tx,
            report,
            report_request,
            plan.codes.clone(),
            remaining,
            retained,
        )
        .await?;
        reports.push(material);
        tokio::task::yield_now().await;
    }
    Ok(reports)
}

impl ComparisonPriceRepository for PgStore {
    async fn comparison_price_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> Result<ComparisonPriceDay> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let (view, registration) =
                research_queries::registered_view(self, &request.original.request()?).await?;
            request.validate_original(&view)?;
            let plan = selection(&view, &registration, ordinal)?;
            let mut remaining = request.rules.maximum_source_bytes;
            research_market::retain(&registration, &mut remaining)?;
            research_market::retain(&view, &mut remaining)?;
            // The immutable full registration has supplied all original roots and members.
            drop(registration);
            let mut retained = request.rules.maximum_frozen_bytes;
            research_market::retain(&view, &mut retained)?;
            research_market::retain(&plan, &mut retained)?;
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            research_batch_reads::limits(&mut tx).await?;
            // Full original publication, not just this day's successful candidates.
            for expected in &view.batches {
                let batch = research_batch_reads::read_batch(
                    &mut tx,
                    view.context.job_id,
                    expected.plan.ordinal,
                )
                .await?;
                research_market::retain(&batch, &mut remaining)?;
                let mut transient = retained;
                research_market::retain(&batch, &mut transient)?;
                if batch.content_hash != expected.plan.content_hash
                    || batch.preparation_hash != view.context.preparation_hash
                    || batch.source_index_hash != view.context.source_index_hash
                {
                    return Err(conflict("comparison_price_original_batch").into());
                }
            }
            let reports = read_material(&mut tx, &plan, &mut remaining, &mut retained).await?;
            tx.commit().await?;
            ComparisonPriceDay::from_verified(plan, reports, retained)
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}
