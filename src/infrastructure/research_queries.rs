//! Fixed research publication inventory; immutable preparation is validated once.
use super::{
    comparison_read_meter::ComparisonReadMeter,
    facts::PgStore,
    research_batch_reads::{limits, typed},
};
use crate::{
    application::{
        error::{AppError, Result},
        research_persistence::ResearchResult,
        research_queries::*,
        research_runs::{ResearchRegistration, ResearchRepository},
    },
    domain::state_inputs::conflict,
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::{sync::Arc, time::Duration};

/// Reuse the already verified immutable registration without loading its full body twice.
pub(super) async fn registered_view(
    store: &PgStore,
    request: &ResearchViewRequest,
) -> Result<(ResearchView, ResearchRegistration)> {
    request.validate()?;
    let registration = store.research_registration(request.job_id).await?;
    if registration.registered_at > request.read_as_of {
        return Err(conflict("research_read_clock").into());
    }
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let view = view_in(
        &mut tx,
        request,
        &registration,
        store.comparison_read_meter.as_ref(),
    )
    .await?;
    tx.commit().await?;
    Ok((view, registration))
}

/// The caller supplies the original physically restored registration and keeps its snapshot.
pub(super) async fn view_in(
    tx: &mut Transaction<'_, Postgres>,
    request: &ResearchViewRequest,
    registration: &ResearchRegistration,
    meter: Option<&Arc<ComparisonReadMeter>>,
) -> Result<ResearchView> {
    request.validate()?;
    if registration.job_id != request.job_id || registration.registered_at > request.read_as_of {
        return Err(conflict("research_read_clock").into());
    }
    let prepared = &registration.prepared;
    let job = sqlx::query(
        "SELECT kind,checkpoint,total_units,state,build_fingerprint FROM m1_job WHERE id=$1",
    )
    .bind(request.job_id)
    .fetch_one(&mut **tx)
    .await?;
    let checkpoint = usize::try_from(job.try_get::<i32, _>("checkpoint")?)
        .map_err(|_| conflict("research_view_progress"))?;
    let expected_batches = prepared.preparation.batches.len();
    if job.try_get::<String, _>("kind")? != "research_experiment"
        || job.try_get::<String, _>("build_fingerprint")? != prepared.build_fingerprint
        || job.try_get::<i32, _>("total_units")? as usize != expected_batches + 1
        || checkpoint > expected_batches + 1
    {
        return Err(conflict("research_view_progress").into());
    }
    let receipts=sqlx::query("SELECT ordinal,generation,committed_at FROM m1_committed_unit WHERE job_id=$1 ORDER BY ordinal LIMIT 514")
        .bind(request.job_id).fetch_all(&mut **tx).await?;
    let headers=sqlx::query("SELECT b.ordinal,b.generation,b.first_sample,b.sample_count,b.preparation_hash,b.source_index_hash,b.content_hash,c.samples,c.first_ordinal,c.last_ordinal FROM research_batch b CROSS JOIN LATERAL (SELECT count(*)::bigint samples,min(ordinal) first_ordinal,max(ordinal) last_ordinal FROM research_sample s WHERE s.job_id=b.job_id AND s.batch_ordinal=b.ordinal) c WHERE b.job_id=$1 ORDER BY b.ordinal LIMIT 513")
        .bind(request.job_id).fetch_all(&mut **tx).await?;
    if receipts.len() != checkpoint || headers.len() != checkpoint.min(expected_batches) {
        return Err(conflict("research_view_inventory").into());
    }
    let mut previous = registration.registered_at;
    for (ordinal, receipt) in receipts.iter().enumerate() {
        let at: DateTime<Utc> = receipt.try_get("committed_at")?;
        if receipt.try_get::<i32, _>("ordinal")? as usize != ordinal || at < previous {
            return Err(conflict("research_view_receipts").into());
        }
        previous = at;
    }
    let mut visible = Vec::new();
    for (ordinal, header) in headers.iter().enumerate() {
        let plan = &prepared.preparation.batches[ordinal];
        let receipt = &receipts[ordinal];
        if header.try_get::<i32, _>("ordinal")? as usize != ordinal
            || header.try_get::<i64, _>("generation")? != receipt.try_get::<i64, _>("generation")?
            || header.try_get::<i32, _>("first_sample")? as usize != plan.first_sample
            || header.try_get::<i32, _>("sample_count")? as usize != plan.samples
            || header.try_get::<i64, _>("samples")? as usize != plan.samples
            || header.try_get::<Option<i32>, _>("first_ordinal")? != Some(plan.first_sample as i32)
            || header.try_get::<Option<i32>, _>("last_ordinal")?
                != Some((plan.first_sample + plan.samples - 1) as i32)
            || header.try_get::<String, _>("preparation_hash")? != prepared.content_hash
            || header.try_get::<String, _>("source_index_hash")? != prepared.source.content_hash
            || header.try_get::<String, _>("content_hash")? != plan.content_hash
        {
            return Err(conflict("research_view_batch").into());
        }
        let at = receipt.try_get::<DateTime<Utc>, _>("committed_at")?;
        if at <= request.read_as_of {
            visible.push(ResearchBatchIndex {
                plan: plan.clone(),
                available_at: at,
            });
        }
    }
    let selected = request.through_batches.unwrap_or(visible.len());
    if selected > visible.len() {
        return Err(conflict("research_view_prefix").into());
    }
    visible.truncate(selected);
    let header=sqlx::query("SELECT ordinal,generation,sealed_at,content_hash,octet_length(content::text)::bigint AS bytes FROM research_result WHERE job_id=$1")
        .bind(request.job_id).fetch_optional(&mut **tx).await?;
    if (job.try_get::<String, _>("state")? == "succeeded") != header.is_some()
        || (checkpoint == expected_batches + 1) != header.is_some()
    {
        return Err(conflict("research_view_result").into());
    }
    let mut result = None;
    if let Some(header) = header {
        let receipt = &receipts[expected_batches];
        if header.try_get::<i32, _>("ordinal")? as usize != expected_batches
            || header.try_get::<i64, _>("generation")? != receipt.try_get::<i64, _>("generation")?
        {
            return Err(conflict("research_view_result").into());
        }
        let at = header
            .try_get::<DateTime<Utc>, _>("sealed_at")?
            .max(receipt.try_get("committed_at")?);
        if request.include_result && selected == expected_batches && at <= request.read_as_of {
            if header.try_get::<i64, _>("bytes")? > 256 * 1024 * 1024 {
                return Err(conflict("research_result_size").into());
            }
            if let Some(meter) = meter {
                let bytes = usize::try_from(header.try_get::<i64, _>("bytes")?)
                    .map_err(|_| conflict("research_result_size"))?;
                let _held = meter.retain(crate::application::comparison_samples::size(
                    registration,
                    meter.allowance()?,
                )?)?;
                meter.preflight(bytes, 4)?;
                meter.charge(bytes, 1)?;
            }
            let content: ResearchResult = typed(
                sqlx::query_scalar::<_, serde_json::Value>(
                    "SELECT content FROM research_result WHERE job_id=$1",
                )
                .bind(request.job_id)
                .fetch_one(&mut **tx)
                .await?,
            )?;
            if content.content_hash != header.try_get::<String, _>("content_hash")?
                || content != ResearchResult::from_registration(registration)?
            {
                return Err(conflict("research_view_result").into());
            }
            result = Some(ResearchVisibleResult {
                available_at: at,
                content,
            });
        }
    }
    if let Some(meter) = meter {
        meter.preflight(
            crate::application::comparison_samples::size(registration, meter.allowance()?)?,
            6,
        )?;
        meter.charge(0, receipts.len() + headers.len())?;
    }
    ResearchView::from_registration(registration, request.read_as_of, visible, result)
}

impl ResearchQueryRepository for PgStore {
    async fn research_view(&self, request: &ResearchViewRequest) -> Result<ResearchView> {
        tokio::time::timeout(Duration::from_secs(120), registered_view(self, request))
            .await
            .map_err(|_| AppError::WorkTimeout)?
            .map(|(view, _)| view)
    }
    async fn research_fixed_view(&self, context: &ResearchReadContext) -> Result<ResearchView> {
        let request = context.request()?;
        let view = self.research_view(&request).await?;
        if view.context != *context {
            return Err(conflict("research_fixed_context").into());
        }
        Ok(view)
    }
}
