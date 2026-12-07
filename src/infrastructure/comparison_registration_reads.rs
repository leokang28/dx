use super::{
    comparison_read_meter::ComparisonReadMeter,
    facts::PgStore,
    research_batch_reads::{self, limits, typed},
};
use crate::{
    application::{
        comparison_frozen_inputs::{ComparisonFrozenHeader, ComparisonFrozenPage},
        comparison_request::ComparisonRequest,
        comparison_runs::{ComparisonInputPage, ComparisonRegistration},
        comparison_samples::size,
        error::{AppError, Result},
        history_inputs::capacity,
        research_pages::ResearchSamplePage,
        research_queries::{ResearchQueryRepository, ResearchView},
    },
    domain::{comparison_rules::ComparisonRules, policy::content_hash, state_inputs::conflict},
};
use sqlx::{Postgres, Row, Transaction};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

fn bytes(value: i64, maximum: usize) -> Result<usize> {
    usize::try_from(value)
        .ok()
        .filter(|n| *n <= maximum)
        .ok_or_else(|| capacity("comparison_stored_bytes").into())
}
fn preflight(held: usize, body: usize, maximum: usize) -> Result<()> {
    if body
        .checked_mul(2)
        .and_then(|n| n.checked_add(held))
        .is_none_or(|n| n > maximum)
    {
        return Err(capacity("comparison_restore_workspace").into());
    }
    Ok(())
}

pub(super) async fn registration(store: &PgStore, id: Uuid) -> Result<ComparisonRegistration> {
    let deadline = Instant::now() + Duration::from_secs(300);
    let rules = ComparisonRules::baseline();
    let maximum = store.comparison_read_allowance(rules.maximum_frozen_bytes)?;
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let request = request_in(&mut tx, id, store.comparison_read_meter.as_ref()).await?;
    tx.commit().await?;
    // Release the connection before invoking the original repository: pool size one is supported.
    let held_request = store.comparison_read_retain(size(&request, maximum)?)?;
    let original = store.research_fixed_view(&request.original).await?;
    drop(held_request);
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let registration = registration_in(
        &mut tx,
        id,
        request,
        original,
        store.comparison_read_meter.as_ref(),
        deadline,
    )
    .await?;
    tx.commit().await?;
    Ok(registration)
}

pub(super) async fn request_in(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    meter: Option<&Arc<ComparisonReadMeter>>,
) -> Result<ComparisonRequest> {
    let rules = ComparisonRules::baseline();
    let raw: i64 = sqlx::query_scalar(
        "SELECT octet_length(payload::text)::bigint FROM comparison_intent WHERE job_id=$1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound)?;
    bytes(raw, rules.maximum_request_bytes * 2)?;
    if let Some(meter) = meter {
        meter.preflight(raw as usize, 6)?;
        meter.charge(raw as usize, 1)?;
    }
    let row = sqlx::query("SELECT payload FROM comparison_intent WHERE job_id=$1")
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    let request: ComparisonRequest = typed(row.try_get("payload")?)?;
    drop(row);
    request.validate()?;
    Ok(request)
}

/// Restore the original header and whole page directory inside the caller's snapshot.
pub(super) async fn registration_in(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    request: ComparisonRequest,
    original: ResearchView,
    meter: Option<&Arc<ComparisonReadMeter>>,
    deadline: Instant,
) -> Result<ComparisonRegistration> {
    let rules = ComparisonRules::baseline();
    let maximum = if let Some(meter) = meter {
        rules.maximum_frozen_bytes.min(meter.allowance()?)
    } else {
        rules.maximum_frozen_bytes
    };
    request.validate_original(&original)?;
    let held = size(&(&request, &original), maximum)?;
    let row=sqlx::query("SELECT i.original_job_id,i.original_result_hash,i.business_hash,i.header_hash,i.header_bytes,i.frozen_bytes,i.expected_samples,i.expected_pages,octet_length(i.header::text)::bigint AS bytes,j.created_at,j.kind,j.intent_key,j.request_hash,j.manifest_id,j.retry,j.build_fingerprint,j.total_units,origin.manifest_id AS original_manifest FROM comparison_intent i JOIN m1_job j ON j.id=i.job_id JOIN m1_job origin ON origin.id=i.original_job_id WHERE i.job_id=$1")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    let body = bytes(row.try_get("bytes")?, maximum * 2)?;
    preflight(held, body, maximum)?;
    if let Some(meter) = meter {
        meter.charge(body, 1)?;
    }
    let header: ComparisonFrozenHeader = typed(
        sqlx::query_scalar("SELECT header FROM comparison_intent WHERE job_id=$1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    let build: String = row.try_get("build_fingerprint")?;
    let root: String = row.try_get("header_hash")?;
    let at = row.try_get("created_at")?;
    let header_bytes = bytes(row.try_get::<i32, _>("header_bytes")?.into(), maximum)?;
    let frozen_bytes = bytes(row.try_get::<i32, _>("frozen_bytes")?.into(), maximum)?;
    let business = request.business_hash(&build)?;
    if row.try_get::<String, _>("kind")? != "research_comparison"
        || row.try_get::<String, _>("intent_key")? != request.intent_key
        || row.try_get::<String, _>("business_hash")? != business
        || row.try_get::<String, _>("request_hash")? != content_hash(&(&business, &request.retry))?
        || row.try_get::<serde_json::Value, _>("retry")?
            != serde_json::to_value(&request.retry).map_err(|_| conflict("comparison_retry"))?
        || row.try_get::<Uuid, _>("manifest_id")? != row.try_get::<Uuid, _>("original_manifest")?
        || row.try_get::<Uuid, _>("original_job_id")? != request.original.job_id
        || Some(row.try_get::<String, _>("original_result_hash")?) != request.original.result_hash
        || row.try_get::<i32, _>("expected_samples")? as usize != original.counts.registered
        || row.try_get::<i32, _>("expected_pages")? as usize != original.expected_batches
        || row.try_get::<i32, _>("total_units")? as usize != header.plan().units().len()
        || size(&header, maximum)? != header_bytes
    {
        return Err(conflict("comparison_registration").into());
    }
    drop(row);
    let (request, original, header) = tokio::task::spawn_blocking(move || {
        header.validate(&request, &original, &root, &build, &|| {
            if Instant::now() < deadline {
                Ok(())
            } else {
                Err(AppError::WorkTimeout)
            }
        })?;
        Ok::<_, AppError>((request, original, header))
    })
    .await
    .map_err(|_| conflict("comparison_restore_task"))??;
    let rows=sqlx::query("SELECT ordinal,original_job_id,first_sample,sample_count,original_page_hash,content_hash,canonical_bytes FROM comparison_input WHERE job_id=$1 ORDER BY ordinal LIMIT 513")
        .bind(id).fetch_all(&mut **tx).await?;
    if rows.len() != header.plan().input_pages().len() {
        return Err(conflict("comparison_input_inventory").into());
    }
    if let Some(meter) = meter {
        meter.charge(0, rows.len())?;
    }
    let mut total = header_bytes;
    for (index, row) in rows.iter().enumerate() {
        let expected = &header.plan().input_pages()[index];
        if row.try_get::<i32, _>("ordinal")? as usize != index
            || row.try_get::<Uuid, _>("original_job_id")? != request.original.job_id
            || row.try_get::<i32, _>("first_sample")? as usize != expected.first_sample
            || row.try_get::<i32, _>("sample_count")? as usize != expected.samples
            || row.try_get::<String, _>("original_page_hash")?
                != original.batches[index].plan.content_hash
            || !crate::domain::episode_contract::digest(&row.try_get::<String, _>("content_hash")?)
        {
            return Err(conflict("comparison_input_inventory").into());
        }
        total = total
            .checked_add(bytes(
                row.try_get::<i32, _>("canonical_bytes")?.into(),
                rules.maximum_batch_bytes,
            )?)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity("comparison_frozen_bytes"))?;
    }
    if total != frozen_bytes {
        return Err(conflict("comparison_frozen_bytes").into());
    }
    Ok(ComparisonRegistration {
        job_id: id,
        registered_at: at,
        request,
        header,
    })
}

pub(super) async fn page(
    store: &PgStore,
    registration: &ComparisonRegistration,
    ordinal: usize,
    caller_reserved: usize,
) -> Result<ComparisonInputPage> {
    let deadline = Instant::now() + Duration::from_secs(300);
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let page = page_in(
        &mut tx,
        registration,
        ordinal,
        caller_reserved,
        store.comparison_read_meter.as_ref(),
        deadline,
    )
    .await?;
    tx.commit().await?;
    Ok(page)
}

pub(super) async fn page_in(
    tx: &mut Transaction<'_, Postgres>,
    registration: &ComparisonRegistration,
    ordinal: usize,
    caller_reserved: usize,
    meter: Option<&Arc<ComparisonReadMeter>>,
    deadline: Instant,
) -> Result<ComparisonInputPage> {
    let request = registration.request();
    let maximum = request.rules.maximum_frozen_bytes;
    let expected = registration
        .header()
        .plan()
        .input_pages()
        .get(ordinal)
        .ok_or_else(|| conflict("comparison_input_ordinal"))?;
    let caller_reserved = caller_reserved.max(meter.map_or(0, |m| m.reserved()));
    let allowance = maximum
        .checked_sub(caller_reserved)
        .ok_or_else(|| capacity("comparison_restore_workspace"))?;
    let held = caller_reserved + size(registration, allowance)?;
    let row=sqlx::query("SELECT p.original_job_id,p.first_sample,p.sample_count,p.original_page_hash,p.content_hash,p.canonical_bytes,octet_length(p.content::text)::bigint AS bytes,i.header_hash FROM comparison_input p JOIN comparison_intent i ON i.job_id=p.job_id WHERE p.job_id=$1 AND p.ordinal=$2")
        .bind(registration.job_id()).bind(ordinal as i32).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    if row.try_get::<String, _>("header_hash")? != registration.header().content_hash()
        || row.try_get::<Uuid, _>("original_job_id")? != request.original.job_id
        || row.try_get::<i32, _>("first_sample")? as usize != expected.first_sample
        || row.try_get::<i32, _>("sample_count")? as usize != expected.samples
    {
        return Err(conflict("comparison_input_columns").into());
    }
    let body = bytes(row.try_get("bytes")?, request.rules.maximum_batch_bytes * 2)?;
    preflight(held, body, maximum)?;
    if let Some(meter) = meter {
        meter.charge(body, expected.samples)?;
    }
    let frozen: ComparisonFrozenPage = typed(
        sqlx::query_scalar("SELECT content FROM comparison_input WHERE job_id=$1 AND ordinal=$2")
            .bind(registration.job_id())
            .bind(ordinal as i32)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    if row.try_get::<String, _>("content_hash")? != frozen.content_hash
        || row.try_get::<String, _>("original_page_hash")? != frozen.original_page_hash
        || row.try_get::<i32, _>("canonical_bytes")? as usize
            != size(&frozen, request.rules.maximum_batch_bytes)?
    {
        return Err(conflict("comparison_input_columns").into());
    }
    drop(row);
    let reserved = caller_reserved + size(&(registration, &frozen), allowance)?;
    let available = maximum
        .checked_sub(reserved + 3)
        .ok_or_else(|| capacity("comparison_restore_workspace"))?;
    let batch = research_batch_reads::read_batch_metered(
        tx,
        request.original.job_id,
        ordinal,
        available,
        meter.map(Arc::as_ref),
    )
    .await?;
    let original = ResearchSamplePage::new(registration.header().original(), batch)?;
    // Immutable registration already validated the complete header. No independent
    // 128 MiB allowance is granted while the page and original body are held.
    let checked =
        crate::application::comparison_frozen_inputs::ValidatedComparisonHeader::for_registration(
            registration,
        )?;
    let reserved = caller_reserved
        + size(
            &(registration.job_id(), registration.registered_at(), request),
            allowance,
        )?
        + 4;
    checked.validate_page_reserved(&frozen, &original, reserved, &|| {
        if Instant::now() < deadline {
            Ok(())
        } else {
            Err(AppError::WorkTimeout)
        }
    })?;
    Ok(ComparisonInputPage { frozen, original })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comparison_stored_body_preflight_counts_both_copies_without_overflow() {
        preflight(100, 200, 500).unwrap();
        for (held, body, maximum) in [
            (101, 200, 500),
            (100, 201, 500),
            (usize::MAX, 1, usize::MAX),
            (0, usize::MAX, usize::MAX),
        ] {
            assert_eq!(
                preflight(held, body, maximum).unwrap_err().code(),
                "capacity_exceeded"
            );
        }
        assert!(bytes(-1, 100).is_err());
        assert!(bytes(101, 100).is_err());
        assert_eq!(bytes(100, 100).unwrap(), 100);
    }
}
