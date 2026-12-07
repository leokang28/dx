//! Restore the old full ledger at its original cutoff inside the same history snapshot.
use super::validation_history_snapshot::HistorySnapshot;
use crate::{
    application::{
        error::Result,
        history_inputs::capacity,
        validation_preparation_document::ValidationPreparationDocument,
        validation_recorded_ledger::{LedgerContext, LedgerHeader, ValidationRecordedLedger},
        validation_registered_sources::RegistrationSourceCheck,
        validation_registration::ValidationRegistration,
        validation_registration_scope::ValidationRegistrationScopes,
        validation_research_input_history::space,
        validation_reservation_scopes::ValidationReservationClocks,
    },
    domain::state_inputs::conflict,
};
use sqlx::Row;
#[path = "validation_recorded_ledger_sql.rs"]
mod sql;
fn count(n: i64) -> Result<usize> {
    usize::try_from(n).map_err(|_| capacity("validation_recorded_ledger_size").into())
}

pub(super) async fn read(
    snapshot: &HistorySnapshot<'_>,
    original: &ValidationRegistration,
    scopes: &ValidationRegistrationScopes,
    clocks: &ValidationReservationClocks,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationRecordedLedger> {
    check()?;
    let meter = &snapshot.meter;
    let id = scopes.protocol_id();
    let row = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query(sql::SIZES)
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| conflict("validation_recorded_ledger_missing"))?
    };
    let bytes = count(row.try_get("body_bytes")?)?;
    ValidationPreparationDocument::admit_text(bytes, meter.reserved())?;
    let mut counts = [0; 3];
    for (index, field) in ["expected_sources", "expected_uses", "expected_children"]
        .into_iter()
        .enumerate()
    {
        counts[index] = count(i64::from(row.try_get::<i32, _>(field)?))?;
    }
    meter.charge(bytes, 1)?;
    meter.charge(count(row.try_get("relation_bytes")?)?, 0)?;
    meter.charge(count(row.try_get("original_bytes")?)?, counts[0])?;
    for field in ["sources", "uses", "overlaps", "children"] {
        meter.charge(0, count(row.try_get(field)?)?)?;
    }
    let receipts = count(row.try_get("receipts")?)?;
    meter.charge(
        receipts
            .checked_mul(128)
            .ok_or_else(|| capacity("validation_recorded_ledger_receipts"))?,
        receipts,
    )?;
    let root: String = row.try_get("content_hash")?;
    let canonical = count(i64::from(row.try_get::<i32, _>("canonical_bytes")?))?;
    drop(row);
    check()?;
    let text: String = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query_scalar("SELECT content::text FROM validation_holdout_start WHERE job_id=$1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?
    };
    if text.len() != bytes {
        return Err(conflict("validation_recorded_ledger_bytes").into());
    }
    let before = meter.totals()?.1;
    let ledger = ValidationRecordedLedger::decode(
        text,
        LedgerContext {
            protocol_id: id,
            protocol_hash: scopes.protocol_hash(),
            scope_hash: scopes.all_test().observation_scope_hash(),
            inventory_hash: scopes.content_hash(),
            observations: scopes.all_test().observations(),
            children: original.children(),
            checked_through: clocks.reserved_at(),
        },
        LedgerHeader {
            content_hash: &root,
            canonical_bytes: canonical,
            counts,
        },
        space(&[meter.reserved(), bytes, bytes])?,
        before,
        check,
    )?;
    meter.charge(
        0,
        ledger
            .reference_visits()
            .checked_sub(before)
            .ok_or_else(|| conflict("validation_recorded_ledger_prefix"))?,
    )?;
    let _held = meter.retain(ledger.retained_bytes())?;
    for statement in sql::CHECKS {
        check()?;
        let complete = {
            let mut tx = snapshot.tx.lock().await;
            sqlx::query_scalar::<_, bool>(*statement)
                .bind(id)
                .fetch_optional(&mut **tx)
                .await?
                .unwrap_or(false)
        };
        meter.charge(0, 1)?;
        if !complete {
            return Err(conflict("validation_recorded_ledger_physical").into());
        }
    }
    check()?;
    Ok(ledger)
}
