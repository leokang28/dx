//! A bounded original page/scan commits under the current parent lock and active attempt.
use super::{facts::PgStore, m1_jobs::lock_m1_owner, research_batch_reads::limits};
use crate::{
    application::{
        comparison_samples::size,
        comparison_summary_preparation::budget,
        error::{AppError, Result},
        validation_input_document::{ValidationStoredInputBody, ValidationStoredInputPage},
        validation_input_publication::ValidationInputWriteKind,
        validation_input_writes::{
            ValidationInputCommit, ValidationInputWriteRepository, ValidationInputWriteRequest,
            scan::ScanPages,
        },
        validation_registered_sources::RegistrationSourceCheck,
        validation_statistics_encoding::VALIDATION_STATISTICS_STORAGE_VERSION,
        validation_statistics_registration::ValidationStatisticsUsage,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use uuid::Uuid;
#[path = "validation_input_write_sql.rs"]
mod sql;
type Tx<'a> = Transaction<'a, Postgres>;

impl ValidationInputWriteRepository for PgStore {
    async fn publish_validation_input(
        &self,
        request: ValidationInputWriteRequest<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationInputCommit> {
        check()?;
        let usage = request.validate()?;
        if self.comparison_read_meter.is_some() {
            return Err(conflict("validation_input_writer_store").into());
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
    usize::try_from(n).map_err(|_| conflict("validation_input_write_count").into())
}
async fn owner(tx: &mut Tx<'_>, r: &ValidationInputWriteRequest<'_>) -> Result<()> {
    sqlx::query("SELECT validation_statistics_owner($1,$2,$3)")
        .bind(r.lease.job.id)
        .bind(r.lease.job.generation)
        .bind(r.lease.owner_token)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
pub(super) async fn relations(tx: &mut Tx<'_>, id: Uuid) -> Result<()> {
    let complete: Option<bool> =
        sqlx::query_scalar(super::validation_statistics_registration::relations::COMPLETE)
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
    let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut **tx)
        .await?;
    let published: Option<bool> =
        sqlx::query_scalar(super::validation_statistics_publications::COMPLETE)
            .bind(id)
            .bind(now)
            .fetch_one(&mut **tx)
            .await?;
    if complete != Some(true) || published != Some(true) {
        return Err(conflict("validation_input_write_relations").into());
    }
    Ok(())
}
async fn save(
    store: &PgStore,
    r: ValidationInputWriteRequest<'_>,
    mut usage: ValidationStatisticsUsage,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationInputCommit> {
    let rules = ValidationRules::baseline();
    let p = r.prepared;
    let e = r.expected;
    let id = p.protocol_id();
    let source = p.source_index() as i32;
    let lease_bytes = size(&r.lease.job, rules.maximum_request_bytes)?;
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
    let upload = budget(
        rules.maximum_frozen_bytes,
        &[
            e.canonical_bytes() * 4,
            p.content().len() * 4,
            p.source_content().len() * 4,
        ],
    )?;
    let mut workspace = budget(rules.maximum_frozen_bytes, &[held, upload])?;
    usage = usage.charge(0, 1, workspace)?;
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
        return Err(conflict("validation_input_write_current_parent").into());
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
        return Err(conflict("validation_input_write_original_plan").into());
    }
    let receipts = count(original.try_get("receipts")?)?;
    let publications = count(original.try_get("publication_rows")?)?;
    if receipts > units || publications > units + 2 * sources {
        return Err(conflict("validation_input_write_prefix_bound").into());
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
    relations(&mut tx, id).await?;
    check()?;
    let existing_source:Option<bool>=sqlx::query_scalar("SELECT to_jsonb(s)-'recorded_at'=$3::text::jsonb FROM validation_evaluation_source s WHERE job_id=$1 AND source_ordinal=$2")
        .bind(id).bind(source).bind(p.source_content()).fetch_optional(&mut *tx).await?;
    match existing_source {
        Some(true) => {}
        Some(false) => return Err(conflict("validation_input_write_original_source").into()),
        None => {
            sqlx::query(sql::SOURCE)
                .bind(p.source_content())
                .execute(&mut *tx)
                .await?;
        }
    }
    check()?;
    match p.kind() {
        ValidationInputWriteKind::Page {
            page_ordinal,
            first_sample,
            samples,
            ..
        } => {
            let existing:Option<(bool,i32)>=sqlx::query_as("SELECT content=$4::text::jsonb AND content_hash=$5 AND canonical_bytes=$6 AND first_sample=$7 AND sample_count=$8 AND comparison_job_id=(SELECT comparison_job_id FROM validation_evaluation_source WHERE job_id=$1 AND source_ordinal=$2),octet_length(content::text) FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=$2 AND ordinal=$3")
                .bind(id).bind(source).bind(*page_ordinal as i32).bind(p.content()).bind(p.content_hash()).bind(p.content().len() as i32).bind(*first_sample as i32).bind(*samples as i32).fetch_optional(&mut *tx).await?;
            if let Some((same, bytes)) = existing {
                usage = usage.charge(count(bytes.into())?, 1, workspace)?;
                if !same {
                    return Err(conflict("validation_input_write_original_page").into());
                }
            } else {
                sqlx::query(sql::PAGE)
                    .bind(id)
                    .bind(source)
                    .bind(*page_ordinal as i32)
                    .bind(*first_sample as i32)
                    .bind(*samples as i32)
                    .bind(p.content_hash())
                    .bind(p.content().len() as i32)
                    .bind(p.content())
                    .execute(&mut *tx)
                    .await?;
            }
        }
        ValidationInputWriteKind::CompleteScan { pages, .. } => {
            usage = verify_scan(&mut tx, &r, *pages, usage, workspace, check).await?;
            let existing:Option<(bool,i32)>=sqlx::query_as("SELECT content=$3::text::jsonb AND content_hash=$4 AND canonical_bytes=$5,octet_length(content::text) FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=$2")
                .bind(id).bind(source).bind(p.content()).bind(p.content_hash()).bind(p.content().len() as i32).fetch_optional(&mut *tx).await?;
            if let Some((same, bytes)) = existing {
                usage = usage.charge(count(bytes.into())?, 1, workspace)?;
                if !same {
                    return Err(conflict("validation_input_write_original_scan").into());
                }
            } else {
                sqlx::query(sql::SCAN)
                    .bind(id)
                    .bind(source)
                    .bind(p.content_hash())
                    .bind(p.content().len() as i32)
                    .bind(p.content())
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    check()?;
    let anchored:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM validation_evaluation_publication_source WHERE job_id=$1 AND source_ordinal=$2)").bind(id).bind(source).fetch_one(&mut *tx).await?;
    if !anchored {
        sqlx::query(sql::ANCHOR)
            .bind(id)
            .bind(source)
            .bind(job.generation)
            .bind(r.lease.owner_token)
            .bind(usage.source_bytes as i64)
            .bind(usage.reference_visits as i64)
            .bind(usage.workspace_peak_bytes as i32)
            .execute(&mut *tx)
            .await?;
    }
    check()?;
    publish(&mut tx, &r, usage, check).await?;
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await?;
    check()?;
    relations(&mut tx, id).await?;
    let result = acknowledgement(&mut tx, &r, usage).await?;
    result.matches(p)?;
    owner(&mut tx, &r).await?;
    check()?;
    tx.commit().await?;
    // The durable commit remains even if this last check or the transport loses the response.
    check()?;
    Ok(result)
}

async fn verify_scan(
    tx: &mut Tx<'_>,
    r: &ValidationInputWriteRequest<'_>,
    pages: usize,
    mut usage: ValidationStatisticsUsage,
    workspace: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationStatisticsUsage> {
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=$2",
    )
    .bind(r.prepared.protocol_id())
    .bind(r.prepared.source_index() as i32)
    .fetch_one(&mut **tx)
    .await?;
    if count(n)? != pages {
        return Err(conflict("validation_input_write_complete_pages").into());
    }
    let visits = AtomicUsize::new(usage.reference_visits);
    let verify = || {
        check()?;
        visits
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                n.checked_add(1)
                    .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
            })
            .map_err(|_| {
                crate::application::history_inputs::capacity("validation_input_scan_visits")
            })?;
        Ok(())
    };
    let mut scan = ScanPages::new(r.prepared, workspace, &verify)?;
    usage = usage.charge(
        0,
        0,
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[workspace, scan.retained_bytes(), 65536],
        )?,
    )?;
    for ordinal in 0..pages {
        verify()?;
        let bytes:i32=sqlx::query_scalar("SELECT octet_length(content::text) FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=$2 AND ordinal=$3")
            .bind(r.prepared.protocol_id()).bind(r.prepared.source_index() as i32).bind(ordinal as i32).fetch_optional(&mut **tx).await?.ok_or_else(||conflict("validation_input_write_page_gap"))?;
        let bytes = count(bytes.into())?;
        let fetch_space = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[workspace, scan.retained_bytes(), bytes, bytes, 65536],
        )?;
        usage = usage.charge(bytes, 0, fetch_space)?;
        let row=sqlx::query("SELECT comparison_job_id,first_sample,sample_count,content_hash,canonical_bytes,content::text AS content FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=$2 AND ordinal=$3")
            .bind(r.prepared.protocol_id()).bind(r.prepared.source_index() as i32).bind(ordinal as i32).fetch_one(&mut **tx).await?;
        let content: String = row.try_get("content")?;
        let hash: String = row.try_get("content_hash")?;
        if content.len() != bytes {
            return Err(conflict("validation_input_scan_page_bytes").into());
        }
        let peak = scan.accept(
            &ValidationStoredInputPage {
                body: ValidationStoredInputBody {
                    protocol_id: r.prepared.protocol_id(),
                    source_index: r.prepared.source_index(),
                    content_hash: &hash,
                    canonical_bytes: count(i64::from(row.try_get::<i32, _>("canonical_bytes")?))?,
                    content: &content,
                },
                comparison_job_id: row.try_get("comparison_job_id")?,
                ordinal,
                first_sample: count(i64::from(row.try_get::<i32, _>("first_sample")?))?,
                sample_count: count(i64::from(row.try_get::<i32, _>("sample_count")?))?,
            },
            budget(
                ValidationRules::baseline().maximum_frozen_bytes,
                &[workspace, bytes],
            )?,
            &verify,
        )?;
        usage = usage.charge(0, 0, peak)?;
    }
    scan.finish(&verify)?;
    usage.reference_visits = visits.load(Ordering::SeqCst);
    usage.validate()?;
    Ok(usage)
}

async fn publish(
    tx: &mut Tx<'_>,
    r: &ValidationInputWriteRequest<'_>,
    usage: ValidationStatisticsUsage,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let p = r.prepared;
    let id = p.protocol_id();
    let s = p.source_index() as i32;
    let generation = r.lease.job.generation;
    let owner = r.lease.owner_token;
    match p.kind() {
        ValidationInputWriteKind::Page {
            unit_ordinal,
            unit_hash,
            page_ordinal,
            ..
        } => {
            let existing:Option<bool>=sqlx::query_scalar("SELECT unit_ordinal=$4 AND unit_hash=$5 AND content_hash=$6 FROM validation_evaluation_page_publication WHERE job_id=$1 AND source_ordinal=$2 AND page_ordinal=$3")
                .bind(id).bind(s).bind(*page_ordinal as i32).bind(*unit_ordinal as i32).bind(unit_hash).bind(p.content_hash()).fetch_optional(&mut **tx).await?;
            if let Some(same) = existing {
                if !same {
                    return Err(conflict("validation_input_write_existing_page_publication").into());
                }
                return check();
            }
            let receipt:Option<bool>=sqlx::query_scalar("SELECT unit_hash=$3 AND result_hash=$4 AND generation=$5 AND owner_token=$6 FROM validation_statistics_receipt WHERE job_id=$1 AND ordinal=$2")
                .bind(id).bind(*unit_ordinal as i32).bind(unit_hash).bind(p.content_hash()).bind(generation).bind(owner).fetch_optional(&mut **tx).await?;
            if let Some(same) = receipt {
                if !same {
                    return Err(conflict("validation_input_write_legacy_receipt_owner").into());
                }
            } else {
                sqlx::query(sql::RECEIPT)
                    .bind(id)
                    .bind(*unit_ordinal as i32)
                    .bind(unit_hash)
                    .bind(p.content_hash())
                    .bind(generation)
                    .bind(owner)
                    .bind(usage.source_bytes as i64)
                    .bind(usage.reference_visits as i64)
                    .bind(usage.workspace_peak_bytes as i32)
                    .execute(&mut **tx)
                    .await?;
            }
            check()?;
            sqlx::query(sql::PAGE_PUBLICATION)
                .bind(id)
                .bind(s)
                .bind(*page_ordinal as i32)
                .bind(*unit_ordinal as i32)
                .bind(unit_hash)
                .bind(p.content_hash())
                .bind(generation)
                .bind(owner)
                .execute(&mut **tx)
                .await?;
        }
        ValidationInputWriteKind::CompleteScan { .. } => {
            let exists:Option<bool>=sqlx::query_scalar("SELECT content_hash=$3 FROM validation_evaluation_scan_publication WHERE job_id=$1 AND source_ordinal=$2").bind(id).bind(s).bind(p.content_hash()).fetch_optional(&mut **tx).await?;
            if let Some(same) = exists {
                if !same {
                    return Err(conflict("validation_input_write_existing_scan_publication").into());
                }
                return check();
            }
            sqlx::query(sql::SCAN_PUBLICATION)
                .bind(id)
                .bind(s)
                .bind(p.content_hash())
                .bind(generation)
                .bind(owner)
                .bind(usage.source_bytes as i64)
                .bind(usage.reference_visits as i64)
                .bind(usage.workspace_peak_bytes as i32)
                .execute(&mut **tx)
                .await?;
        }
    }
    check()
}
async fn acknowledgement(
    tx: &mut Tx<'_>,
    r: &ValidationInputWriteRequest<'_>,
    usage: ValidationStatisticsUsage,
) -> Result<ValidationInputCommit> {
    let p = r.prepared;
    let (unit, page, row) = match p.kind() {
        ValidationInputWriteKind::Page {
            unit_ordinal,
            page_ordinal,
            ..
        } => {
            let row=sqlx::query("SELECT v.content_hash,v.generation,v.recorded_at AS published_at,b.recorded_at AS saved_at FROM validation_evaluation_page_publication v JOIN validation_evaluation_page b ON (b.job_id,b.source_ordinal,b.ordinal)=(v.job_id,v.source_ordinal,v.page_ordinal) WHERE v.job_id=$1 AND v.source_ordinal=$2 AND v.page_ordinal=$3")
                .bind(p.protocol_id()).bind(p.source_index() as i32).bind(*page_ordinal as i32).fetch_one(&mut **tx).await?;
            (Some(*unit_ordinal), Some(*page_ordinal), row)
        }
        ValidationInputWriteKind::CompleteScan { .. } => {
            let row=sqlx::query("SELECT v.content_hash,v.generation,v.recorded_at AS published_at,b.recorded_at AS saved_at FROM validation_evaluation_scan_publication v JOIN validation_evaluation_scan b USING(job_id,source_ordinal) WHERE v.job_id=$1 AND v.source_ordinal=$2")
                .bind(p.protocol_id()).bind(p.source_index() as i32).fetch_one(&mut **tx).await?;
            (None, None, row)
        }
    };
    Ok(ValidationInputCommit {
        protocol_id: p.protocol_id(),
        source_index: p.source_index(),
        unit_ordinal: unit,
        page_ordinal: page,
        content_hash: row.try_get("content_hash")?,
        generation: row.try_get("generation")?,
        saved_at: row.try_get("saved_at")?,
        published_at: row.try_get("published_at")?,
        usage,
    })
}
