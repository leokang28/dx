//! Complete state source bodies and exact historical publications, in one bounded read snapshot.
use super::{
    facts::PgStore,
    history_query_view, research_batch_reads,
    research_market::{report_header, retain},
    research_queries, research_receipts, research_state_members, research_states,
    state_sources::SourceBudget,
};
use crate::{
    application::{
        comparison_request::ComparisonRequest,
        comparison_state_sources::{
            ComparisonStateDay, ComparisonStateMaterial, ComparisonStateRepository, selection,
        },
        error::{AppError, Result},
        history_queries::HistoryViewRequest,
        research_state_evidence::ResearchStateReceipt,
    },
    domain::{policy::content_hash, state_inputs::conflict},
};
use sqlx::{Postgres, Transaction};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;

struct CancelCalculation(Arc<AtomicBool>);
impl Drop for CancelCalculation {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

async fn receipt_set(
    tx: &mut Transaction<'_, Postgres>,
    selected: BTreeMap<Uuid, String>,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<Vec<ResearchStateReceipt>> {
    let mut result = Vec::with_capacity(selected.len());
    for (id, hash) in selected {
        let mut budget = SourceBudget::with_remaining(*remaining);
        let (report, _) = report_header(tx, id, &mut budget).await?;
        *remaining = budget.remaining();
        if report.content_hash != hash {
            return Err(conflict("comparison_state_receipt_source").into());
        }
        let receipt = research_receipts::receipts(
            tx,
            report.input_manifest_id,
            &report.summary.input_content_hash,
            remaining,
        )
        .await?;
        let mut transient = *retained;
        retain(&(&receipt.plan, &receipt.units), &mut transient)?;
        if receipt.plan.as_of != report.as_of || receipt.plan.mode != report.mode {
            return Err(conflict("comparison_state_receipt_context").into());
        }
        let proof = ResearchStateReceipt {
            report_id: id,
            report_hash: report.content_hash,
            manifest_id: report.input_manifest_id,
            manifest_hash: report.summary.input_content_hash,
            receipt_hash: content_hash(&(&receipt.plan, &receipt.units))?,
            latest_received_at: receipt
                .units
                .values()
                .map(|u| u.first_read_at)
                .max()
                .ok_or_else(|| conflict("comparison_state_receipt_empty"))?,
        };
        retain(&proof, retained)?;
        result.push(proof);
    }
    Ok(result)
}

fn selected_reports<'a>(
    values: impl Iterator<Item = (Uuid, &'a str)>,
) -> Result<BTreeMap<Uuid, String>> {
    let mut selected = BTreeMap::new();
    for (id, hash) in values {
        if selected
            .insert(id, hash.to_owned())
            .is_some_and(|old| old != hash)
        {
            return Err(conflict("comparison_state_receipt_source").into());
        }
    }
    Ok(selected)
}

/// Read the same original bodies inside the caller's snapshot and shared allowances.
pub(super) async fn read_material(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    plan: &crate::application::comparison_state_sources::StateSelection,
    rules: &crate::domain::research_rules::ResearchRules,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<(ComparisonStateMaterial, Vec<ResearchStateReceipt>)> {
    let actual = history_query_view::view(
        tx,
        &HistoryViewRequest {
            parent_id: plan.history.context.parent_id,
            through_day: Some(plan.history.context.through_day),
            as_of: plan.history.context.as_of,
        },
    )
    .await?;
    retain(&actual, remaining)?;
    let mut transient = *retained;
    retain(&actual, &mut transient)?;
    if content_hash(&actual)? != content_hash(&plan.history)? {
        return Err(conflict("comparison_state_original_history").into());
    }
    let inventory = research_states::inventory_with_budget(
        tx,
        &actual,
        plan.history_day,
        rules,
        remaining,
        transient,
    )
    .await?;
    drop(actual);
    let material = research_state_members::member_material_with_originals(
        tx, inventory, rules, remaining, *retained,
    )
    .await?;
    *retained = material.retained;
    let selected = selected_reports(
        material
            .reports
            .values()
            .map(|r| (r.report.id, r.report.content_hash.as_str()))
            .chain(
                material
                    .episodes
                    .values()
                    .map(|e| (e.report_id, e.report_hash.as_str())),
            ),
    )?;
    let receipts = receipt_set(tx, selected, remaining, retained).await?;
    let originals = material
        .original_members
        .ok_or_else(|| conflict("comparison_state_members_not_retained"))?;
    let selected = selected_reports(
        originals
            .reports
            .iter()
            .map(|r| (r.report.id, r.report.content_hash.as_str()))
            .chain(
                originals
                    .facts
                    .iter()
                    .map(|f| (f.report.id, f.report.content_hash.as_str())),
            ),
    )?;
    let member_receipts = receipt_set(tx, selected, remaining, retained).await?;
    Ok((
        ComparisonStateMaterial {
            inputs: material.inputs,
            reports: material.reports,
            episodes: material.episodes,
            members: originals.members,
            member_reports: originals.reports,
            member_facts: originals.facts,
            member_receipts,
        },
        receipts,
    ))
}

pub(super) async fn complete(
    plan: crate::application::comparison_state_sources::StateSelection,
    material: ComparisonStateMaterial,
    receipts: Vec<ResearchStateReceipt>,
    retained: usize,
) -> Result<ComparisonStateDay> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let _cancel_on_drop = CancelCalculation(cancelled.clone());
    tokio::task::spawn_blocking(move || {
        ComparisonStateDay::from_verified(plan, material, receipts, retained, || {
            cancelled.load(Ordering::Relaxed)
        })
    })
    .await
    .map_err(|_| conflict("comparison_state_source_compute"))?
}

impl ComparisonStateRepository for PgStore {
    async fn comparison_state_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> Result<ComparisonStateDay> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let (view, registration) =
                research_queries::registered_view(self, &request.original.request()?).await?;
            request.validate_original(&view)?;
            let plan = selection(&view, &registration, ordinal)?;
            let mut remaining = request.rules.maximum_source_bytes;
            retain(&registration, &mut remaining)?;
            retain(&view, &mut remaining)?;
            drop(registration);
            let mut retained = request.rules.maximum_frozen_bytes;
            retain(&view, &mut retained)?;
            retain(&plan, &mut retained)?;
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
                let mut transient = retained;
                retain(&batch, &mut transient)?;
                if batch.content_hash != expected.plan.content_hash
                    || batch.preparation_hash != view.context.preparation_hash
                    || batch.source_index_hash != view.context.source_index_hash
                {
                    return Err(conflict("comparison_state_original_batch").into());
                }
            }
            let (material, receipts) = read_material(
                &mut tx,
                &plan,
                &view.configuration.rules,
                &mut remaining,
                &mut retained,
            )
            .await?;
            tx.commit().await?;
            complete(plan, material, receipts, retained).await
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}
