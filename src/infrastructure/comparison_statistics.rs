//! Bounded encoding before a short, owner-fenced statistics transaction.
use super::{
    facts::PgStore,
    m1_jobs::lock_m1_owner,
    research_batch_reads::limits,
    research_batches::{advance, lost},
};
use crate::{
    application::{
        comparison_runs::ComparisonRegistration,
        comparison_samples::size,
        comparison_statistics_persistence::ComparisonStatisticsRepository,
        comparison_statistics_preparation::PreparedComparisonStatistics,
        comparison_training::ComparisonTraining,
        error::{AppError, Result},
    },
    domain::{
        error::DomainError,
        m1_job::{M1Job, M1Lease},
        state_inputs::conflict,
    },
};
use std::time::{Duration, Instant};

fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete statistics encoding exceeds shared workspace",
    )
}

struct Encoded {
    training: String,
    statistics: String,
    unit: String,
}
impl Encoded {
    fn new(
        registration: &ComparisonRegistration,
        training: &ComparisonTraining,
        statistics: &PreparedComparisonStatistics,
    ) -> Result<Self> {
        statistics.validate_context(registration, training)?;
        let maximum = registration.request().rules.maximum_frozen_bytes;
        let held = size(&(registration, training, statistics), maximum)?;
        let bodies = size(training, maximum)?
            .checked_add(size(statistics, maximum)?)
            .ok_or_else(|| capacity("comparison_statistics_encoding"))?;
        // Original values, both complete encodings and SQLx bind copies coexist.
        let unit_bytes = size(statistics.unit(), maximum)?;
        if bodies
            .checked_mul(2)
            .and_then(|n| n.checked_add(held))
            .and_then(|n| n.checked_add(unit_bytes * 2 + 4096))
            .is_none_or(|n| n > maximum)
        {
            return Err(capacity("comparison_statistics_encoding").into());
        }
        Ok(Self {
            unit: serde_json::to_string(statistics.unit())
                .map_err(|_| conflict("comparison_statistics_unit"))?,
            training: serde_json::to_string(training)
                .map_err(|_| conflict("comparison_training_encoding"))?,
            statistics: serde_json::to_string(statistics)
                .map_err(|_| conflict("comparison_statistics_encoding"))?,
        })
    }
}
impl ComparisonStatisticsRepository for PgStore {
    async fn claim_comparison_statistics(&self, id: uuid::Uuid) -> Result<Option<M1Lease>> {
        self.claim_m1_scope(
            Some(id),
            super::history_lifecycle::ClaimScope::ComparisonStatistics,
        )
        .await
    }

    async fn commit_comparison_statistics(
        &self,
        lease: &M1Lease,
        registration: &ComparisonRegistration,
        training: &ComparisonTraining,
        statistics: &PreparedComparisonStatistics,
    ) -> Result<M1Job> {
        let timeout = Duration::from_secs(registration.request().retry.unit_timeout_seconds.into());
        tokio::time::timeout(
            timeout,
            commit(
                self,
                lease,
                registration,
                training,
                statistics,
                Instant::now() + timeout,
            ),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}
async fn commit(
    store: &PgStore,
    lease: &M1Lease,
    registration: &ComparisonRegistration,
    training: &ComparisonTraining,
    statistics: &PreparedComparisonStatistics,
    deadline: Instant,
) -> Result<M1Job> {
    let ordinal = statistics.unit().ordinal;
    if lease.job.id != registration.job_id() || lease.job.checkpoint != ordinal {
        return Err(conflict("comparison_statistics_checkpoint").into());
    }
    let encoded = Encoded::new(registration, training, statistics)?;
    if Instant::now() >= deadline {
        return Err(AppError::WorkTimeout);
    }
    let mut tx = store.pool.begin().await?;
    limits(&mut tx).await?;
    let mut job = lock_m1_owner(&mut tx, lease).await?;
    if job.kind != "research_comparison" || job.build_fingerprint != crate::BUILD_FINGERPRINT {
        return Err(conflict("comparison_statistics_executor").into());
    }
    let active: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM m1_attempt WHERE job_id=$1 AND generation=$2 AND owner_token=$3 AND ended_at IS NULL)")
        .bind(job.id).bind(job.generation).bind(lease.owner_token).fetch_one(&mut *tx).await?;
    if !active {
        return Err(lost());
    }
    let matches: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM comparison_intent WHERE job_id=$1 AND header_hash=$2 AND header#>>'{plan,build_fingerprint}'=$3 AND header#>'{plan,units}'->$4::int=$5::text::jsonb)")
        .bind(job.id).bind(registration.header().content_hash()).bind(&job.build_fingerprint).bind(ordinal as i32)
        .bind(&encoded.unit)
        .fetch_one(&mut *tx).await?;
    if !matches {
        return Err(conflict("comparison_statistics_registration").into());
    }
    let saved_training: Option<bool> = sqlx::query_scalar("SELECT content_hash=$2 AND content=$3::text::jsonb AND canonical_bytes=$4 FROM comparison_training WHERE job_id=$1")
        .bind(job.id).bind(training.content_hash()).bind(&encoded.training).bind(encoded.training.len() as i32)
        .fetch_optional(&mut *tx).await?;
    if job.checkpoint > ordinal {
        let saved: Option<bool> = sqlx::query_scalar("SELECT content_hash=$3 AND content=$4::text::jsonb AND canonical_bytes=$5 FROM comparison_statistics_batch WHERE job_id=$1 AND ordinal=$2")
            .bind(job.id).bind(ordinal as i32).bind(statistics.content_hash()).bind(&encoded.statistics).bind(encoded.statistics.len() as i32)
            .fetch_optional(&mut *tx).await?;
        if saved_training != Some(true) || saved != Some(true) {
            return Err(conflict("comparison_statistics_retry").into());
        }
        // Validate the physical complete prefix as well as the requested body.
        sqlx::query("SELECT check_comparison_progress($1)")
            .bind(job.id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(job);
    }
    if job.checkpoint != ordinal {
        return Err(lost());
    }
    match saved_training {
        Some(true) => {}
        None if ordinal == 0 => {
            sqlx::query("INSERT INTO comparison_training(job_id,generation,owner_token,header_hash,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7::text::jsonb)")
                .bind(job.id).bind(job.generation).bind(lease.owner_token).bind(registration.header().content_hash())
                .bind(training.content_hash()).bind(encoded.training.len() as i32).bind(&encoded.training).execute(&mut *tx).await?;
        }
        _ => return Err(conflict("comparison_statistics_training").into()),
    }
    sqlx::query("INSERT INTO comparison_statistics_batch(job_id,ordinal,generation,owner_token,sample_count,header_hash,training_hash,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10::text::jsonb)")
        .bind(job.id).bind(ordinal as i32).bind(job.generation).bind(lease.owner_token).bind(statistics.samples() as i32)
        .bind(registration.header().content_hash()).bind(training.content_hash()).bind(statistics.content_hash())
        .bind(encoded.statistics.len() as i32).bind(&encoded.statistics).execute(&mut *tx).await?;
    if Instant::now() >= deadline {
        return Err(AppError::WorkTimeout);
    }
    advance(&mut tx, lease, job.checkpoint, false).await?;
    tx.commit().await?;
    // These are exactly the only public job fields changed by advance(false).
    // Do not turn a successful commit into an error via an extra network read.
    job.checkpoint += 1;
    Ok(job)
}
