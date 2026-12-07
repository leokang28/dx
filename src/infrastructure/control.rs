use crate::{
    application::{
        error::{AppError, Result},
        replay::ControlRepository,
    },
    domain::{
        error::DomainError,
        replay::{Job, Lease},
    },
    infrastructure::{facts::PgStore, jobs::decode_job, leases::lock_owner},
};
use uuid::Uuid;

impl ControlRepository for PgStore {
    async fn cancel(&self, id: Uuid, expected_generation: i64) -> Result<Job> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query("SELECT * FROM job WHERE id=$1 AND kind='replay' FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AppError::NotFound)?;
        let job = decode_job(row)?;
        if matches!(job.state.as_str(), "succeeded" | "failed" | "cancelled") {
            tx.commit().await?;
            return Ok(job);
        }
        if job.generation != expected_generation {
            return Err(DomainError::new(
                "context_conflict",
                "generation",
                "job ownership changed; refresh status",
            )
            .into());
        }
        let row = sqlx::query(
            "UPDATE job SET state='cancelled',owner_token=NULL,lease_until=NULL,last_error='cancelled',updated_at=clock_timestamp()
             WHERE id=$1 AND generation=$2 RETURNING *",
        )
        .bind(id)
        .bind(expected_generation)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE job_attempt SET ended_at=clock_timestamp(),outcome='cancelled',error_code='cancelled'
             WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL",
        )
        .bind(id)
        .bind(expected_generation)
        .execute(&mut *tx)
        .await?;
        let job = decode_job(row)?;
        tx.commit().await?;
        Ok(job)
    }
    async fn release(&self, lease: &Lease) -> Result<Job> {
        let mut tx = self.pool.begin().await?;
        let job = lock_owner(&mut tx, lease).await?;
        let row = sqlx::query(
            "UPDATE job SET state='retry_wait',owner_token=NULL,lease_until=NULL,next_run_at=clock_timestamp(),updated_at=clock_timestamp()
             WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3
               AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()
             RETURNING *",
        )
        .bind(job.id)
        .bind(lease.owner_token)
        .bind(lease.generation)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| DomainError::new("ownership_lost", "release", "lease lost before release"))?;
        sqlx::query(
            "UPDATE job_attempt SET ended_at=clock_timestamp(),outcome='released'
             WHERE job_id=$1 AND generation=$2 AND owner_token=$3 AND ended_at IS NULL",
        )
        .bind(job.id)
        .bind(lease.generation)
        .bind(lease.owner_token)
        .execute(&mut *tx)
        .await?;
        let job = decode_job(row)?;
        tx.commit().await?;
        Ok(job)
    }
}
