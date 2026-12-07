//! Reuse the complete current ledger directory; never recursively reread ancestors.
use super::super::{
    validation_first_record::scan::directory,
    validation_history_snapshot::{HistoryAnchor, HistorySnapshot},
};
use crate::{
    application::{
        error::Result,
        history_inputs::capacity,
        validation_first_record::{ValidationFirstScan, ValidationPriorScan},
        validation_registered_sources::RegistrationSourceCheck,
        validation_reservation_scopes::ValidationReservationScopes,
        validation_scan_document::ValidationScanPrior,
    },
    domain::state_inputs::conflict,
};

pub(super) fn space(count: usize) -> Result<usize> {
    count
        .checked_mul(ValidationPriorScan::RETAINED_BYTES)
        .ok_or_else(|| capacity("validation_prior_scan_workspace").into())
}
pub(super) async fn read(
    snapshot: &HistorySnapshot<'_>,
    originals: &ValidationReservationScopes,
    anchor: &HistoryAnchor,
    check: RegistrationSourceCheck<'_>,
) -> Result<Vec<ValidationPriorScan>> {
    let meter = &snapshot.meter;
    let mut output = Vec::new();
    let _index = meter.retain(directory::index_space(originals.reservations().len())?)?;
    let entries: Vec<_> = originals
        .reservations()
        .iter()
        .map(|old| ValidationScanPrior {
            ledger: old.recorded_ledger(),
            first_evaluation_at: old.clocks().reserved_at(),
        })
        .collect();
    let index = directory::index(snapshot, &entries, check)?;
    for original in originals.reservations() {
        check()?;
        let _prior = meter.retain(space(output.len())?)?;
        let scan = directory::read_stored(snapshot, original, &index, check).await?;
        let _scan = meter.retain(match &scan {
            ValidationFirstScan::LegacyMissingEvidence => 0,
            ValidationFirstScan::Recorded { document, .. } => document.retained_bytes(),
        })?;
        meter.preflight(ValidationPriorScan::RETAINED_BYTES, 1)?;
        if original.clocks().reserved_at() > anchor.at {
            return Err(conflict("validation_prior_scan_clock").into());
        }
        output.push(ValidationPriorScan::capture(
            original.scopes(),
            original.clocks(),
            original.recorded_ledger(),
            &scan,
            check,
        )?);
    }
    check()?;
    meter.preflight(space(output.len())?, 1)?;
    Ok(output)
}
