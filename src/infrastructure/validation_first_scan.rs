//! Read only the prior bodies named by the frozen original catalog, without recursion.
use super::super::validation_reservation_scopes::OriginalReservation;
use super::*;
use crate::application::{
    validation_first_record::ValidationFirstPrior,
    validation_history_children::ValidationHistoryChildren,
    validation_preparation_document::{ValidationPreparationDocument, array, string},
    validation_recorded_ledger::ValidationRecordedLedger,
    validation_scan_document::{
        ValidationScanDocument, ValidationScanDocumentContext, ValidationScanDocumentIdentity,
        ValidationScanPrior,
    },
};
use sqlx::postgres::PgRow;
pub(super) async fn read(
    snapshot: &HistorySnapshot<'_>,
    header: &PgRow,
    original: &OriginalReservation,
    ledger: &ValidationRecordedLedger,
    children: &ValidationHistoryChildren,
    check: RegistrationSourceCheck<'_>,
) -> Result<(ValidationFirstScan, Vec<ValidationFirstPrior>)> {
    let meter = &snapshot.meter;
    let id = original.scopes.protocol_id();
    for (field, expected) in [
        ("protocol_hash", original.scopes.protocol_hash()),
        (
            "scope_hash",
            original.scopes.all_test().observation_scope_hash(),
        ),
        ("inventory_hash", original.scopes.content_hash()),
        ("ledger_hash", string(&ledger.content()["content_hash"])?),
    ] {
        if header.try_get::<String, _>(field)? != expected {
            return Err(conflict("validation_first_record_scan_identity").into());
        }
    }
    let body_bytes = count(header.try_get("body_bytes")?)?;
    // Preflight before transferring the large text, again after retaining all prior bodies.
    ValidationPreparationDocument::admit_text(body_bytes, meter.reserved())?;
    let mut prior = Vec::new();
    let mut prior_bytes = 0;
    for source in array(&ledger.content()["sources"])? {
        check()?;
        meter.charge(0, 1)?;
        if source["job_kind"] != "research_validation" {
            continue;
        }
        let old_id = string(&source["job_id"])?
            .parse()
            .map_err(|_| conflict("validation_first_record_prior"))?;
        if old_id == id {
            return Err(conflict("validation_first_record_prior").into());
        }
        let _previous = meter.retain(space(&[prior_bytes, 128])?)?;
        let old =
            read_original(snapshot, old_id, header.try_get("snapshot_read_at")?, check).await?;
        let _original = meter.retain(space(&[
            old.original.retained_bytes(),
            old.scopes.retained_bytes(),
        ])?)?;
        let body = super::super::validation_recorded_ledger::read(
            snapshot,
            &old.original,
            &old.scopes,
            &old.clocks,
            check,
        )
        .await?;
        prior_bytes = space(&[prior_bytes, body.retained_bytes(), 128])?;
        // Current old registration and all retained prior bodies coexist until this iteration ends.
        meter.preflight(body.retained_bytes(), 1)?;
        prior.push(ValidationFirstPrior {
            ledger: body,
            first_evaluation_at: old.clocks.reserved_at(),
        });
    }
    let held_prior = meter.retain(prior_bytes)?;
    let metadata = prior
        .len()
        .checked_mul(128)
        .ok_or_else(|| capacity("validation_first_record_prior"))?;
    meter.preflight(metadata, 1)?;
    let context: Vec<_> = prior
        .iter()
        .map(|p| ValidationScanPrior {
            ledger: &p.ledger,
            first_evaluation_at: p.first_evaluation_at,
        })
        .collect();
    if header.try_get::<String, _>("producer_version")?
        == crate::application::validation_holdout_encoding::VALIDATION_HOLDOUT_PRODUCER_V2
    {
        let _index = meter.retain(directory::index_space(context.len())?)?;
        let index = directory::index(snapshot, &context, check)?;
        directory::verify_original_scans(
            snapshot,
            &index,
            header.try_get("snapshot_read_at")?,
            check,
        )
        .await?;
    }
    let document = read_document(
        snapshot,
        header,
        &original.scopes,
        &original.clocks,
        ValidationScanDocumentContext {
            ledger,
            children,
            prior: &context,
        },
        check,
    )
    .await?;
    drop(context);
    drop(held_prior);
    Ok((
        ValidationFirstScan::Recorded {
            document,
            recorded_at: header.try_get("recorded_at")?,
        },
        prior,
    ))
}

#[path = "validation_scan_directory.rs"]
pub(in crate::infrastructure) mod directory;

// All borrowed ledger/child trees are already retained by the caller. This function
// charges only its reference vector and current scan; no ancestor ledger is copied.
pub(in crate::infrastructure) async fn read_document(
    snapshot: &HistorySnapshot<'_>,
    header: &PgRow,
    scopes: &crate::application::validation_registration_scope::ValidationRegistrationScopes,
    clocks: &crate::application::validation_reservation_scopes::ValidationReservationClocks,
    context: ValidationScanDocumentContext<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationScanDocument> {
    let ValidationScanDocumentContext {
        ledger,
        children,
        prior,
    } = context;
    let meter = &snapshot.meter;
    let id = scopes.protocol_id();
    for (field, expected) in [
        ("protocol_hash", scopes.protocol_hash()),
        ("scope_hash", scopes.all_test().observation_scope_hash()),
        ("inventory_hash", scopes.content_hash()),
        ("ledger_hash", string(&ledger.content()["content_hash"])?),
    ] {
        if header.try_get::<String, _>(field)? != expected {
            return Err(conflict("validation_first_record_scan_identity").into());
        }
    }
    let metadata = prior
        .len()
        .checked_mul(128)
        .ok_or_else(|| capacity("validation_first_record_prior"))?;
    let _references = meter.retain(metadata)?;
    let body_bytes = count(header.try_get("body_bytes")?)?;
    ValidationPreparationDocument::admit_text(body_bytes, meter.reserved())?;
    meter.charge(body_bytes, 1)?;
    check()?;
    let text: String = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query_scalar("SELECT content::text FROM validation_holdout_scan WHERE job_id=$1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?
    };
    if text.len() != body_bytes {
        return Err(conflict("validation_first_record_scan_bytes").into());
    }
    let before = meter.totals()?.1;
    let mut borrowed = space(&[ledger.retained_bytes(), children.retained_bytes(), metadata])?;
    for old in prior {
        borrowed = space(&[borrowed, old.ledger.retained_bytes()])?;
    }
    let reserved = meter
        .reserved()
        .checked_sub(borrowed)
        .ok_or_else(|| conflict("validation_first_record_workspace"))?;
    let document = ValidationScanDocument::decode(
        text,
        ValidationScanDocumentIdentity {
            storage_version: &header.try_get::<String, _>("storage_version")?,
            content_hash: &header.try_get::<String, _>("content_hash")?,
            canonical_bytes: count(i64::from(header.try_get::<i32, _>("canonical_bytes")?))?,
            producer_version: &header.try_get::<String, _>("producer_version")?,
            producer_build_fingerprint: &header
                .try_get::<String, _>("producer_build_fingerprint")?,
            snapshot_revision: header.try_get("snapshot_revision")?,
            snapshot_read_at: header.try_get("snapshot_read_at")?,
            recorded_at: header.try_get("recorded_at")?,
            first_evaluation_at: clocks.reserved_at(),
        },
        ValidationScanDocumentContext {
            ledger,
            children,
            prior,
        },
        reserved,
        before,
        check,
    )?;
    meter.charge(0, document.reference_visits() - before)?;
    let _document = meter.retain(document.retained_bytes())?;
    check()?;
    let valid: bool = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query_scalar(PHYSICAL_RELATIONS)
            .bind(id)
            .fetch_one(&mut **tx)
            .await?
    };
    meter.charge(0, array(&document.content()["child_relations"])?.len())?;
    if !valid {
        return Err(conflict("validation_first_record_child_relation").into());
    }
    if document.content()["version"]
        == crate::application::validation_holdout_encoding::VALIDATION_HOLDOUT_SCAN_V2
    {
        directory::verify_physical_references(
            snapshot,
            id,
            array(&document.content()["prior_scans"])?.len(),
            check,
        )
        .await?;
    }
    verify_child_originals(snapshot, &document, check).await?;
    check()?;
    Ok(document)
}

/// The original catalog hash must still bind the actual child request/input rows. Read
/// each originally present child once with the existing complete registration readers;
/// later-created children are not added and saved diagnostics are never recomputed.
async fn verify_child_originals(
    snapshot: &HistorySnapshot<'_>,
    document: &ValidationScanDocument,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    use crate::application::comparison_runs::ComparisonRepository;
    let meter = &snapshot.meter;
    let rows = array(&document.content()["child_relations"])?;
    let _index = meter.retain(
        rows.len()
            .checked_mul(128)
            .ok_or_else(|| capacity("validation_first_record_child_index"))?,
    )?;
    let mut seen = std::collections::BTreeSet::new();
    for row in rows {
        check()?;
        meter.charge(0, 1 + seen.len().checked_ilog2().unwrap_or(0) as usize)?;
        if row["job_id"].is_null() {
            continue;
        }
        let id: uuid::Uuid = string(&row["job_id"])?
            .parse()
            .map_err(|_| conflict("validation_first_record_child_id"))?;
        if !seen.insert(id) {
            continue;
        }
        let result = if row["kind"] == "research_experiment" {
            Box::pin(snapshot.research_registration(id))
                .await
                .map(|_| ())
        } else {
            Box::pin(snapshot.comparison_registration(id))
                .await
                .map(|_| ())
        };
        result.map_err(|error| {
            if matches!(error, AppError::NotFound) {
                conflict("validation_first_record_child_missing").into()
            } else {
                error
            }
        })?;
    }
    check()
}

// Compare saved relations with original physical identities. Absence is measured only
// against the frozen catalog; transaction-local created_at is NOT commit visibility.
// A later child or publication (including an earlier timestamp) must not rewrite history.
const PHYSICAL_RELATIONS: &str = r#"
SELECT NOT EXISTS (
 SELECT 1 FROM jsonb_array_elements(s.content->'child_relations') r
 LEFT JOIN validation_child_reservation c ON c.job_id=(r->>'protocol_id')::uuid
  AND c.source_ordinal=(r->>'source_index')::int AND c.kind=r->>'kind'
 LEFT JOIN m1_job j ON j.id=(r->>'job_id')::uuid
 LEFT JOIN validation_holdout_start old ON old.job_id=c.job_id AND old.job_id<>s.job_id
 WHERE c.kind IS NULL OR c.intent_key IS DISTINCT FROM r->>'intent_key'
  OR c.reserved_at IS DISTINCT FROM (r->>'original_reserved_at')::timestamptz
  OR old.reserved_at IS DISTINCT FROM (r->>'holdout_reserved_at')::timestamptz
  OR (r->>'job_id' IS NOT NULL AND (j.id IS NULL OR j.kind IS DISTINCT FROM c.kind
      OR j.intent_key IS DISTINCT FROM c.intent_key OR j.created_at IS DISTINCT FROM (r->>'registered_at')::timestamptz))
  OR (r->>'job_id' IS NULL AND EXISTS (
      SELECT 1 FROM validation_exposure_source source JOIN m1_job actual ON actual.id=source.evidence_job_id
      WHERE source.job_id=s.job_id AND actual.kind=c.kind AND actual.intent_key=c.intent_key))
  OR (r->>'first_result_at' IS NOT NULL AND NOT EXISTS (
      SELECT 1 FROM m1_committed_unit u WHERE u.job_id=j.id AND u.ordinal=0
      AND u.committed_at=(r->>'first_result_at')::timestamptz))
) FROM validation_holdout_scan s WHERE s.job_id=$1
"#;
