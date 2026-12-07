//! Final state proof shares original source ownership, receipts and budgets in one DB snapshot.
use super::{
    research_market::{report_header, retain},
    research_receipts::receipts,
    research_state_members::member_material_with_budget,
    state_sources::SourceBudget,
};
use crate::{
    application::{
        error::Result,
        research_state_evidence::{
            ResearchStateEvidence, ResearchStateReceipt, derive_state_evidence,
        },
        research_states::ResearchStateInventory,
    },
    domain::{policy::content_hash, research_rules::ResearchRules, state_inputs::conflict},
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Transaction};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

struct CancelCalculation(Arc<AtomicBool>);
impl Drop for CancelCalculation {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(super) async fn state_evidence(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchStateInventory,
    as_of: DateTime<Utc>,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchStateEvidence> {
    let mut retained = rules.maximum_frozen_bytes;
    state_evidence_with_budget(tx, inventory, as_of, rules, remaining, &mut retained).await
}

pub(super) async fn state_evidence_with_budget(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchStateInventory,
    as_of: DateTime<Utc>,
    rules: &ResearchRules,
    remaining: &mut usize,
    allowance: &mut usize,
) -> Result<ResearchStateEvidence> {
    let material = member_material_with_budget(tx, inventory, rules, remaining, *allowance).await?;
    let mut retained = material.retained;
    let mut selected = BTreeMap::new();
    for (id, hash) in material
        .reports
        .values()
        .map(|r| (r.report.id, r.report.content_hash.as_str()))
        .chain(
            material
                .episodes
                .values()
                .map(|e| (e.report_id, e.report_hash.as_str())),
        )
    {
        if selected.insert(id, hash).is_some_and(|old| old != hash) {
            return Err(conflict("research_state_receipt_source").into());
        }
    }
    let mut verified = Vec::with_capacity(selected.len());
    for (id, hash) in selected {
        let mut budget = SourceBudget::with_remaining(*remaining);
        let (report, _) = report_header(tx, id, &mut budget).await?;
        *remaining = budget.remaining();
        // Full report roots were verified by member_material in this same read-only snapshot.
        if report.content_hash != hash {
            return Err(conflict("research_state_receipt_source").into());
        }
        let receipt = receipts(
            tx,
            report.input_manifest_id,
            &report.summary.input_content_hash,
            remaining,
        )
        .await?;
        if receipt.plan.as_of != report.as_of || receipt.plan.mode != report.mode {
            return Err(conflict("research_state_receipt_context").into());
        }
        let latest_received_at = receipt
            .units
            .values()
            .map(|u| u.first_read_at)
            .max()
            .ok_or_else(|| conflict("research_state_receipt_empty"))?;
        let proof = ResearchStateReceipt {
            report_id: id,
            report_hash: report.content_hash,
            manifest_id: report.input_manifest_id,
            manifest_hash: report.summary.input_content_hash,
            receipt_hash: content_hash(&(&receipt.plan, &receipt.units))?,
            latest_received_at,
        };
        retain(&proof, &mut retained)?;
        verified.push(proof);
        tokio::task::yield_now().await;
    }
    let input = material.inputs;
    drop(material.reports);
    drop(material.episodes);
    let rules = rules.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let _cancel_on_drop = CancelCalculation(cancelled.clone());
    let (result, retained) = tokio::task::spawn_blocking(move || {
        let result = derive_state_evidence(&input, verified, as_of, &rules, &mut retained, || {
            cancelled.load(Ordering::Relaxed)
        })?;
        Ok::<_, crate::domain::error::DomainError>((result, retained))
    })
    .await
    .map_err(|_| conflict("research_state_evidence_compute"))??;
    *allowance = retained;
    Ok(result)
}
