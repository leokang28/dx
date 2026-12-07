//! A complete original day, sharing one read snapshot and cumulative source budget.
use super::{
    comparison_group_sources, comparison_link_sources, comparison_market_sources,
    comparison_member_sources, comparison_news_sources, comparison_state_sources, facts::PgStore,
    research_batch_reads, research_market::retain, research_queries,
};
use crate::{
    application::{
        comparison_feature_sources::{
            ComparisonFeatureDay, ComparisonFeatureRepository, FeatureDayBuilder,
            OriginalFeatureMaterial,
        },
        comparison_group_sources::{self as groups, ComparisonGroupDay},
        comparison_link_sources::{self as links, ComparisonLinkDay},
        comparison_market_sources::ComparisonMarketSourceDay,
        comparison_member_sources::{self as members, ComparisonMemberDay},
        comparison_news_sources::{self as news, ComparisonNewsDay},
        comparison_price_sources::{self as price, ComparisonPriceDay},
        comparison_request::ComparisonRequest,
        comparison_samples::size,
        comparison_state_sources as states,
        error::{AppError, Result},
        research_queries::ResearchView,
        research_runs::ResearchRegistration,
    },
    domain::state_inputs::conflict,
};
use sqlx::{Postgres, Transaction};
use std::time::{Duration, Instant};

/// The enclosing complete-range reader can carry both allowances across days.
pub(super) async fn read_day(
    tx: &mut Transaction<'_, Postgres>,
    view: &ResearchView,
    original: &ResearchRegistration,
    ordinal: usize,
    remaining: &mut usize,
    retained: usize,
    deadline: Instant,
) -> Result<ComparisonFeatureDay> {
    let check = || {
        if Instant::now() < deadline {
            Ok(())
        } else {
            Err(AppError::WorkTimeout)
        }
    };
    check()?;
    tracing::debug!(target: "dx::comparison", phase="day_source_budget", day=ordinal,
        source_bytes_remaining=*remaining, retained_bytes_remaining=retained);
    let rules = &view.configuration.rules;
    // Verify the largest complete body before accumulating the other six families.
    // Its original root is sealed before releasing any body used by that proof.
    let state = {
        let plan = states::selection(view, original, ordinal)?;
        let mut available = retained;
        retain(&plan, &mut available)?;
        let (material, receipts) =
            comparison_state_sources::read_material(tx, &plan, rules, remaining, &mut available)
                .await?;
        let day = comparison_state_sources::complete(plan, material, receipts, available).await?;
        day.into_projection(retained, check)?
    };
    let mut temporary = retained;
    retain(&(&state, ()), &mut temporary)?;
    let state_bytes = retained - temporary;
    tracing::debug!(target: "dx::comparison", phase="family_source_budget", day=ordinal,
        kind="States", source_bytes_remaining=*remaining,
        projection_bytes=size(&state, retained)?, reserved_bytes=state_bytes);
    let canonical = price::selection(view, original, ordinal)?;
    retain(&canonical, &mut temporary)?;
    let mut builder = FeatureDayBuilder::new_while_retaining(
        canonical,
        &original.prepared.source.capabilities.matrix,
        retained,
        state_bytes,
    )?;
    let market_reports = {
        let plan = price::selection(view, original, ordinal)?;
        let mut available = builder.remaining_while_retaining(state_bytes)?;
        retain(&plan, &mut available)?;
        let (prices, markets) = comparison_market_sources::read_price_market_material(
            tx,
            &plan,
            remaining,
            &mut available,
        )
        .await?;
        let mut reservation = builder.remaining_while_retaining(state_bytes)?;
        retain(&markets, &mut reservation)?;
        let market_bytes = builder.remaining_while_retaining(state_bytes)? - reservation;
        let day = ComparisonPriceDay::from_verified(plan, prices, available)?;
        builder = builder.accept_while_retaining(
            OriginalFeatureMaterial::Price(Box::new(day)),
            state_bytes + market_bytes,
            check,
        )?;
        tracing::debug!(target: "dx::comparison", phase="family_source_budget", day=ordinal, kind="Price", source_bytes_remaining=*remaining);
        markets
    };
    {
        let plan = price::selection(view, original, ordinal)?;
        let mut available = builder.remaining_while_retaining(state_bytes)?;
        retain(&plan, &mut available)?;
        retain(&market_reports, &mut available)?;
        let day = ComparisonMarketSourceDay::from_verified(plan, market_reports, available)?;
        builder = builder.accept_while_retaining(
            OriginalFeatureMaterial::Market(Box::new(day)),
            state_bytes,
            check,
        )?;
        tracing::debug!(target: "dx::comparison", phase="family_source_budget", day=ordinal, kind="Market", source_bytes_remaining=*remaining);
    }
    {
        let plan = news::selection(view, original, ordinal)?;
        let mut available = builder.remaining_while_retaining(state_bytes)?;
        retain(&plan, &mut available)?;
        let (evidence, window) =
            comparison_news_sources::read_material(tx, &plan, rules, remaining, &mut available)
                .await?;
        let day = ComparisonNewsDay::from_verified(plan, evidence, window, available)?;
        builder = builder.accept_while_retaining(
            OriginalFeatureMaterial::News(Box::new(day)),
            state_bytes,
            check,
        )?;
        tracing::debug!(target: "dx::comparison", phase="family_source_budget", day=ordinal, kind="News", source_bytes_remaining=*remaining);
    }
    {
        let plan = groups::selection(view, original, ordinal)?;
        let mut available = builder.remaining_while_retaining(state_bytes)?;
        retain(&plan, &mut available)?;
        let (market, evidence, window) =
            comparison_group_sources::read_material(tx, &plan, rules, remaining, &mut available)
                .await?;
        let day = ComparisonGroupDay::from_verified(plan, market, evidence, window, available)?;
        builder = builder.accept_while_retaining(
            OriginalFeatureMaterial::Groups(Box::new(day)),
            state_bytes,
            check,
        )?;
        tracing::debug!(target: "dx::comparison", phase="family_source_budget", day=ordinal, kind="Groups", source_bytes_remaining=*remaining);
    }
    {
        let plan = links::selection(view, original, ordinal)?;
        let mut available = builder.remaining_while_retaining(state_bytes)?;
        retain(&plan, &mut available)?;
        let (evidence, window) =
            comparison_link_sources::read_material(tx, &plan, rules, remaining, &mut available)
                .await?;
        let day = ComparisonLinkDay::from_verified(plan, evidence, window, available)?;
        builder = builder.accept_while_retaining(
            OriginalFeatureMaterial::Links(Box::new(day)),
            state_bytes,
            check,
        )?;
        tracing::debug!(target: "dx::comparison", phase="family_source_budget", day=ordinal, kind="Links", source_bytes_remaining=*remaining);
    }
    {
        let plan = members::selection(view, original, ordinal)?;
        let mut available = builder.remaining_while_retaining(state_bytes)?;
        retain(&plan, &mut available)?;
        let material =
            comparison_member_sources::read_material(tx, &plan, rules, remaining, &mut available)
                .await?;
        let day = ComparisonMemberDay::from_verified(plan, material, available).await?;
        builder = builder.accept_while_retaining(
            OriginalFeatureMaterial::Members(Box::new(day)),
            state_bytes,
            check,
        )?;
        tracing::debug!(target: "dx::comparison", phase="family_source_budget", day=ordinal, kind="Members", source_bytes_remaining=*remaining);
    }
    builder = builder.accept(OriginalFeatureMaterial::States(Box::new(state)), check)?;
    let day = builder.finish()?;
    check()?;
    Ok(day)
}

impl ComparisonFeatureRepository for PgStore {
    async fn comparison_feature_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> Result<ComparisonFeatureDay> {
        request.validate()?;
        let deadline = Instant::now() + Duration::from_secs(120);
        tokio::time::timeout(Duration::from_secs(120), async {
            let (view, registration) =
                research_queries::registered_view(self, &request.original.request()?).await?;
            request.validate_original(&view)?;
            let mut remaining = request.rules.maximum_source_bytes;
            retain(&(&view, &registration), &mut remaining)?;
            let mut retained = request.rules.maximum_frozen_bytes;
            retain(&(&view, &registration), &mut retained)?;
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            research_batch_reads::limits(&mut tx).await?;
            for expected in &view.batches {
                let batch = research_batch_reads::read_batch(
                    &mut tx,
                    view.context.job_id,
                    expected.plan.ordinal,
                )
                .await?;
                retain(&batch, &mut remaining)?;
                let mut temporary = retained;
                retain(&batch, &mut temporary)?;
                if batch.content_hash != expected.plan.content_hash
                    || batch.preparation_hash != view.context.preparation_hash
                    || batch.source_index_hash != view.context.source_index_hash
                {
                    return Err(conflict("comparison_feature_original_batch").into());
                }
            }
            let day = read_day(
                &mut tx,
                &view,
                &registration,
                ordinal,
                &mut remaining,
                retained,
                deadline,
            )
            .await?;
            tx.commit().await?;
            Ok(day)
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}
