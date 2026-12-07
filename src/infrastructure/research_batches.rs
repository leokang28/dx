//! Atomic complete batches, fenced against expired or superseded executors.
use super::{
    facts::PgStore,
    m1_jobs::lock_m1_owner,
    research_batch_reads::{contract, json, limits, read_batch},
};
use crate::{
    application::{
        error::Result,
        m1_worker::M1JobRepository,
        research_persistence::{ResearchPersistenceRepository, ResearchResult},
        research_samples::ResearchSampleBatch,
    },
    domain::{
        error::DomainError,
        m1_job::{M1Job, M1Lease},
        state_inputs::conflict,
    },
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(super) fn lost() -> crate::application::error::AppError {
    DomainError::new(
        "ownership_lost",
        "lease",
        "research owner, generation, checkpoint or deadline differs",
    )
    .into()
}
pub(super) async fn advance(
    tx: &mut Transaction<'_, Postgres>,
    lease: &M1Lease,
    checkpoint: usize,
    final_unit: bool,
) -> Result<()> {
    let affected=sqlx::query("UPDATE m1_job SET checkpoint=checkpoint+1,state=CASE WHEN $5 THEN 'succeeded' ELSE 'running' END,owner_token=CASE WHEN $5 THEN NULL ELSE owner_token END,lease_until=CASE WHEN $5 THEN NULL ELSE lease_until END,last_progress_at=clock_timestamp(),updated_at=clock_timestamp() WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3 AND checkpoint=$4 AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()")
        .bind(lease.job.id).bind(lease.owner_token).bind(lease.job.generation).bind(checkpoint as i32).bind(final_unit).execute(&mut **tx).await?.rows_affected();
    if affected != 1 {
        return Err(lost());
    }
    sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation) VALUES($1,$2,$3)")
        .bind(lease.job.id)
        .bind(checkpoint as i32)
        .bind(lease.job.generation)
        .execute(&mut **tx)
        .await?;
    if final_unit {
        sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='succeeded' WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL")
            .bind(lease.job.id).bind(lease.job.generation).execute(&mut **tx).await?;
    }
    Ok(())
}

impl ResearchPersistenceRepository for PgStore {
    async fn commit_research_batch(
        &self,
        lease: &M1Lease,
        batch: &ResearchSampleBatch,
    ) -> Result<M1Job> {
        if lease.job.checkpoint != batch.ordinal {
            return Err(conflict("research_batch_checkpoint").into());
        }
        let mut read = self.pool.begin().await?;
        limits(&mut read).await?;
        let expected = contract(&mut read, lease.job.id, batch.ordinal).await?;
        read.commit().await?;
        expected.validate(batch)?;
        let bodies = batch.samples.iter().map(json).collect::<Result<Vec<_>>>()?;
        let stages = batch
            .samples
            .iter()
            .map(|s| {
                s.isolation
                    .stage
                    .map(|s| json(&s))
                    .transpose()
                    .map(|v| v.and_then(|v| v.as_str().map(str::to_owned)))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut tx = self.pool.begin().await?;
        limits(&mut tx).await?;
        let job = lock_m1_owner(&mut tx, lease).await?;
        if job.kind != "research_experiment" || job.build_fingerprint != crate::BUILD_FINGERPRINT {
            return Err(conflict("research_executor").into());
        }
        if job.checkpoint > batch.ordinal {
            let hash: Option<String> = sqlx::query_scalar(
                "SELECT content_hash FROM research_batch WHERE job_id=$1 AND ordinal=$2",
            )
            .bind(job.id)
            .bind(batch.ordinal as i32)
            .fetch_optional(&mut *tx)
            .await?;
            if hash.as_deref() != Some(batch.content_hash.as_str()) {
                return Err(conflict("research_batch_retry").into());
            }
            tx.commit().await?;
            return Ok(job);
        }
        if job.checkpoint != batch.ordinal {
            return Err(lost());
        }
        sqlx::query("INSERT INTO research_batch(job_id,ordinal,generation,owner_token,first_sample,sample_count,preparation_hash,source_index_hash,content_hash) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
            .bind(job.id).bind(batch.ordinal as i32).bind(job.generation).bind(lease.owner_token)
            .bind(expected.plan.first_sample as i32).bind(batch.samples.len() as i32)
            .bind(&batch.preparation_hash).bind(&batch.source_index_hash).bind(&batch.content_hash).execute(&mut *tx).await?;
        let mut insert = sqlx::QueryBuilder::<Postgres>::new(
            "INSERT INTO research_sample(job_id,ordinal,sample_id,source_day,stage,population_member,partition_eligible,content,content_hash) ",
        );
        insert.push_values(
            batch.samples.iter().zip(&bodies).zip(&stages),
            |mut row, ((s, body), stage)| {
                row.push_bind(job.id)
                    .push_bind(s.ordinal as i32)
                    .push_bind(&s.candidate.sample_id)
                    .push_bind(s.source_day_ordinal as i32)
                    .push_bind(stage)
                    .push_bind(s.candidate.population_member)
                    .push_bind(s.isolation.partition_eligible)
                    .push_bind(body)
                    .push_bind(&s.content_hash);
            },
        );
        insert.build().execute(&mut *tx).await?;
        advance(&mut tx, lease, job.checkpoint, false).await?;
        tx.commit().await?;
        self.m1_job(job.id).await
    }
    async fn research_batch(&self, id: Uuid, ordinal: usize) -> Result<ResearchSampleBatch> {
        let mut tx = self.pool.begin().await?;
        limits(&mut tx).await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let batch = read_batch(&mut tx, id, ordinal).await?;
        tx.commit().await?;
        Ok(batch)
    }
    async fn seal_research(&self, lease: &M1Lease) -> Result<M1Job> {
        super::research_results::seal(self, lease).await
    }
    async fn research_result(&self, id: Uuid) -> Result<ResearchResult> {
        super::research_results::read(self, id).await
    }
}
