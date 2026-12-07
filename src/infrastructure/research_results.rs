//! Complete body verification precedes the short final receipt/result transaction.
use super::{
    facts::PgStore,
    m1_jobs::lock_m1_owner,
    research_batch_reads::{json, limits, typed},
    research_batches::advance,
};
use crate::{
    application::{
        error::{AppError, Result},
        m1_worker::M1JobRepository,
        research_persistence::{ResearchPersistenceRepository, ResearchResult},
        research_runs::ResearchRepository,
    },
    domain::{
        m1_job::{M1Job, M1Lease},
        state_inputs::conflict,
    },
};
use sqlx::Row;
use uuid::Uuid;

pub(super) async fn seal(store: &PgStore, lease: &M1Lease) -> Result<M1Job> {
    let mut check = store.pool.begin().await?;
    limits(&mut check).await?;
    let job = lock_m1_owner(&mut check, lease).await?;
    if job.kind != "research_experiment"
        || job.checkpoint != lease.job.checkpoint
        || job.checkpoint + 1 != job.total_units
        || job.build_fingerprint != crate::BUILD_FINGERPRINT
    {
        return Err(conflict("research_seal_checkpoint").into());
    }
    check.commit().await?;
    let registration = store.research_registration(job.id).await?;
    for plan in &registration.prepared.preparation.batches {
        let batch = store.research_batch(job.id, plan.ordinal).await?;
        batch.validate_against(&registration.prepared, &registration.request.rules)?;
        tokio::task::yield_now().await;
    }
    let result = ResearchResult::from_registration(&registration)?;
    let content = json(&result)?;
    let mut tx = store.pool.begin().await?;
    limits(&mut tx).await?;
    let current = lock_m1_owner(&mut tx, lease).await?;
    if current.checkpoint != job.checkpoint {
        return Err(super::research_batches::lost());
    }
    sqlx::query("INSERT INTO research_result(job_id,ordinal,generation,owner_token,content,content_hash) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(job.id).bind(job.checkpoint as i32).bind(job.generation).bind(lease.owner_token)
        .bind(content).bind(result.content_hash).execute(&mut *tx).await?;
    advance(&mut tx, lease, job.checkpoint, true).await?;
    tx.commit().await?;
    store.m1_job(job.id).await
}

pub(super) async fn read(store: &PgStore, id: Uuid) -> Result<ResearchResult> {
    let bytes: i64 = sqlx::query_scalar(
        "SELECT octet_length(content::text)::bigint FROM research_result WHERE job_id=$1",
    )
    .bind(id)
    .fetch_optional(&store.pool)
    .await?
    .ok_or(AppError::NotFound)?;
    if bytes > 256 * 1024 * 1024 {
        return Err(conflict("research_result_size").into());
    }
    let row=sqlx::query("SELECT r.content,r.content_hash,r.ordinal,j.state,j.checkpoint,j.total_units FROM research_result r JOIN m1_job j ON j.id=r.job_id WHERE r.job_id=$1")
        .bind(id).fetch_one(&store.pool).await?;
    let result: ResearchResult = typed(row.try_get("content")?)?;
    let registration = store.research_registration(id).await?;
    if row.try_get::<String, _>("state")? != "succeeded"
        || row.try_get::<i32, _>("checkpoint")? != row.try_get::<i32, _>("total_units")?
        || row.try_get::<i32, _>("ordinal")? as usize != result.batches
        || result.content_hash != row.try_get::<String, _>("content_hash")?
        || result != ResearchResult::from_registration(&registration)?
    {
        return Err(conflict("research_result").into());
    }
    Ok(result)
}
