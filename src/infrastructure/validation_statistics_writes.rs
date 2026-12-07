//! Prepared originals outside locks; immutable complete rows in one short owned transaction.
use super::{facts::PgStore, m1_jobs::lock_m1_owner, research_batch_reads::limits};
use crate::{
    application::{
        comparison_samples::size,
        comparison_summary_preparation::budget,
        error::{AppError, Result},
        validation_registered_sources::RegistrationSourceCheck,
        validation_statistics_encoding::VALIDATION_STATISTICS_STORAGE_VERSION,
        validation_statistics_registration::{
            ValidationStatisticsQuery, ValidationStatisticsRegistration,
            ValidationStatisticsRepository, ValidationStatisticsUsage,
            ValidationStatisticsWriteRequest,
        },
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use sqlx::Row;
use std::time::{Duration, Instant};

#[path = "validation_statistics_inserts.rs"]
pub(super) mod inserts;
const SCRATCH: usize = 65536;

pub(super) async fn save(
    store: &PgStore,
    query: ValidationStatisticsWriteRequest<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationStatisticsRegistration> {
    check()?;
    query.lease.job.retry.validate()?;
    if !(1..=300).contains(&query.timeout_seconds)
        || store.comparison_read_meter.is_some()
        || query.previous_usage.reference_visits < query.expected.reference_visits()
    {
        return Err(conflict("validation_statistics_write_scope").into());
    }
    query.previous_usage.validate()?;
    let seconds = query
        .timeout_seconds
        .min(query.lease.job.retry.unit_timeout_seconds);
    let deadline = Instant::now() + Duration::from_secs(seconds.into());
    let bounded = || {
        check()?;
        if Instant::now() < deadline {
            Ok(())
        } else {
            Err(AppError::WorkTimeout)
        }
    };
    let work = Box::pin(save_bounded(store, query, deadline, &bounded));
    tokio::pin!(work);
    let mut tick = tokio::time::interval(Duration::from_millis(25));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            value=&mut work=>{bounded()?;return value;},
            _=tick.tick()=>bounded()?,
        }
    }
}

async fn save_bounded(
    store: &PgStore,
    query: ValidationStatisticsWriteRequest<'_>,
    deadline: Instant,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationStatisticsRegistration> {
    let rules = ValidationRules::baseline();
    let input = query.expected;
    let lease = query.lease;
    let (sources, units, coordination) = input.storage_counts();
    let lease_bytes = size(&lease.job, rules.maximum_request_bytes)?;
    let held = budget(
        rules.maximum_frozen_bytes,
        &[
            query.reserved_bytes,
            input.retained_bytes(),
            lease_bytes,
            lease_bytes,
            lease_bytes,
            lease_bytes,
            lease_bytes,
            lease_bytes,
            SCRATCH,
        ],
    )?;
    // Argument and connection buffers can each retain growth capacity. Preflight before upload.
    let upload = budget(
        rules.maximum_frozen_bytes,
        &[
            input.canonical_bytes(),
            input.canonical_bytes(),
            input.canonical_bytes(),
            input.canonical_bytes(),
        ],
    )?;
    let write_space = budget(rules.maximum_frozen_bytes, &[held, upload])?;
    query.previous_usage.charge(1024, 1, write_space)?;
    check()?;
    let mut tx = store.pool.begin().await?;
    limits(&mut tx).await?;
    let job = lock_m1_owner(&mut tx, lease).await?;
    if job.kind != "research_validation"
        || job.checkpoint != sources
        || job.total_units != sources + 1
        || job.retry != lease.job.retry
        || job.build_fingerprint != lease.job.build_fingerprint
    {
        return Err(conflict("validation_statistics_current_parent").into());
    }
    let actual_job = size(&job, rules.maximum_request_bytes)?;
    let write_space = budget(
        rules.maximum_frozen_bytes,
        &[
            write_space,
            actual_job,
            actual_job,
            actual_job,
            actual_job,
            actual_job,
            actual_job,
        ],
    )?;
    let (protocol, parent): (String, String) =
        sqlx::query_as("SELECT protocol_hash,plan_hash FROM validation_intent WHERE job_id=$1")
            .bind(job.id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| conflict("validation_statistics_parent_intent"))?;
    if protocol != input.protocol_hash() || parent != input.parent_hash() {
        return Err(conflict("validation_statistics_original_parent").into());
    }
    check()?;
    let existing = sqlx::query(inserts::EXISTING)
        .bind(job.id)
        .bind(input.content())
        .fetch_optional(&mut *tx)
        .await?;
    let (previous, receipts, publication_rows, publication_bytes) = if let Some(row) =
        existing.as_ref()
    {
        if row.try_get::<String, _>("storage_version")? != VALIDATION_STATISTICS_STORAGE_VERSION
            || row.try_get::<String, _>("content_hash")? != input.content_hash()
            || row.try_get::<String, _>("plan_hash")? != input.plan_hash()
            || row.try_get::<i32, _>("canonical_bytes")? as usize != input.canonical_bytes()
            || row.try_get::<i32, _>("source_count")? as usize != sources
            || row.try_get::<i32, _>("unit_count")? as usize != units
            || row.try_get::<i32, _>("coordination_units")? as usize != coordination
            || !row.try_get::<bool, _>("body_matches")?
        {
            return Err(conflict("validation_statistics_existing_plan").into());
        }
        let stored = ValidationStatisticsUsage {
            source_bytes: count(row.try_get("source_bytes")?)?,
            reference_visits: count(row.try_get("reference_visits")?)?,
            workspace_peak_bytes: count(i64::from(row.try_get::<i32, _>("workspace_peak_bytes")?))?,
        };
        (
            query.previous_usage.merge(stored)?,
            count(row.try_get("receipts")?)?,
            count(row.try_get("publication_rows")?)?,
            count(row.try_get("publication_bytes")?)?,
        )
    } else {
        (query.previous_usage, 0, 0, 0)
    };
    if receipts > units || publication_rows > units + 2 * sources {
        return Err(conflict("validation_statistics_receipt_inventory").into());
    }
    // Include both owner reads, fixed metadata, and every bounded relational item examined/written.
    let usage = previous.charge(
        budget(
            rules.maximum_source_bytes,
            &[actual_job, actual_job, 1024, publication_bytes],
        )?,
        budget(
            rules.maximum_visits,
            &[sources, units, receipts, publication_rows, 7],
        )?,
        write_space,
    )?;
    check()?;
    if existing.is_none() {
        sqlx::query(inserts::PLAN)
            .bind(job.id)
            .bind(VALIDATION_STATISTICS_STORAGE_VERSION)
            .bind(input.content_hash())
            .bind(input.plan_hash())
            .bind(input.canonical_bytes() as i32)
            .bind(input.content())
            .bind(sources as i32)
            .bind(units as i32)
            .bind(coordination as i32)
            .bind(usage.source_bytes as i64)
            .bind(usage.reference_visits as i64)
            .bind(usage.workspace_peak_bytes as i32)
            .bind(job.generation)
            .bind(lease.owner_token)
            .execute(&mut *tx)
            .await?;
        check()?;
        if sqlx::query(inserts::SOURCES)
            .bind(job.id)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            != sources as u64
        {
            return Err(conflict("validation_statistics_complete_sources").into());
        }
        check()?;
        if sqlx::query(inserts::UNITS)
            .bind(job.id)
            .execute(&mut *tx)
            .await?
            .rows_affected()
            != units as u64
        {
            return Err(conflict("validation_statistics_complete_units").into());
        }
        check()?;
        sqlx::query("SET CONSTRAINTS validation_statistics_plan_complete IMMEDIATE")
            .execute(&mut *tx)
            .await?;
    } else {
        let complete: Option<bool> =
            sqlx::query_scalar(super::validation_statistics_registration::relations::COMPLETE)
                .bind(job.id)
                .fetch_one(&mut *tx)
                .await?;
        if complete != Some(true) {
            return Err(conflict("validation_statistics_relational_body").into());
        }
        if publication_rows > 0 {
            let read_at: chrono::DateTime<chrono::Utc> =
                sqlx::query_scalar("SELECT clock_timestamp()")
                    .fetch_one(&mut *tx)
                    .await?;
            let complete: Option<bool> =
                sqlx::query_scalar(super::validation_statistics_publications::COMPLETE)
                    .bind(job.id)
                    .bind(read_at)
                    .fetch_one(&mut *tx)
                    .await?;
            if complete != Some(true) {
                return Err(conflict("validation_publication_relations").into());
            }
        }
    }
    check()?;
    // Deferred completeness can finish after the lease/deadline: recheck the actual owner last.
    // Reuse the same physical owner/active-attempt check for fresh and duplicate plans.
    // The stored plan may belong to an older generation; it cannot certify today's attempt.
    sqlx::query("SELECT validation_statistics_owner($1,$2,$3)")
        .bind(job.id)
        .bind(job.generation)
        .bind(lease.owner_token)
        .execute(&mut *tx)
        .await?;
    check()?;
    tx.commit().await?;
    drop(existing);
    drop(job);
    // The commit is durable even if this complete response recovery fails or is cancelled.
    // Reuse its original identity and retain the one original deadline in `check`.
    check()?;
    let left = deadline.saturating_duration_since(Instant::now());
    let remaining = (left.as_secs() + u64::from(left.subsec_nanos() != 0)) as u32;
    let reserved = budget(
        rules.maximum_frozen_bytes,
        &[
            query.reserved_bytes,
            lease_bytes,
            lease_bytes,
            lease_bytes,
            lease_bytes,
            lease_bytes,
            lease_bytes,
            input.canonical_bytes(),
            input.canonical_bytes(),
            SCRATCH,
        ],
    )?;
    store
        .validation_statistics_registration(
            ValidationStatisticsQuery {
                protocol_id: lease.job.id,
                expected: input,
                reserved_bytes: reserved,
                previous_source_bytes: usage.source_bytes,
                previous_visits: usage.reference_visits,
                timeout_seconds: remaining.clamp(1, 300),
            },
            check,
        )
        .await
}

fn count(n: i64) -> Result<usize> {
    usize::try_from(n).map_err(|_| conflict("validation_statistics_negative_count").into())
}
