//! Reuse original complete evidence, then reread only its member bodies in the same snapshot.
use super::{
    facts::PgStore,
    history_runs::typed,
    research_batch_reads, research_groups, research_market, research_queries,
    state_sources::{self, SourceBudget},
};
use crate::{
    application::{
        comparison_group_sources::{ComparisonGroupDay, ComparisonGroupRepository, selection},
        comparison_request::ComparisonRequest,
        error::{AppError, Result},
    },
    domain::{
        comparison_group_features::ComparisonGroupWindow, daily_report::ReportReadContext,
        market_graph::GraphResult, market_result::MarketRun, market_rules::MarketCapabilities,
        state_inputs::conflict, theme_market::project_market_groups,
    },
};
use sqlx::Row;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

/// Read the same original bodies inside the caller's snapshot and shared allowances.
pub(super) async fn read_material(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    plan: &crate::application::comparison_group_sources::GroupSelection,
    rules: &crate::domain::research_rules::ResearchRules,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<(
    crate::application::research_market::ResearchMarketEvidence,
    crate::application::research_groups::ResearchGroupEvidence,
    ComparisonGroupWindow,
)> {
    let source = &plan.source;
    let market = research_market::market_evidence(tx, source, rules, remaining).await?;
    let evidence = research_groups::group_evidence(tx, source, &market, rules, remaining).await?;
    if market.content_hash != plan.expected_market_hash
        || evidence.content_hash != plan.expected_group_hash
    {
        return Err(conflict("comparison_group_original_evidence").into());
    }
    let mut budget = SourceBudget::with_remaining(*remaining);
    // The complete report and market root were already verified above in this snapshot.
    let (report, original) =
        research_market::report_header(tx, source.report_id, &mut budget).await?;
    let bytes: i64 = sqlx::query_scalar("SELECT octet_length(capabilities::text)::bigint+octet_length(rule_hash) FROM market_discovery_run WHERE id=$1 AND sealed")
        .bind(market.market_run_id).fetch_one(&mut **tx).await?;
    if !(0..=2 * 1024 * 1024).contains(&bytes) {
        return Err(conflict("comparison_group_metadata").into());
    }
    budget.charge(bytes)?;
    let row = sqlx::query(
        "SELECT capabilities,rule_hash FROM market_discovery_run WHERE id=$1 AND sealed",
    )
    .bind(market.market_run_id)
    .fetch_one(&mut **tx)
    .await?;
    let capabilities: MarketCapabilities = typed(row.try_get("capabilities")?)?;
    let rule_hash: String = row.try_get("rule_hash")?;
    if report.market_run_id != market.market_run_id
        || report.content_hash != source.report_hash
        || rule_hash != original.market_rules.fingerprint()?
    {
        return Err(conflict("comparison_group_metadata").into());
    }
    let run = MarketRun {
        id: market.market_run_id,
        input_manifest_id: source.input_manifest_id,
        session_date: source.session_date,
        as_of: source.as_of,
        sealed: true,
        security_count: market.feature_hashes.len(),
        content_hash: Some(market.market_hash.clone()),
    };
    let summary = &evidence.graph;
    let graph = GraphResult {
        status: summary.status.clone(),
        candidate_count: summary.candidate_count,
        possible_pairs: summary.possible_pairs,
        compared_pairs: summary.compared_pairs,
        insufficient_overlap_pairs: summary.insufficient_overlap_pairs,
        constant_pairs: summary.constant_pairs,
        edges: vec![],
        groups: evidence.groups.iter().map(|g| g.group.clone()).collect(),
        null: summary.null.clone(),
    };
    let projection = project_market_groups(
        source.report_id,
        &ReportReadContext {
            as_of: source.as_of,
            mode: source.mode,
            input_manifest_id: source.input_manifest_id,
        },
        market.latest_received_at,
        &run,
        &graph,
        &capabilities,
    )?;
    let codes: Vec<_> = graph
        .groups
        .iter()
        .flat_map(|g| g.members.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut window = ComparisonGroupWindow {
        report_id: source.report_id,
        run,
        rule_hash,
        capabilities,
        graph: summary.clone(),
        complete_inventory: true,
        expected_groups: graph.groups.len(),
        groups: graph.groups,
        projection,
        member_features: Some(vec![]),
        source: String::new(),
    };
    research_market::retain(&(&market, &evidence, &window, &codes), retained)?;
    let hashes: BTreeMap<_, _> = market
        .feature_hashes
        .iter()
        .map(|(code, hash)| (code.as_str(), hash.as_str()))
        .collect();
    let mut features = Vec::new();
    let mut after = String::new();
    loop {
        let page = state_sources::feature_page(tx, &report, &after, &codes, &mut budget).await?;
        if page.is_empty() {
            break;
        }
        for (feature, hash) in page {
            if codes.get(features.len()) != Some(&feature.security_id)
                || hashes.get(feature.security_id.as_str()).copied() != Some(hash.as_str())
            {
                return Err(conflict("comparison_group_member_inventory").into());
            }
            research_market::retain(&feature, retained)?;
            after = feature.security_id.clone();
            features.push(feature);
        }
    }
    if features.len() != codes.len() {
        return Err(conflict("comparison_group_member_inventory").into());
    }
    window.member_features = Some(features);
    *remaining = budget.remaining();
    Ok((market, evidence, window))
}

impl ComparisonGroupRepository for PgStore {
    async fn comparison_group_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> Result<ComparisonGroupDay> {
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
                    return Err(conflict("comparison_group_original_batch").into());
                }
            }
            let (market, evidence, window) = read_material(
                &mut tx,
                &plan,
                &view.configuration.rules,
                &mut remaining,
                &mut retained,
            )
            .await?;
            tx.commit().await?;
            ComparisonGroupDay::from_verified(plan, market, evidence, window, retained)
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}
