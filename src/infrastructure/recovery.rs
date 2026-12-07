use crate::{
    application::{error::Result, replay::RecoveryRepository},
    domain::{
        error::DomainError,
        replay::{Job, Lease, retry_delay_seconds},
    },
    infrastructure::{facts::PgStore, jobs::decode_job, leases::lock_owner},
};
use sqlx::Row;

impl RecoveryRepository for PgStore {
    async fn fail_attempt(&self, lease: &Lease, code: &str, retryable: bool) -> Result<Job> {
        let mut tx = self.pool.begin().await?;
        let job = lock_owner(&mut tx, lease).await?;
        if job.checkpoint > lease.job.checkpoint {
            tx.commit().await?;
            return Ok(job);
        }
        let seed = (job.id.as_u128() as u64).wrapping_add(job.generation as u64);
        let delay = retry_delay_seconds(&job.frozen.request.retry, job.attempt_count, seed);
        let time_budget: bool = sqlx::query_scalar(
            "SELECT clock_timestamp()+$2::int*interval '1 second'<deadline_at
                AND last_progress_at+$3::int*interval '1 second'>clock_timestamp()
             FROM job WHERE id=$1",
        )
        .bind(job.id)
        .bind(delay as i32)
        .bind(job.frozen.request.retry.progress_timeout_seconds as i32)
        .fetch_one(&mut *tx)
        .await?;
        let may_retry = retryable
            && matches!(
                code,
                "storage_unavailable" | "work_timeout" | "transport" | "rate_limited"
            )
            && job.attempt_count < job.frozen.request.retry.max_attempts
            && time_budget;
        let state = if may_retry { "retry_wait" } else { "failed" };
        let row = sqlx::query(
            "UPDATE job
             SET state=$4,last_error=$5,
                 next_run_at=clock_timestamp()+$6::int*interval '1 second',
                 owner_token=NULL,lease_until=NULL,updated_at=clock_timestamp()
             WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3
               AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()
             RETURNING *",
        )
        .bind(job.id)
        .bind(lease.owner_token)
        .bind(lease.generation)
        .bind(state)
        .bind(code)
        .bind(delay as i32)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            DomainError::new(
                "ownership_lost",
                "failure",
                "lease lost before recording failure",
            )
        })?;
        sqlx::query(
            "UPDATE job_attempt SET ended_at=clock_timestamp(),outcome=$4,error_code=$5
             WHERE job_id=$1 AND generation=$2 AND owner_token=$3 AND ended_at IS NULL",
        )
        .bind(job.id)
        .bind(lease.generation)
        .bind(lease.owner_token)
        .bind(state)
        .bind(code)
        .execute(&mut *tx)
        .await?;
        let job = decode_job(row)?;
        tx.commit().await?;
        Ok(job)
    }
    async fn reap(&self) -> Result<u32> {
        let mut tx = self.pool.begin().await?;
        let rows = sqlx::query(
            "SELECT *,
                CASE WHEN deadline_at<=clock_timestamp() THEN 'total_deadline'
                     WHEN state='running' AND last_progress_at+((retry->>'progress_timeout_seconds')::int)*interval '1 second'<=clock_timestamp() THEN 'stuck_progress'
                     ELSE 'retry_budget_exhausted' END AS failure_reason
             FROM job
             WHERE kind='replay'
               AND state IN ('queued','retry_wait','running')
               AND (deadline_at<=clock_timestamp()
                    OR (state='running' AND last_progress_at+((retry->>'progress_timeout_seconds')::int)*interval '1 second'<=clock_timestamp())
                    OR ((state<>'running' OR lease_until<=clock_timestamp())
                        AND attempt_count>=(retry->>'max_attempts')::int))
             ORDER BY created_at,id FOR UPDATE SKIP LOCKED LIMIT 32",
        )
        .fetch_all(&mut *tx)
        .await?;
        let count = rows.len() as u32;
        for row in rows {
            let reason: String = row.try_get("failure_reason")?;
            let job = decode_job(row)?;
            sqlx::query(
                "UPDATE job SET state='failed',last_error=$3,owner_token=NULL,lease_until=NULL,updated_at=clock_timestamp()
                 WHERE id=$1 AND generation=$2",
            )
            .bind(job.id)
            .bind(job.generation)
            .bind(&reason)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE job_attempt SET ended_at=clock_timestamp(),outcome='failed',error_code=$3
                 WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL",
            )
            .bind(job.id)
            .bind(job.generation)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(count)
    }
}
