//! One original report's complete frozen news material, without re-reading mutable raw sources.
use super::{
    facts::PgStore,
    research_batch_reads,
    research_candidates::raw_observations,
    research_market,
    research_news::evidence_from_material,
    research_news_material::{CompleteNewsBody, NewsMaterialInputs, news_material_with_body},
    research_queries,
    research_receipts::receipts,
    state_sources::SourceBudget,
};
use crate::{
    application::{
        comparison_news_sources::{ComparisonNewsDay, ComparisonNewsRepository, selection},
        comparison_request::ComparisonRequest,
        error::{AppError, Result},
    },
    domain::{
        comparison_news_features::{ComparisonNewsScan, ComparisonNewsWindow},
        direct_inputs::InputScope,
        state_inputs::conflict,
        theme_evidence::ThemeOrigin,
    },
};
use std::time::Duration;

/// Read the same original bodies inside the caller's snapshot and shared allowances.
pub(super) async fn read_material(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    plan: &crate::application::comparison_news_sources::NewsSelection,
    rules: &crate::domain::research_rules::ResearchRules,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<(
    crate::application::research_news::ResearchNewsEvidence,
    ComparisonNewsWindow,
)> {
    let source = &plan.source;
    let receipt = receipts(
        tx,
        source.input_manifest_id,
        &source.input_manifest_hash,
        remaining,
    )
    .await?;
    if receipt.plan.as_of != source.as_of || receipt.plan.mode != source.mode {
        return Err(conflict("research_news_manifest").into());
    }
    let mut budget = SourceBudget::with_remaining(*remaining);
    let (report, report_request) = research_market::report(tx, source, &mut budget).await?;
    *remaining = budget.remaining();
    let raw = raw_observations(tx, source, remaining).await?;
    let observations = raw
        .into_iter()
        .filter(|o| matches!(o.origin, ThemeOrigin::NewsEvent { .. }))
        .map(|o| (o.id, o.content_hash))
        .collect();
    let mut body = CompleteNewsBody {
        articles: Vec::new(),
        candidates: Vec::new(),
        remaining: retained,
    };
    let material = news_material_with_body(
        tx,
        NewsMaterialInputs {
            report: &report,
            request: &report_request,
            receipts: &receipt,
            observations,
        },
        rules,
        remaining,
        None,
        Some(&mut body),
    )
    .await?;
    let articles = body.articles;
    let candidates = body.candidates;
    let similarity_status = material.similarity_status.clone();
    let (evidence, _) = evidence_from_material(source, &report, &report_request, rules, material)?;
    if evidence.content_hash != plan.expected_evidence_hash {
        return Err(conflict("comparison_news_original_evidence").into());
    }
    let mut scans = receipt
        .units
        .into_iter()
        .filter_map(|(unit_id, metadata)| {
            if let InputScope::News(request) = metadata.scope {
                Some(ComparisonNewsScan {
                    unit_id,
                    request,
                    scanned: metadata.scanned,
                    accepted: metadata.accepted,
                    rejected: metadata.rejected,
                })
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    scans.sort_by_key(|s| (s.request.from, s.request.to, s.unit_id));
    let from = scans
        .first()
        .ok_or_else(|| conflict("research_news_scope"))?
        .request
        .from;
    let to = scans
        .last()
        .ok_or_else(|| conflict("research_news_scope"))?
        .request
        .to;
    let complete_scan = scans
        .windows(2)
        .all(|s| s[0].request.to == s[1].request.from);
    research_market::retain(
        &(
            &evidence,
            &scans,
            report.id,
            report.news_run_id,
            report.as_of,
            from,
            to,
            complete_scan,
            articles.len(),
            candidates.len(),
            &similarity_status,
        ),
        retained,
    )?;
    let window = ComparisonNewsWindow {
        report_id: report.id,
        news_run_id: report.news_run_id,
        as_of: report.as_of,
        from,
        to,
        complete_scan,
        scans,
        expected_articles: articles.len(),
        expected_candidates: candidates.len(),
        articles,
        candidates,
        similarity_status,
        source: String::new(),
    };
    Ok((evidence, window))
}

impl ComparisonNewsRepository for PgStore {
    async fn comparison_news_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> Result<ComparisonNewsDay> {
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
                    return Err(conflict("comparison_news_original_batch").into());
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
            ComparisonNewsDay::from_verified(plan, evidence, window, retained)
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}
