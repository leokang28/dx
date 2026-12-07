use crate::{
    application::{error::Result, replay::FinishRepository},
    domain::{
        error::DomainError,
        replay::{Job, Lease},
    },
    infrastructure::{facts::PgStore, jobs::decode_job, leases::lock_owner},
};
use sqlx::Row;
use std::collections::BTreeMap;

impl FinishRepository for PgStore {
    async fn finish(&self, lease: &Lease) -> Result<Job> {
        let mut tx = self.pool.begin().await?;
        let job = lock_owner(&mut tx, lease).await?;
        if job.checkpoint != job.tick_count {
            return Err(
                DomainError::new("invalid_checkpoint", "finish", "pending work remains").into(),
            );
        }
        let rows = sqlx::query(
            "SELECT as_of,
                    content->>'observation_count' AS observations,
                    content->'quality'->>'status' AS quality,
                    content->'quality'->>'research_blocked' AS blocked
             FROM job_unit_receipt
             WHERE job_id=$1 AND unit_kind='input_snapshot'
             ORDER BY as_of",
        )
        .bind(job.id)
        .fetch_all(&mut *tx)
        .await?;
        let mut actual = Vec::new();
        let mut quality: BTreeMap<String, u32> = BTreeMap::new();
        let mut observations = 0_u64;
        let mut blocked = 0_u32;
        for row in rows {
            actual.push(row.try_get::<chrono::DateTime<chrono::Utc>, _>("as_of")?);
            let count: String = row.try_get("observations")?;
            observations += count.parse::<u32>().map_err(|_| {
                DomainError::new(
                    "invariant_violation",
                    "observation_count",
                    "invalid persisted count",
                )
            })? as u64;
            *quality.entry(row.try_get("quality")?).or_default() += 1;
            if row.try_get::<String, _>("blocked")? == "true" {
                blocked += 1;
            }
        }
        if actual != job.frozen.ticks {
            return Err(DomainError::new(
                "invariant_violation",
                "snapshots",
                "snapshot set differs from frozen grid",
            )
            .into());
        }
        let summary = serde_json::json!({
            "ticks": job.tick_count,
            "quality": quality,
            "observation_count": observations,
            "research_blocked_ticks": blocked
        });
        let row = sqlx::query(
            "UPDATE job
             SET state='succeeded',empty_result=$4,quality_summary=$5,
                 owner_token=NULL,lease_until=NULL,last_error=NULL,updated_at=clock_timestamp()
             WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3
               AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()
             RETURNING *",
        )
        .bind(job.id)
        .bind(lease.owner_token)
        .bind(lease.generation)
        .bind(observations == 0)
        .bind(summary)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            DomainError::new("ownership_lost", "finish", "lease lost before finalization")
        })?;
        sqlx::query(
            "UPDATE job_attempt SET ended_at=clock_timestamp(),outcome='succeeded'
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
