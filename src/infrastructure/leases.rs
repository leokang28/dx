use crate::{
    application::{
        error::Result,
        replay::{LeaseRepository, RecoveryRepository},
    },
    domain::{
        error::DomainError,
        replay::{Job, Lease},
    },
    infrastructure::{facts::PgStore, jobs::decode_job},
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

pub(crate) async fn lock_owner(tx: &mut Transaction<'_, Postgres>, lease: &Lease) -> Result<Job> {
    let row = sqlx::query(
        "SELECT * FROM job
         WHERE id=$1 AND kind='replay' AND state='running' AND owner_token=$2
           AND generation=$3 AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()
         FOR UPDATE",
    )
    .bind(lease.job.id)
    .bind(lease.owner_token)
    .bind(lease.generation)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| {
        DomainError::new(
            "ownership_lost",
            "lease",
            "owner, generation, state or live lease no longer matches",
        )
    })?;
    decode_job(row)
}

impl LeaseRepository for PgStore {
    async fn claim(&self) -> Result<Option<Lease>> {
        self.reap().await?;
        let mut tx = self.pool.begin().await?;
        // Enforce attempt budget and progress timeout atomically inside claim,
        // and reset last_progress_at when starting a new queued/retry_wait attempt.
        let row = sqlx::query(
            "SELECT * FROM job
             WHERE kind='replay'
               AND ((state IN ('queued','retry_wait') AND next_run_at<=clock_timestamp())
                    OR (state='running' AND lease_until<=clock_timestamp()))
               AND deadline_at>clock_timestamp()
               AND attempt_count < (retry->>'max_attempts')::int
               AND (state<>'running'
                    OR last_progress_at + ((retry->>'progress_timeout_seconds')::int)*interval '1 second' > clock_timestamp())
             ORDER BY next_run_at,created_at,id
             FOR UPDATE SKIP LOCKED LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(None);
        };
        let job = decode_job(row)?;
        if job.frozen.build_fingerprint != crate::BUILD_FINGERPRINT {
            sqlx::query(
                "UPDATE job SET state='failed',last_error='build_mismatch',owner_token=NULL,lease_until=NULL,updated_at=clock_timestamp()
                 WHERE id=$1 AND generation=$2",
            )
            .bind(job.id)
            .bind(job.generation)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE job_attempt SET ended_at=clock_timestamp(),outcome='failed',error_code='build_mismatch'
                 WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL",
            )
            .bind(job.id)
            .bind(job.generation)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(None);
        }
        if job.state == "running" {
            sqlx::query(
                "UPDATE job_attempt SET ended_at=clock_timestamp(),outcome='lease_expired',error_code='lease_expired'
                 WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL",
            )
            .bind(job.id)
            .bind(job.generation)
            .execute(&mut *tx)
            .await?;
        }
        let owner_token = Uuid::new_v4();
        let row = sqlx::query(
            "UPDATE job
             SET state='running',
                 generation=generation+1,
                 attempt_count=attempt_count+1,
                 owner_token=$2,
                 lease_until=least(deadline_at,clock_timestamp()+$3::int*interval '1 second'),
                 heartbeat_at=clock_timestamp(),
                 last_progress_at=CASE WHEN state IN ('queued','retry_wait') THEN clock_timestamp() ELSE last_progress_at END,
                 updated_at=clock_timestamp()
             WHERE id=$1 RETURNING *",
        )
        .bind(job.id)
        .bind(owner_token)
        .bind(job.frozen.request.retry.lease_seconds as i32)
        .fetch_one(&mut *tx)
        .await?;
        let job = decode_job(row)?;
        sqlx::query("INSERT INTO job_attempt(job_id,generation,owner_token) VALUES($1,$2,$3)")
            .bind(job.id)
            .bind(job.generation)
            .bind(owner_token)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        let generation = job.generation;
        Ok(Some(Lease {
            job,
            owner_token,
            generation,
        }))
    }
    async fn heartbeat(&self, lease: &Lease) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let job = lock_owner(&mut tx, lease).await?;
        let affected = sqlx::query(
            "UPDATE job
             SET heartbeat_at=clock_timestamp(),
                 lease_until=least(deadline_at,clock_timestamp()+$4::int*interval '1 second'),
                 updated_at=clock_timestamp()
             WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3
               AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()",
        )
        .bind(job.id)
        .bind(lease.owner_token)
        .bind(lease.generation)
        .bind(job.frozen.request.retry.lease_seconds as i32)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if affected != 1 {
            return Err(DomainError::new(
                "ownership_lost",
                "heartbeat",
                "lease expired before renewal",
            )
            .into());
        }
        tx.commit().await?;
        Ok(())
    }
}
