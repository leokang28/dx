//! Whole physical publication evidence in the caller's original read-only snapshot.
use super::{comparison_read_meter::ComparisonReadMeter, research_batch_reads::read_batch_metered};
use crate::{
    application::{
        comparison_samples::size,
        error::Result,
        research_queries::ResearchViewRequest,
        research_runs::ResearchRegistration,
        validation_registered_sources::RegistrationSourceCheck,
        validation_research_publications::{
            ValidationResearchPublications, ValidationResearchReceipt, verify_timeline,
        },
    },
    domain::state_inputs::conflict,
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::sync::Arc;

pub(super) async fn read(
    tx: &mut Transaction<'_, Postgres>,
    registration: &ResearchRegistration,
    read_at: DateTime<Utc>,
    meter: &Arc<ComparisonReadMeter>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationResearchPublications> {
    check()?;
    let _original = meter.retain(size(registration, meter.allowance()?)?)?;
    // 513 receipts at most; preflight the directory before allocating SQL rows and typed copies.
    let _directory = meter.retain(262144)?;
    let checkpoint: i32 = sqlx::query_scalar("SELECT checkpoint FROM m1_job WHERE id=$1")
        .bind(registration.job_id)
        .fetch_one(&mut **tx)
        .await?;
    let rows = sqlx::query("SELECT u.ordinal,u.generation,u.committed_at,r.sealed_at,COALESCE(b.content_hash,r.content_hash) AS body_hash FROM m1_committed_unit u LEFT JOIN research_batch b ON b.job_id=u.job_id AND b.ordinal=u.ordinal LEFT JOIN research_result r ON r.job_id=u.job_id AND r.ordinal=u.ordinal WHERE u.job_id=$1 ORDER BY u.ordinal LIMIT 514")
        .bind(registration.job_id).fetch_all(&mut **tx).await?;
    meter.charge(rows.len() * 256 + 16, rows.len() + 1)?;
    let mut receipts = Vec::with_capacity(rows.len());
    for row in rows {
        check()?;
        receipts.push(ValidationResearchReceipt {
            ordinal: usize::try_from(row.try_get::<i32, _>("ordinal")?)
                .map_err(|_| conflict("validation_research_publication_ordinal"))?,
            generation: row.try_get("generation")?,
            committed_at: row.try_get("committed_at")?,
            sealed_at: row.try_get("sealed_at")?,
            body_hash: row
                .try_get::<Option<String>, _>("body_hash")?
                .ok_or_else(|| conflict("validation_research_publication_body"))?,
        });
    }
    verify_timeline(
        registration.registered_at,
        read_at,
        usize::try_from(checkpoint)
            .map_err(|_| conflict("validation_research_publication_checkpoint"))?,
        &receipts,
        check,
    )?;
    let view = super::research_queries::view_in(
        tx,
        &ResearchViewRequest {
            job_id: registration.job_id,
            read_as_of: read_at,
            through_batches: None,
            include_result: true,
        },
        registration,
        Some(meter),
    )
    .await?;
    check()?;
    let _view = meter.retain(size(&view, meter.allowance()?)?)?;
    if receipts.len() != view.batches.len() + usize::from(view.result.is_some()) {
        return Err(conflict("validation_research_publication_prefix").into());
    }
    for (index, receipt) in view.batches.iter().zip(&receipts) {
        check()?;
        if receipt.body_hash != index.plan.content_hash
            || receipt.committed_at != index.available_at
            || receipt.sealed_at.is_some()
        {
            return Err(conflict("validation_research_publication_batch").into());
        }
        let batch = Box::pin(read_batch_metered(
            tx,
            registration.job_id,
            index.plan.ordinal,
            meter.allowance()?,
            Some(meter),
        ))
        .await?;
        // Both physical bodies and the original registration are checked, not merely their counts.
        meter.preflight(size(&batch, meter.allowance()?)?, 3)?;
        batch.validate_against(&registration.prepared, &registration.request.rules)?;
        meter.charge(0, batch.samples.len())?;
        check()?;
    }
    if let Some(result) = &view.result {
        let receipt = receipts
            .last()
            .ok_or_else(|| conflict("validation_research_publication_result"))?;
        if receipt.body_hash != result.content.content_hash
            || receipt
                .sealed_at
                .is_none_or(|at| at.max(receipt.committed_at) != result.available_at)
        {
            return Err(conflict("validation_research_publication_result").into());
        }
    }
    check()?;
    Ok(ValidationResearchPublications { view, receipts })
}
