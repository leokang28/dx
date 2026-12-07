//! Data integrity of complete references, never physical scan certification.
use super::*;

pub(super) fn verify(
    content: &Value,
    context: &ValidationScanDocumentContext<'_>,
    identity: &ValidationScanDocumentIdentity<'_>,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let references = array(&content["prior_scans"])?;
    if references.len() != context.prior.len() {
        return Err(conflict("validation_scan_reference_directory").into());
    }
    for (reference, old) in references.iter().zip(context.prior) {
        tick(visits, 1, check)?;
        keys(
            reference,
            &[
                "job_id",
                "protocol_hash",
                "inventory_hash",
                "ledger_hash",
                "first_evaluation_at",
                "scan",
            ],
        )?;
        let ledger = old.ledger.content();
        if reference["job_id"] != ledger["identity"]["protocol_id"]
            || reference["protocol_hash"] != ledger["identity"]["protocol_hash"]
            || reference["inventory_hash"] != ledger["inventory_hash"]
            || reference["ledger_hash"] != ledger["content_hash"]
            || time(&reference["first_evaluation_at"])? != old.first_evaluation_at
            || old.first_evaluation_at > identity.snapshot_read_at
        {
            return Err(conflict("validation_scan_reference_identity").into());
        }
        let scan = &reference["scan"];
        if !scan.is_null() {
            keys(
                scan,
                &[
                    "content_hash",
                    "producer_version",
                    "producer_build_fingerprint",
                    "snapshot_revision",
                    "snapshot_read_at",
                    "recorded_at",
                ],
            )?;
            hash(&scan["content_hash"])?;
            hash(&scan["producer_build_fingerprint"])?;
            let revision = scan["snapshot_revision"]
                .as_i64()
                .ok_or_else(|| conflict("validation_scan_reference_revision"))?;
            if !matches!(
                string(&scan["producer_version"])?,
                PRODUCER | VALIDATION_HOLDOUT_PRODUCER_V2
            ) || revision < 0
                || revision >= identity.snapshot_revision
                || time(&scan["snapshot_read_at"])? > time(&scan["recorded_at"])?
                || time(&scan["recorded_at"])? > old.first_evaluation_at
                || !array(&ledger["incomplete_reasons"])?.is_empty()
            {
                return Err(conflict("validation_scan_reference_clock").into());
            }
        }
    }
    // Preserve every original legacy declaration/reason, exactly once and in its
    // original coordinate order. Confirmed scans must not be wrapped again.
    let mut recorded = array(&content["records"])?.iter().filter(|r| {
        r["origin"]["kind"] == "gap"
            && matches!(
                r["origin"]["origin"]["kind"].as_str(),
                Some("unverified_recorded_use" | "recorded_incomplete_reason")
            )
    });
    for (n, (reference, old)) in references.iter().zip(context.prior).enumerate() {
        if !reference["scan"].is_null() {
            continue;
        }
        for (kind, field, index_field) in [
            ("unverified_recorded_use", "uses", "use_index"),
            (
                "recorded_incomplete_reason",
                "incomplete_reasons",
                "reason_index",
            ),
        ] {
            for (index, claim) in array(&old.ledger.content()[field])?.iter().enumerate() {
                tick(visits, 1, check)?;
                let record = recorded
                    .next()
                    .ok_or_else(|| conflict("validation_scan_legacy_coverage"))?;
                let origin = &record["origin"]["origin"];
                let (stage, reason) = if field == "uses" {
                    (
                        &claim["facts"]["original_stage"],
                        claim["unknown_reason"]
                            .as_str()
                            .unwrap_or("recorded_use_is_not_certified_by_physical_restoration"),
                    )
                } else {
                    (&Value::Null, string(claim)?)
                };
                if origin["kind"] != kind
                    || number(&origin["reservation_index"])? != n
                    || number(&origin[index_field])? != index
                    || &record["facts"]["original_stage"] != stage
                    || record["unknown_reason"] != reason
                    || record["certainty"] != "unknown"
                    || record["facts"]["kind"] != "unknown_use"
                    || !record["facts"]["used_at"].is_null()
                    || !record["facts"]["owner"].is_null()
                {
                    return Err(conflict("validation_scan_legacy_coverage").into());
                }
            }
        }
    }
    tick(visits, 1, check)?;
    if recorded.next().is_some() {
        return Err(conflict("validation_scan_legacy_coverage").into());
    }
    Ok(())
}
