//! Original scan outside locks; parent row then original revision held through commit.
use super::{
    comparison_read_meter::ComparisonReadMeter, facts::PgStore, research_batch_reads::limits,
};
use crate::{
    application::{
        error::{AppError, Result},
        history_inputs::capacity,
        validation_first_assessment::assess_validation_first_record,
        validation_first_evaluation::{
            ValidationFirstAction, ValidationFirstEvaluation, ValidationFirstEvaluationQuery,
            ValidationFirstEvaluationRepository,
        },
        validation_first_record::{ValidationFirstRecordQuery, ValidationFirstRecordRepository},
        validation_history_children::prepare_validation_history_children,
        validation_history_complete::{ValidationHistoryQuery, ValidationHistoryRepository},
        validation_holdout_encoding::{
            ValidationHoldoutEncoding, prepare_validation_holdout_encoding,
        },
        validation_registered_sources::RegistrationSourceCheck,
        validation_registration::{ValidationRegistrationQuery, ValidationRegistrationRepository},
        validation_registration_scope::{
            ValidationRegistrationScopeQuery, ValidationRegistrationScopeRepository,
        },
        validation_research_input_history::space,
        validation_source_history::ValidationSourceHistoryQuery,
    },
    domain::state_inputs::conflict,
};
use sqlx::{Postgres, Row, Transaction};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[path = "validation_first_inserts.rs"]
mod inserts;

impl ValidationFirstEvaluationRepository for PgStore {
    async fn validation_first_evaluation(
        &self,
        query: ValidationFirstEvaluationQuery,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationFirstEvaluation> {
        check()?;
        if !(1..=300).contains(&query.timeout_seconds) || self.comparison_read_meter.is_some() {
            return Err(conflict("validation_first_evaluation_scope").into());
        }
        let deadline = Instant::now() + Duration::from_secs(query.timeout_seconds.into());
        let meter = Arc::new(ComparisonReadMeter::new(
            query.previous_source_bytes,
            query.previous_visits,
            space(&[query.reserved_bytes, 65536])?,
            deadline,
        )?);
        let bounded = || {
            check()?;
            meter.check()
        };
        let work = Box::pin(run(self, &query, &meter, &bounded));
        tokio::pin!(work);
        let mut poll = tokio::time::interval(Duration::from_millis(25));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! { result=&mut work=>return result, _=poll.tick()=>bounded()?, }
        }
    }
}

fn advance(meter: &ComparisonReadMeter, bytes: usize, visits: usize) -> Result<()> {
    let old = meter.totals()?;
    meter.charge(
        bytes
            .checked_sub(old.0)
            .ok_or_else(|| conflict("validation_first_byte_prefix"))?,
        visits
            .checked_sub(old.1)
            .ok_or_else(|| conflict("validation_first_visit_prefix"))?,
    )
}

async fn run(
    store: &PgStore,
    q: &ValidationFirstEvaluationQuery,
    meter: &Arc<ComparisonReadMeter>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationFirstEvaluation> {
    if q.action == ValidationFirstAction::Start {
        meter.charge(8, 1)?;
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM validation_holdout_start WHERE job_id=$1)",
        )
        .bind(q.job_id)
        .fetch_one(&store.pool)
        .await?;
        check()?;
        if !exists && let Some(prepared) = prepare(store, q, meter, check).await? {
            write(store, prepared, meter, check).await?;
        }
    }
    // The write connection and all heavy preparations are released before this read.
    // If this fails after commit, the original record remains durable for the same-job retry.
    check()?;
    let (bytes, visits) = meter.totals()?;
    let record = store
        .validation_first_record(
            ValidationFirstRecordQuery {
                job_id: q.job_id,
                reserved_bytes: meter.reserved(),
                previous_source_bytes: bytes,
                previous_visits: visits,
                timeout_seconds: q.timeout_seconds,
            },
            check,
        )
        .await?;
    advance(meter, record.source_bytes_used(), record.reference_visits())?;
    let assessment =
        assess_validation_first_record(&record, meter.reserved(), meter.totals()?.1, check)?;
    advance(
        meter,
        record.source_bytes_used(),
        assessment.reference_visits(),
    )?;
    check()?;
    Ok(ValidationFirstEvaluation { record, assessment })
}

struct Prepared {
    encoding: ValidationHoldoutEncoding,
    protocol_hash: String,
    inventory_hash: String,
    source_rows: usize,
    observation_rows: usize,
    overlap_rows: usize,
}

async fn prepare(
    store: &PgStore,
    q: &ValidationFirstEvaluationQuery,
    meter: &Arc<ComparisonReadMeter>,
    check: RegistrationSourceCheck<'_>,
) -> Result<Option<Prepared>> {
    let (bytes, visits) = meter.totals()?;
    let original = store
        .validation_registration(
            ValidationRegistrationQuery {
                job_id: q.job_id,
                reserved_bytes: meter.reserved(),
                previous_source_bytes: bytes,
                previous_visits: visits,
                timeout_seconds: q.timeout_seconds,
            },
            check,
        )
        .await?;
    advance(
        meter,
        original.source_bytes_used(),
        original.reference_visits(),
    )?;
    let (bytes, visits) = meter.totals()?;
    let scopes = store
        .validation_registration_scopes(
            ValidationRegistrationScopeQuery {
                registration: &original,
                reserved_bytes: meter.reserved(),
                previous_source_bytes: bytes,
                previous_visits: visits,
                timeout_seconds: q.timeout_seconds,
            },
            check,
        )
        .await?;
    advance(meter, scopes.source_bytes_used(), scopes.reference_visits())?;
    let children = prepare_validation_history_children(
        &original,
        &scopes,
        meter.reserved(),
        meter.totals()?.1,
        check,
    )?;
    advance(meter, meter.totals()?.0, children.reference_visits())?;
    drop(original);
    let (bytes, visits) = meter.totals()?;
    let history = store
        .validation_history(
            ValidationHistoryQuery {
                sources: ValidationSourceHistoryQuery {
                    scopes: &scopes,
                    reserved_bytes: meter.reserved(),
                    previous_source_bytes: bytes,
                    previous_visits: visits,
                    timeout_seconds: q.timeout_seconds,
                },
                children,
            },
            check,
        )
        .await?;
    advance(
        meter,
        history.source_bytes_used(),
        history.reference_visits(),
    )?;
    // Another Start may have committed before this scan's RR snapshot. Restore it,
    // rather than encode the very same first record as its own prior reservation.
    for source in history.original().catalog() {
        check()?;
        meter.charge(0, 1)?;
        if source.job_id() == q.job_id {
            return Ok(None);
        }
    }
    let observation_rows = scopes.sources().iter().try_fold(0usize, |n, s| {
        check()?;
        n.checked_add(s.test().observations().len())
            .ok_or_else(|| AppError::from(capacity("validation_first_rows")))
    })?;
    let overlap_rows = history.uses().iter().try_fold(0usize, |n, u| {
        check()?;
        n.checked_add(u.observations().len())
            .ok_or_else(|| AppError::from(capacity("validation_first_rows")))
    })?;
    let encoding = prepare_validation_holdout_encoding(
        &history,
        &scopes,
        meter.reserved(),
        meter.totals()?.1,
        check,
    )?;
    advance(
        meter,
        history.source_bytes_used(),
        encoding.reference_visits(),
    )?;
    Ok(Some(Prepared {
        encoding,
        protocol_hash: scopes.protocol_hash().into(),
        inventory_hash: scopes.content_hash().into(),
        source_rows: scopes.sources().len(),
        observation_rows,
        overlap_rows,
    }))
}

async fn write(
    store: &PgStore,
    prepared: Prepared,
    meter: &Arc<ComparisonReadMeter>,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let e = &prepared.encoding;
    let workspace = e.admit_write(meter.reserved())?;
    let _held = meter.retain(workspace - meter.reserved())?;
    check()?;
    let mut tx = store.pool.begin().await?;
    limits(&mut tx).await?;
    // Lock order is part of the publication barrier. Check idempotency before revision:
    // this job's own successful Start necessarily advanced that revision by one.
    meter.charge(512, 1)?;
    let parent = sqlx::query("SELECT kind,request_hash,state FROM m1_job WHERE id=$1 FOR UPDATE")
        .bind(e.protocol_id())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
    if parent.try_get::<String, _>("kind")? != "research_validation"
        || parent.try_get::<String, _>("request_hash")? != prepared.protocol_hash
    {
        return Err(conflict("validation_first_parent").into());
    }
    meter.charge(8, 1)?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM validation_holdout_start WHERE job_id=$1)")
            .bind(e.protocol_id())
            .fetch_one(&mut *tx)
            .await?;
    check()?;
    if exists {
        tx.rollback().await?;
        return Ok(());
    }
    if !matches!(
        parent.try_get::<String, _>("state")?.as_str(),
        "queued" | "running" | "retry_wait"
    ) {
        return Err(conflict("validation_first_terminal_without_start").into());
    }
    sqlx::query("SELECT lock_validation_history($1)")
        .bind(e.snapshot_revision())
        .execute(&mut *tx)
        .await?;
    check()?;
    inventory(&mut tx, &prepared, meter, check).await?;
    check()?;
    meter.charge(0, 1)?;
    sqlx::query(inserts::SCAN)
        .bind(e.protocol_id())
        .bind(e.scan())
        .bind(length(e.scan())?)
        .execute(&mut *tx)
        .await?;
    for (sql, rows) in [
        (inserts::EXPOSURE_SOURCES, e.counts()[0]),
        (inserts::USES, e.counts()[1]),
        (inserts::OVERLAPS, prepared.overlap_rows),
        (inserts::CHILDREN, e.counts()[2]),
    ] {
        check()?;
        meter.charge(0, rows)?;
        let actual = sqlx::query(sql)
            .bind(e.protocol_id())
            .bind(e.ledger())
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if actual != rows as u64 {
            return Err(conflict("validation_first_insert_rows").into());
        }
    }
    check()?;
    meter.charge(0, 1)?;
    sqlx::query(inserts::START)
        .bind(e.protocol_id())
        .bind(e.ledger())
        .bind(length(e.ledger())?)
        .bind(e.scan_hash())
        .execute(&mut *tx)
        .await?;
    check()?;
    // Deferred complete-body and version checks run at this commit, under both locks.
    tx.commit().await?;
    Ok(())
}

fn length(text: &str) -> Result<i32> {
    i32::try_from(text.len()).map_err(|_| capacity("validation_first_encoding_bytes").into())
}

async fn inventory(
    tx: &mut Transaction<'_, Postgres>,
    p: &Prepared,
    meter: &ComparisonReadMeter,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let e = &p.encoding;
    meter.charge(64, 1)?;
    let old = sqlx::query("SELECT octet_length(i.content::text)::bigint AS bytes,(i.recorded_at>=j.created_at AND i.recorded_at<=clock_timestamp()) AS clock_ok FROM validation_observation_inventory i JOIN m1_job j ON j.id=i.job_id WHERE i.job_id=$1")
        .bind(e.protocol_id()).fetch_optional(&mut **tx).await?;
    check()?;
    if let Some(old) = old {
        let bytes = usize::try_from(old.try_get::<i64, _>("bytes")?)
            .map_err(|_| capacity("validation_first_inventory_bytes"))?;
        meter.preflight(bytes, 2)?;
        meter.charge(bytes, p.observation_rows + p.source_rows + 1)?;
        // Keep the encoded TEXT argument separate from the reader's cached JSONB contract.
        let complete = super::validation_reservation_scopes::COMPLETE_INVENTORY
            .replace("$4::jsonb", "$4::text::jsonb");
        if !old.try_get::<bool, _>("clock_ok")?
            || !sqlx::query_scalar::<_, bool>(sqlx::AssertSqlSafe(complete.as_str()))
                .bind(e.protocol_id())
                .bind(&p.inventory_hash)
                .bind(length(e.inventory())?)
                .bind(e.inventory())
                .fetch_one(&mut **tx)
                .await?
        {
            return Err(conflict("validation_first_original_inventory").into());
        }
    } else {
        for (sql, rows) in [
            (inserts::SOURCES, p.source_rows),
            (inserts::OBSERVATIONS, p.observation_rows),
        ] {
            check()?;
            meter.charge(0, rows)?;
            let actual = sqlx::query(sql)
                .bind(e.protocol_id())
                .bind(e.inventory())
                .execute(&mut **tx)
                .await?
                .rows_affected();
            if actual != rows as u64 {
                return Err(conflict("validation_first_inventory_rows").into());
            }
        }
        check()?;
        meter.charge(0, 1)?;
        sqlx::query(inserts::INVENTORY)
            .bind(e.protocol_id())
            .bind(e.inventory())
            .bind(length(e.inventory())?)
            .execute(&mut **tx)
            .await?;
    }
    check()
}
