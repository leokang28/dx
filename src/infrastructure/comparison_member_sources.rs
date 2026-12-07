//! Original member closure and actual report/fact receipts in one bounded read snapshot.
use super::{
    facts::PgStore, research_batch_reads, research_market, research_member_facts,
    research_member_market, research_members, research_queries, research_receipts,
};
use crate::{
    application::{
        comparison_member_sources::{
            ComparisonMemberDay, ComparisonMemberMaterial, ComparisonMemberReceipt,
            ComparisonMemberRepository, selection,
        },
        comparison_request::ComparisonRequest,
        error::{AppError, Result},
        research_member_evidence::{MemberEvidenceInputs, derive_member_evidence},
    },
    domain::{policy::content_hash, state_inputs::conflict},
};
use std::{collections::BTreeMap, time::Duration};

/// Read the same original bodies inside the caller's snapshot and shared allowances.
pub(super) async fn read_material(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    plan: &crate::application::comparison_member_sources::MemberSelection,
    rules: &crate::domain::research_rules::ResearchRules,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<ComparisonMemberMaterial> {
    let source = &plan.source;
    let inventory = research_members::member_inventory(tx, source, rules, remaining).await?;
    research_market::retain(&inventory, retained)?;
    let reports =
        research_member_market::member_market_reports(tx, &inventory.runs, remaining, retained)
            .await?;
    let facts = research_member_facts::member_fact_sources(
        tx,
        &inventory.runs,
        source.provenance,
        rules,
        remaining,
        retained,
    )
    .await?;
    let evidence = derive_member_evidence(
        MemberEvidenceInputs {
            source,
            inventory: &inventory,
            reports: &reports,
            facts: &facts,
            rules,
        },
        retained,
    )
    .await?;
    research_market::retain(&evidence, retained)?;
    if evidence.content_hash != plan.expected_member_hash {
        return Err(conflict("comparison_member_original_evidence").into());
    }
    // Keep the old market-only receipt summary unchanged. This separate proof
    // includes every original unit, including news received after the market.
    let mut wanted = BTreeMap::new();
    for report in reports
        .iter()
        .map(|r| &r.report)
        .chain(facts.iter().map(|f| &f.report))
    {
        if let Some(previous) = wanted.insert(report.id, report)
            && content_hash(previous)? != content_hash(report)?
        {
            return Err(conflict("comparison_member_receipt_report").into());
        }
    }
    let mut receipts = Vec::new();
    for report in wanted.into_values() {
        let receipt = research_receipts::receipts(
            tx,
            report.input_manifest_id,
            &report.summary.input_content_hash,
            remaining,
        )
        .await?;
        let mut transient = *retained;
        research_market::retain(&(&receipt.plan, &receipt.units), &mut transient)?;
        if receipt.plan.as_of != report.as_of || receipt.plan.mode != report.mode {
            return Err(conflict("comparison_member_receipt_context").into());
        }
        let value = ComparisonMemberReceipt {
            report_id: report.id,
            report_hash: report.content_hash.clone(),
            manifest_id: report.input_manifest_id,
            manifest_hash: report.summary.input_content_hash.clone(),
            receipt_hash: content_hash(&(&receipt.plan, &receipt.units))?,
            latest_received_at: receipt
                .units
                .values()
                .map(|u| u.first_read_at)
                .max()
                .ok_or_else(|| conflict("comparison_member_receipt_empty"))?,
        };
        research_market::retain(&value, retained)?;
        receipts.push(value);
    }
    Ok(ComparisonMemberMaterial {
        inventory,
        reports,
        facts,
        receipts,
        evidence,
    })
}

impl ComparisonMemberRepository for PgStore {
    async fn comparison_member_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> Result<ComparisonMemberDay> {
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
                    return Err(conflict("comparison_member_original_batch").into());
                }
            }
            let material = read_material(
                &mut tx,
                &plan,
                &view.configuration.rules,
                &mut remaining,
                &mut retained,
            )
            .await?;
            tx.commit().await?;
            ComparisonMemberDay::from_verified(plan, material, retained).await
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}
