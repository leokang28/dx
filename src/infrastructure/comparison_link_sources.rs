//! Original three-way projection and M0 business selection, in one bounded read snapshot.
use super::{
    facts::PgStore, research_batch_reads, research_groups, research_links, research_market,
    research_news, research_queries, theme_evidence,
};
use crate::{
    application::{
        comparison_link_sources::{ComparisonLinkDay, ComparisonLinkRepository, selection},
        comparison_request::ComparisonRequest,
        error::{AppError, Result},
    },
    domain::{comparison_link_features::ComparisonLinkWindow, state_inputs::conflict},
};
use std::time::Duration;

/// Read the same original bodies inside the caller's snapshot and shared allowances.
pub(super) async fn read_material(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    plan: &crate::application::comparison_link_sources::LinkSelection,
    rules: &crate::domain::research_rules::ResearchRules,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<(
    crate::application::research_links::ResearchLinkEvidence,
    ComparisonLinkWindow,
)> {
    let source = &plan.source;
    let market = research_market::market_evidence(tx, source, rules, remaining).await?;
    research_market::retain(&market, retained)?;
    let (groups, trading) =
        research_groups::group_evidence_with_links(tx, source, &market, rules, remaining).await?;
    research_market::retain(&(&groups, &trading), retained)?;
    let (news, news_links) =
        research_news::news_evidence_with_links(tx, source, rules, remaining).await?;
    research_market::retain(&(&news, &news_links), retained)?;
    if market.content_hash != plan.expected_market_hash
        || news.content_hash != plan.expected_news_hash
        || groups.content_hash != plan.expected_group_hash
    {
        return Err(conflict("comparison_link_original_evidence").into());
    }
    let evidence = research_links::link_evidence_borrowed(
        tx,
        source,
        (&news, news_links),
        (&groups, trading),
        rules,
        remaining,
    )
    .await?;
    research_market::retain(&evidence, retained)?;
    // This reread reuses the original bounded observation/root validation unchanged.
    let observations = research_links::observations(tx, source, remaining)
        .await?
        .into_values()
        .collect::<Vec<_>>();
    research_market::retain(&observations, retained)?;
    let bytes: i64 = sqlx::query_scalar("SELECT octet_length(to_jsonb(r)::text)::bigint FROM theme_evidence_run r WHERE id=$1 AND sealed")
        .bind(source.evidence_run_id).fetch_one(&mut **tx).await?;
    super::research_candidates::charge(remaining, bytes, 2 * 1024 * 1024)?;
    let run = theme_evidence::run(
        sqlx::query("SELECT * FROM theme_evidence_run WHERE id=$1 AND sealed")
            .bind(source.evidence_run_id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    // Charge the repeated body before cloning it into the domain window.
    research_market::retain(
        &(&run, &evidence.links, &source.evidence_business_hash),
        retained,
    )?;
    let window = ComparisonLinkWindow {
        run,
        business_hash: source.evidence_business_hash.clone(),
        news_run_id: news.news_run_id,
        market_run_id: groups.market_run_id,
        complete_inventory: true,
        observations,
        links: evidence.links.clone(),
        observed_news_links: evidence.observed_news_links,
        observed_trading_links: evidence.observed_trading_links,
        observed_business_links: evidence.observed_business_links,
        source: String::new(),
    };
    Ok((evidence, window))
}

impl ComparisonLinkRepository for PgStore {
    async fn comparison_link_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> Result<ComparisonLinkDay> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let (view, registration) =
                research_queries::registered_view(self, &request.original.request()?).await?;
            request.validate_original(&view)?;
            let plan = selection(&view, &registration, ordinal)?;
            let mut remaining = request.rules.maximum_source_bytes;
            research_market::retain(&registration, &mut remaining)?;
            research_market::retain(&view, &mut remaining)?;
            drop(registration);
            let mut retained = request.rules.maximum_frozen_bytes;
            research_market::retain(&view, &mut retained)?;
            research_market::retain(&plan, &mut retained)?;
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
                research_market::retain(&batch, &mut remaining)?;
                let mut transient = retained;
                research_market::retain(&batch, &mut transient)?;
                if batch.content_hash != expected.plan.content_hash
                    || batch.preparation_hash != view.context.preparation_hash
                    || batch.source_index_hash != view.context.source_index_hash
                {
                    return Err(conflict("comparison_link_original_batch").into());
                }
            }
            let (evidence, window) = read_material(
                &mut tx,
                &plan,
                &view.configuration.rules,
                &mut remaining,
                &mut retained,
            )
            .await?;
            tx.commit().await?;
            ComparisonLinkDay::from_verified(plan, evidence, window, retained)
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}
