//! Restore a single original reservation; never rescan today's source directory.
use super::{
    comparison_read_meter::ComparisonReadMeter, facts::PgStore,
    validation_history_snapshot::HistorySnapshot, validation_reservation_scopes::read_original,
};
use crate::{
    application::{
        error::{AppError, Result},
        history_inputs::capacity,
        validation_first_record::{
            ValidationFirstRecord, ValidationFirstRecordQuery, ValidationFirstRecordRepository,
            ValidationFirstScan,
        },
        validation_history_children::prepare_validation_history_children,
        validation_registered_sources::RegistrationSourceCheck,
        validation_research_input_history::space,
    },
    domain::state_inputs::conflict,
};
use chrono::{DateTime, Utc};
use sqlx::Row;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
#[path = "validation_first_scan.rs"]
pub(super) mod scan;

impl ValidationFirstRecordRepository for PgStore {
    async fn validation_first_record(
        &self,
        query: ValidationFirstRecordQuery,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationFirstRecord> {
        check()?;
        if !(1..=300).contains(&query.timeout_seconds) || self.comparison_read_meter.is_some() {
            return Err(conflict("validation_first_record_read_scope").into());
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
        let read = Box::pin(async {
            let snapshot =
                HistorySnapshot::begin(&self.pool, meter.clone(), deadline, &bounded).await?;
            let result = read_in(&snapshot, query.job_id, &bounded).await?;
            snapshot.commit().await?;
            bounded()?;
            Ok(result)
        });
        tokio::pin!(read);
        let mut poll = tokio::time::interval(Duration::from_millis(25));
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {result=&mut read=>return result,_=poll.tick()=>bounded()?,}
        }
    }
}
fn count(n: i64) -> Result<usize> {
    usize::try_from(n).map_err(|_| capacity("validation_first_record_size").into())
}
pub(super) async fn read_in(
    snapshot: &HistorySnapshot<'_>,
    id: uuid::Uuid,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationFirstRecord> {
    check()?;
    let meter = &snapshot.meter;
    // This first query fixes the RR view. No comparison against today's history revision.
    let header = read_header(snapshot, id).await?;
    let header_bytes = count(header.try_get("header_bytes")?)?;
    meter.charge(header_bytes, 1)?;
    let _header = meter.retain(header_bytes)?;
    let at: DateTime<Utc> = header.try_get("read_at")?;
    let original = read_original(snapshot, id, at, check).await?;
    let original_bytes = space(&[
        original.original.retained_bytes(),
        original.scopes.retained_bytes(),
    ])?;
    let held_original = meter.retain(original_bytes)?;
    let ledger = super::validation_recorded_ledger::read(
        snapshot,
        &original.original,
        &original.scopes,
        &original.clocks,
        check,
    )
    .await?;
    let held_ledger = meter.retain(ledger.retained_bytes())?;
    let before = meter.totals()?.1;
    let children = prepare_validation_history_children(
        &original.original,
        &original.scopes,
        meter.reserved(),
        before,
        check,
    )?;
    meter.charge(0, children.reference_visits() - before)?;
    let held_children = meter.retain(children.retained_bytes())?;
    let declared: Option<String> = header.try_get("scan_hash")?;
    let actual: Option<String> = header.try_get("content_hash")?;
    let (scan, prior) = match (declared, actual) {
        (None, None) => (ValidationFirstScan::LegacyMissingEvidence, Vec::new()),
        (Some(declared), Some(actual)) if declared == actual => {
            scan::read(snapshot, &header, &original, &ledger, &children, check).await?
        }
        _ => return Err(conflict("validation_first_record_scan_relation").into()),
    };
    // RAII reservations are strictly nested; release them in reverse order.
    drop(held_children);
    drop(held_ledger);
    drop(held_original);
    let mut retained = space(&[
        original_bytes,
        ledger.retained_bytes(),
        children.retained_bytes(),
    ])?;
    for old in &prior {
        check()?;
        retained = space(&[retained, old.ledger.retained_bytes(), 128])?;
    }
    if let ValidationFirstScan::Recorded { document, .. } = &scan {
        retained = space(&[retained, document.retained_bytes()])?;
    }
    meter.preflight(retained, 1)?;
    let (source_bytes, visits) = meter.totals()?;
    check()?;
    Ok(ValidationFirstRecord {
        registration: original.original,
        scopes: original.scopes,
        clocks: original.clocks,
        ledger,
        children,
        scan,
        prior,
        source_bytes,
        visits,
        retained,
    })
}

pub(super) async fn read_header(
    snapshot: &HistorySnapshot<'_>,
    id: uuid::Uuid,
) -> Result<sqlx::postgres::PgRow> {
    Ok({
        let mut tx = snapshot.tx.lock().await;
        sqlx::query("SELECT h.scan_hash,s.content_hash,s.storage_version,s.protocol_hash,s.scope_hash,s.inventory_hash,s.ledger_hash,s.producer_version,s.producer_build_fingerprint,s.snapshot_revision,s.snapshot_read_at,s.recorded_at,s.canonical_bytes,octet_length(s.content::text)::bigint AS body_bytes,(octet_length((to_jsonb(h)-'content')::text)+coalesce(octet_length((to_jsonb(s)-'content')::text),0))::bigint AS header_bytes,clock_timestamp() AS read_at FROM validation_holdout_start h LEFT JOIN validation_holdout_scan s USING(job_id) WHERE h.job_id=$1")
            .bind(id).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?
    })
}
