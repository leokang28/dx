use crate::{
    application::{error::Result, replay::WorkRepository},
    domain::{
        error::DomainError,
        replay::{Job, Lease},
        snapshot::Snapshot,
    },
    infrastructure::{facts::PgStore, jobs::decode_job, leases::lock_owner, snapshots},
};

impl WorkRepository for PgStore {
    async fn commit_tick(&self, lease: &Lease, index: u32, snapshot: Snapshot) -> Result<Job> {
        snapshot.validate()?;
        let mut tx = self.pool.begin().await?;
        let job = lock_owner(&mut tx, lease).await?;
        let mut expected = job.frozen.request.context.clone();
        expected.as_of = *job.frozen.ticks.get(index as usize).ok_or_else(|| {
            DomainError::new(
                "invalid_checkpoint",
                "checkpoint",
                "tick outside frozen grid",
            )
        })?;
        if snapshot.content.read_context != expected
            || snapshot.content.dataset_hash != job.frozen.dataset_hash
        {
            return Err(DomainError::new(
                "context_conflict",
                "snapshot",
                "snapshot does not belong to this run and tick",
            )
            .into());
        }
        if index > job.checkpoint {
            return Err(DomainError::new(
                "invalid_checkpoint",
                "checkpoint",
                "cannot skip pending ticks",
            )
            .into());
        }
        snapshots::insert(&mut tx, job.id, index as i32, lease.generation, &snapshot).await?;
        if index < job.checkpoint {
            tx.commit().await?;
            return Ok(job);
        }
        let row = sqlx::query(
            "UPDATE job
             SET checkpoint=checkpoint+1,last_progress_at=clock_timestamp(),updated_at=clock_timestamp()
             WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3
               AND checkpoint=$4 AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()
             RETURNING *",
        )
        .bind(job.id)
        .bind(lease.owner_token)
        .bind(lease.generation)
        .bind(index as i32)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            DomainError::new(
                "ownership_lost",
                "checkpoint",
                "lease lost before checkpoint commit",
            )
        })?;
        let job = decode_job(row)?;
        tx.commit().await?;
        Ok(job)
    }
}
