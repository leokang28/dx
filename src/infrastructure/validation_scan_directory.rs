//! Flat original directory: borrow each already verified ledger, read each scan once.
use super::*;
use crate::application::validation_preparation_document::string;
use std::collections::BTreeMap;
use uuid::Uuid;

pub(in crate::infrastructure) fn index_space(count: usize) -> Result<usize> {
    space(&[
        count
            .checked_mul(512)
            .ok_or_else(|| capacity("validation_scan_directory"))?,
        4096,
    ])
}
pub(in crate::infrastructure) fn index<'a>(
    snapshot: &HistorySnapshot<'_>,
    entries: &[ValidationScanPrior<'a>],
    check: RegistrationSourceCheck<'_>,
) -> Result<BTreeMap<Uuid, ValidationScanPrior<'a>>> {
    let mut index = BTreeMap::new();
    for old in entries {
        check()?;
        snapshot
            .meter
            .charge(0, 2 + entries.len().checked_ilog2().unwrap_or(0) as usize)?;
        let id = string(&old.ledger.content()["identity"]["protocol_id"])?
            .parse()
            .map_err(|_| conflict("validation_scan_directory"))?;
        if index
            .insert(
                id,
                ValidationScanPrior {
                    ledger: old.ledger,
                    first_evaluation_at: old.first_evaluation_at,
                },
            )
            .is_some()
        {
            return Err(conflict("validation_scan_directory").into());
        }
    }
    Ok(index)
}

pub(in crate::infrastructure) fn select<'a>(
    snapshot: &HistorySnapshot<'_>,
    ledger: &ValidationRecordedLedger,
    index: &BTreeMap<Uuid, ValidationScanPrior<'a>>,
    check: RegistrationSourceCheck<'_>,
) -> Result<Vec<ValidationScanPrior<'a>>> {
    let mut selected = Vec::new();
    for source in array(&ledger.content()["sources"])? {
        check()?;
        snapshot
            .meter
            .charge(0, 1 + index.len().checked_ilog2().unwrap_or(0) as usize)?;
        if source["job_kind"] != "research_validation" {
            continue;
        }
        let id = string(&source["job_id"])?
            .parse()
            .map_err(|_| conflict("validation_scan_directory"))?;
        let old = index
            .get(&id)
            .ok_or_else(|| conflict("validation_scan_directory_not_closed"))?;
        if source["job_id"] == ledger.content()["identity"]["protocol_id"] {
            return Err(conflict("validation_scan_directory_self").into());
        }
        snapshot.meter.preflight(
            (selected.len() + 1)
                .checked_mul(128)
                .ok_or_else(|| capacity("validation_scan_directory"))?,
            1,
        )?;
        selected.push(ValidationScanPrior {
            ledger: old.ledger,
            first_evaluation_at: old.first_evaluation_at,
        });
    }
    Ok(selected)
}

pub(in crate::infrastructure) async fn read_stored(
    snapshot: &HistorySnapshot<'_>,
    original: &crate::application::validation_reservation_scopes::ValidationPriorReservationScope,
    index: &BTreeMap<Uuid, ValidationScanPrior<'_>>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationFirstScan> {
    let header = super::super::read_header(snapshot, original.job_id()).await?;
    let bytes = count(header.try_get("header_bytes")?)?;
    snapshot.meter.charge(bytes, 1)?;
    let _header = snapshot.meter.retain(bytes)?;
    read_with_header(
        snapshot,
        &header,
        OriginalScan {
            scopes: original.scopes(),
            clocks: original.clocks(),
            ledger: original.recorded_ledger(),
            children: original.children(),
        },
        index,
        check,
    )
    .await
}

struct OriginalScan<'a> {
    scopes: &'a crate::application::validation_registration_scope::ValidationRegistrationScopes,
    clocks: &'a crate::application::validation_reservation_scopes::ValidationReservationClocks,
    ledger: &'a ValidationRecordedLedger,
    children: &'a ValidationHistoryChildren,
}
async fn read_with_header(
    snapshot: &HistorySnapshot<'_>,
    header: &PgRow,
    original: OriginalScan<'_>,
    index: &BTreeMap<Uuid, ValidationScanPrior<'_>>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationFirstScan> {
    let OriginalScan {
        scopes,
        clocks,
        ledger,
        children,
    } = original;
    let declared: Option<String> = header.try_get("scan_hash")?;
    let actual: Option<String> = header.try_get("content_hash")?;
    match (declared, actual) {
        (None, None) => Ok(ValidationFirstScan::LegacyMissingEvidence),
        (Some(declared), Some(actual)) if declared == actual => {
            let prior = select(snapshot, ledger, index, check)?;
            let document = read_document(
                snapshot,
                header,
                scopes,
                clocks,
                ValidationScanDocumentContext {
                    ledger,
                    children,
                    prior: &prior,
                },
                check,
            )
            .await?;
            Ok(ValidationFirstScan::Recorded {
                document,
                recorded_at: header.try_get("recorded_at")?,
            })
        }
        _ => Err(conflict("validation_first_record_scan_relation").into()),
    }
}

// Only the original frozen directory is visited. Later starts or publications cannot
// expand this read. Parent/child declarations are restored one at a time and released.
pub(in crate::infrastructure) async fn verify_original_scans(
    snapshot: &HistorySnapshot<'_>,
    index: &BTreeMap<Uuid, ValidationScanPrior<'_>>,
    cutoff: DateTime<Utc>,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let meter = &snapshot.meter;
    for (id, entry) in index {
        check()?;
        let header = super::super::read_header(snapshot, *id).await?;
        let bytes = count(header.try_get("header_bytes")?)?;
        meter.charge(bytes, 1)?;
        let _header = meter.retain(bytes)?;
        let original = read_original(snapshot, *id, cutoff, check).await?;
        let _original = meter.retain(space(&[
            original.original.retained_bytes(),
            original.scopes.retained_bytes(),
        ])?)?;
        if original.clocks.reserved_at() != entry.first_evaluation_at {
            return Err(conflict("validation_scan_directory_clock").into());
        }
        let before = meter.totals()?.1;
        let children = prepare_validation_history_children(
            &original.original,
            &original.scopes,
            meter.reserved(),
            before,
            check,
        )?;
        meter.charge(0, children.reference_visits() - before)?;
        let _children = meter.retain(children.retained_bytes())?;
        let scan = read_with_header(
            snapshot,
            &header,
            OriginalScan {
                scopes: &original.scopes,
                clocks: &original.clocks,
                ledger: entry.ledger,
                children: &children,
            },
            index,
            check,
        )
        .await?;
        drop(scan);
    }
    check()
}

pub(super) async fn verify_physical_references(
    snapshot: &HistorySnapshot<'_>,
    id: Uuid,
    references: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    check()?;
    let valid: bool = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query_scalar(PHYSICAL_REFERENCES)
            .bind(id)
            .fetch_one(&mut **tx)
            .await?
    };
    snapshot.meter.charge(1, references + 1)?;
    if !valid {
        return Err(conflict("validation_scan_physical_reference").into());
    }
    check()
}
const PHYSICAL_REFERENCES: &str = r#"
SELECT NOT EXISTS (
 SELECT 1 FROM jsonb_array_elements(current.content->'prior_scans') r
 LEFT JOIN validation_holdout_start h ON h.job_id=(r->>'job_id')::uuid
 LEFT JOIN validation_holdout_scan s ON s.job_id=h.job_id
 WHERE h.job_id IS NULL OR h.protocol_hash IS DISTINCT FROM r->>'protocol_hash'
  OR h.inventory_hash IS DISTINCT FROM r->>'inventory_hash' OR h.content_hash IS DISTINCT FROM r->>'ledger_hash'
  OR h.reserved_at IS DISTINCT FROM (r->>'first_evaluation_at')::timestamptz
  OR h.scan_hash IS DISTINCT FROM r#>>'{scan,content_hash}'
  OR s.content_hash IS DISTINCT FROM r#>>'{scan,content_hash}'
  OR s.producer_version IS DISTINCT FROM r#>>'{scan,producer_version}'
  OR s.producer_build_fingerprint IS DISTINCT FROM r#>>'{scan,producer_build_fingerprint}'
  OR s.snapshot_revision IS DISTINCT FROM (r#>>'{scan,snapshot_revision}')::bigint
  OR s.snapshot_read_at IS DISTINCT FROM (r#>>'{scan,snapshot_read_at}')::timestamptz
  OR s.recorded_at IS DISTINCT FROM (r#>>'{scan,recorded_at}')::timestamptz
) FROM validation_holdout_scan current WHERE current.job_id=$1
"#;
