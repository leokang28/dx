//! One complete Calibration and receipt under the original parent's current owner lock.
use super::{facts::PgStore, m1_jobs::lock_m1_owner, research_batch_reads::limits};
use crate::{
    application::{
        comparison_samples::size,
        comparison_summary_preparation::budget,
        error::{AppError, Result},
        validation_calibration_writes::{
            ValidationCalibrationCommit, ValidationCalibrationWriteRepository,
            ValidationCalibrationWriteRequest, verify_original_input,
        },
        validation_input_document::{InputDocumentKind, ValidationStoredInputBody},
        validation_preparation_encoding::encode,
        validation_registered_sources::RegistrationSourceCheck,
        validation_statistics_encoding::VALIDATION_STATISTICS_STORAGE_VERSION,
        validation_statistics_registration::ValidationStatisticsUsage,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use sqlx::{Postgres, Row, Transaction, postgres::PgRow};
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
#[path = "validation_calibration_write_sql.rs"]
pub(super) mod sql;
type Tx<'a> = Transaction<'a, Postgres>;

impl ValidationCalibrationWriteRepository for PgStore {
    async fn publish_validation_calibration(
        &self,
        request: ValidationCalibrationWriteRequest<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationCalibrationCommit> {
        check()?;
        let usage = request.validate()?;
        if self.comparison_read_meter.is_some() {
            return Err(conflict("validation_calibration_writer_store").into());
        }
        let deadline = Instant::now()
            + Duration::from_secs(
                request
                    .timeout_seconds
                    .min(request.lease.job.retry.unit_timeout_seconds)
                    .into(),
            );
        let bounded = || {
            check()?;
            if Instant::now() >= deadline {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        };
        let work = Box::pin(save(self, request, usage, &bounded));
        tokio::pin!(work);
        let mut tick = tokio::time::interval(Duration::from_millis(25));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {r=&mut work=>{bounded()?;return r;},_=tick.tick()=>bounded()?,}
        }
    }
}
fn count(n: i64) -> Result<usize> {
    usize::try_from(n).map_err(|_| conflict("validation_calibration_write_count").into())
}
async fn owner(tx: &mut Tx<'_>, r: &ValidationCalibrationWriteRequest<'_>) -> Result<()> {
    sqlx::query("SELECT validation_statistics_owner($1,$2,$3)")
        .bind(r.lease.job.id)
        .bind(r.lease.job.generation)
        .bind(r.lease.owner_token)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
async fn existing(
    tx: &mut Tx<'_>,
    r: &ValidationCalibrationWriteRequest<'_>,
    body: &str,
) -> Result<Option<PgRow>> {
    Ok(sqlx::query(sql::EXISTING)
        .bind(r.prepared.protocol_id())
        .bind(r.prepared.source_index() as i32)
        .bind(r.prepared.unit_ordinal() as i32)
        .bind(body)
        .bind(body.len() as i32)
        .bind(r.lease.job.generation)
        .fetch_optional(&mut **tx)
        .await?)
}
fn matches(row: &PgRow) -> Result<()> {
    if row.try_get::<Option<bool>, _>("matches")? != Some(true) {
        return Err(conflict("validation_calibration_write_existing").into());
    }
    Ok(())
}

async fn save(
    store: &PgStore,
    r: ValidationCalibrationWriteRequest<'_>,
    mut usage: ValidationStatisticsUsage,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationCalibrationCommit> {
    let rules = ValidationRules::baseline();
    let p = r.prepared;
    let e = r.expected;
    let id = p.protocol_id();
    let source = p.source_index() as i32;
    let lease_bytes = size(&r.lease.job, rules.maximum_request_bytes)?;
    let canonical = size(p, rules.maximum_frozen_bytes)?;
    // Complete serialization is admitted before allocation and before taking write locks.
    let held = budget(
        rules.maximum_frozen_bytes,
        &[
            r.reserved_bytes,
            e.retained_bytes(),
            p.retained_bytes(),
            lease_bytes * 6,
            65536,
        ],
    )?;
    let mut workspace = budget(
        rules.maximum_frozen_bytes,
        &[held, e.canonical_bytes() * 4, canonical * 5],
    )?;
    usage = usage.charge(0, 1, workspace)?;
    let body = encode(p, canonical, check)?;
    check()?;
    let mut tx = store.pool.begin().await?;
    limits(&mut tx).await?;
    let job = lock_m1_owner(&mut tx, r.lease).await?;
    if job.kind != "research_validation"
        || job.checkpoint != e.storage_counts().0
        || job.total_units != e.storage_counts().0 + 1
        || job.retry != r.lease.job.retry
        || job.build_fingerprint != r.lease.job.build_fingerprint
    {
        return Err(conflict("validation_calibration_write_current_parent").into());
    }
    owner(&mut tx, &r).await?;
    check()?;
    workspace = budget(
        rules.maximum_frozen_bytes,
        &[workspace, size(&job, rules.maximum_request_bytes)? * 6],
    )?;
    let original = sqlx::query(super::validation_statistics_writes::inserts::EXISTING)
        .bind(id)
        .bind(e.content())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
    let (sources, units, coordination) = e.storage_counts();
    if original.try_get::<String, _>("storage_version")? != VALIDATION_STATISTICS_STORAGE_VERSION
        || original.try_get::<String, _>("content_hash")? != e.content_hash()
        || original.try_get::<String, _>("plan_hash")? != e.plan_hash()
        || original.try_get::<i32, _>("canonical_bytes")? as usize != e.canonical_bytes()
        || original.try_get::<i32, _>("source_count")? as usize != sources
        || original.try_get::<i32, _>("unit_count")? as usize != units
        || original.try_get::<i32, _>("coordination_units")? as usize != coordination
        || !original.try_get::<bool, _>("body_matches")?
    {
        return Err(conflict("validation_calibration_write_original_plan").into());
    }
    let receipts = count(original.try_get("receipts")?)?;
    let publications = count(original.try_get("publication_rows")?)?;
    if receipts > units || publications > units + 2 * sources {
        return Err(conflict("validation_calibration_write_prefix_bound").into());
    }
    usage = usage.merge(ValidationStatisticsUsage {
        source_bytes: count(original.try_get("source_bytes")?)?,
        reference_visits: count(original.try_get("reference_visits")?)?,
        workspace_peak_bytes: count(i64::from(
            original.try_get::<i32, _>("workspace_peak_bytes")?,
        ))?,
    })?;
    usage = usage.charge(
        budget(
            rules.maximum_source_bytes,
            &[
                lease_bytes * 2,
                e.canonical_bytes(),
                count(original.try_get("publication_bytes")?)?,
                65536,
            ],
        )?,
        sources + units + receipts + publications + 32,
        workspace,
    )?;
    drop(original);
    super::validation_input_writes::relations(&mut tx, id).await?;
    let prefix:bool=sqlx::query_scalar("SELECT count(*)=$2 AND coalesce(max(ordinal),-1)=$2-1 FROM validation_statistics_receipt WHERE job_id=$1")
        .bind(id).bind(receipts as i64).fetch_one(&mut *tx).await?;
    if !prefix {
        return Err(conflict("validation_calibration_write_prefix").into());
    }
    check()?;
    let input = sqlx::query(sql::INPUT)
        .bind(id)
        .bind(source)
        .bind(&body)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| conflict("validation_calibration_write_input"))?;
    if input.try_get::<Option<bool>, _>("matches")? != Some(true) {
        return Err(conflict("validation_calibration_write_input").into());
    }
    usage = usage.charge(
        count(input.try_get("metadata_bytes")?)?,
        p.pages().len() * 4 + 8,
        workspace,
    )?;
    drop(input);
    // Validate one bounded raw page at a time, including same-root body corruption.
    usage = original_inputs(&mut tx, &r, usage, workspace, check).await?;
    let stored = existing(&mut tx, &r, &body).await?;
    if let Some(ref row) = stored {
        matches(row)?;
        usage = usage.charge(
            count(row.try_get("body_bytes")?)?,
            p.pages().len() + 4,
            workspace,
        )?;
    } else {
        // A prior structural receipt is not a typed Calibration publication, even with its hash.
        if receipts != p.unit_ordinal() {
            return Err(conflict("validation_calibration_write_next_unit").into());
        }
        let anchored:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM validation_calibration_source WHERE job_id=$1 AND source_ordinal=$2)")
            .bind(id).bind(source).fetch_one(&mut *tx).await?;
        if !anchored {
            sqlx::query(sql::ANCHOR)
                .bind(id)
                .bind(source)
                .bind(job.generation)
                .bind(r.lease.owner_token)
                .execute(&mut *tx)
                .await?;
        }
        check()?;
        let inserted = sqlx::query(sql::BODY)
            .bind(id)
            .bind(source)
            .bind(p.unit_ordinal() as i32)
            .bind(&body)
            .bind(canonical as i32)
            .bind(job.generation)
            .bind(r.lease.owner_token)
            .execute(&mut *tx)
            .await?;
        if inserted.rows_affected() != 1 {
            return Err(conflict("validation_calibration_write_body").into());
        }
        check()?;
        let pages = sqlx::query(sql::PAGES)
            .bind(id)
            .bind(source)
            .bind(p.unit_ordinal() as i32)
            .execute(&mut *tx)
            .await?;
        if pages.rows_affected() != p.pages().len() as u64 {
            return Err(conflict("validation_calibration_write_pages").into());
        }
        // Include the final acknowledgement body/relations before freezing the durable receipt.
        usage = usage.charge(canonical * 2, p.pages().len() + 8, workspace)?;
        check()?;
        sqlx::query(sql::RECEIPT)
            .bind(id)
            .bind(p.unit_ordinal() as i32)
            .bind(p.unit_hash())
            .bind(p.content_hash())
            .bind(job.generation)
            .bind(r.lease.owner_token)
            .bind(usage.source_bytes as i64)
            .bind(usage.reference_visits as i64)
            .bind(usage.workspace_peak_bytes as i32)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await?;
    check()?;
    let row = match stored {
        Some(row) => row,
        None => existing(&mut tx, &r, &body)
            .await?
            .ok_or_else(|| conflict("validation_calibration_write_missing_commit"))?,
    };
    matches(&row)?;
    let result = ValidationCalibrationCommit {
        protocol_id: id,
        source_index: p.source_index(),
        component: p.component(),
        unit_ordinal: p.unit_ordinal(),
        content_hash: row.try_get("content_hash")?,
        generation: row.try_get("generation")?,
        saved_at: row.try_get("saved_at")?,
        committed_at: row.try_get("committed_at")?,
        usage,
    };
    result.matches(p)?;
    owner(&mut tx, &r).await?;
    check()?;
    tx.commit().await?;
    check()?;
    Ok(result)
}

async fn original_inputs(
    tx: &mut Tx<'_>,
    r: &ValidationCalibrationWriteRequest<'_>,
    mut usage: ValidationStatisticsUsage,
    workspace: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationStatisticsUsage> {
    let visits = AtomicUsize::new(usage.reference_visits);
    let verify = || {
        check()?;
        visits
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                n.checked_add(1)
                    .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
            })
            .map_err(|_| {
                crate::application::history_inputs::capacity("validation_calibration_write_visits")
            })?;
        Ok(())
    };
    let p = r.prepared;
    for ordinal in 0..=p.pages().len() {
        verify()?;
        let (measure, fetch, hash, kind) = if let Some(page) = p.pages().get(ordinal) {
            (
                "SELECT octet_length(content::text) FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=$2 AND ordinal=$3",
                "SELECT content_hash,canonical_bytes,content::text AS content FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=$2 AND ordinal=$3",
                page.content_hash.as_str(),
                InputDocumentKind::Page,
            )
        } else {
            (
                "SELECT octet_length(content::text) FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=$2 AND $3::int>=0",
                "SELECT content_hash,canonical_bytes,content::text AS content FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=$2 AND $3::int>=0",
                p.input().scan_hash(),
                InputDocumentKind::Scan,
            )
        };
        let bytes: i32 = sqlx::query_scalar(sqlx::AssertSqlSafe(measure))
            .bind(p.protocol_id())
            .bind(p.source_index() as i32)
            .bind(ordinal as i32)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| conflict("validation_calibration_write_original_gap"))?;
        let bytes = count(bytes.into())?;
        let space = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[workspace, bytes, bytes, 65536],
        )?;
        usage = usage.charge(bytes, 0, space)?;
        let row = sqlx::query(sqlx::AssertSqlSafe(fetch))
            .bind(p.protocol_id())
            .bind(p.source_index() as i32)
            .bind(ordinal as i32)
            .fetch_one(&mut **tx)
            .await?;
        let content: String = row.try_get("content")?;
        let saved_hash: String = row.try_get("content_hash")?;
        if content.len() != bytes {
            return Err(conflict("validation_calibration_write_original_size").into());
        }
        let peak = verify_original_input(
            &ValidationStoredInputBody {
                protocol_id: p.protocol_id(),
                source_index: p.source_index(),
                content_hash: &saved_hash,
                canonical_bytes: count(i64::from(row.try_get::<i32, _>("canonical_bytes")?))?,
                content: &content,
            },
            hash,
            workspace,
            kind,
            &verify,
        )?;
        usage = usage.charge(0, 0, peak)?;
    }
    usage.reference_visits = visits.load(Ordering::SeqCst);
    usage.validate()?;
    Ok(usage)
}
