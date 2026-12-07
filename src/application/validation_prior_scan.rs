//! Compact evidence captured only after restoring a complete physical first record.
//! It does not replace the original ledger or grant first-use/execution authority.
use super::ValidationFirstScan;
use crate::application::{
    error::Result, validation_preparation_document::string,
    validation_registered_sources::RegistrationSourceCheck,
};
use crate::application::{
    validation_recorded_ledger::ValidationRecordedLedger,
    validation_registration_scope::ValidationRegistrationScopes,
    validation_reservation_scopes::ValidationReservationClocks,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct ValidationPriorScanDocument {
    content_hash: String,
    producer_version: String,
    producer_build_fingerprint: String,
    snapshot_revision: i64,
    snapshot_read_at: DateTime<Utc>,
    recorded_at: DateTime<Utc>,
}
impl ValidationPriorScanDocument {
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn snapshot_revision(&self) -> i64 {
        self.snapshot_revision
    }
    pub fn snapshot_read_at(&self) -> DateTime<Utc> {
        self.snapshot_read_at
    }
    pub fn recorded_at(&self) -> DateTime<Utc> {
        self.recorded_at
    }
}

/// Absence remains explicit legacy uncertainty, never a certification by version or hash.
/// ```compile_fail
/// let _: dx::application::validation_first_record::ValidationPriorScan = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationPriorScan {
    job_id: Uuid,
    protocol_hash: String,
    inventory_hash: String,
    ledger_hash: String,
    first_evaluation_at: DateTime<Utc>,
    scan: Option<ValidationPriorScanDocument>,
}
impl ValidationPriorScan {
    // Owned fixed-size hashes/versions and their bounded serialization/hash workspace.
    // The full restored record must remain separately accounted while capturing this.
    pub(crate) const RETAINED_BYTES: usize = 8192;

    pub(crate) fn capture(
        scopes: &ValidationRegistrationScopes,
        clocks: &ValidationReservationClocks,
        ledger: &ValidationRecordedLedger,
        original_scan: &ValidationFirstScan,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let scan = match original_scan {
            ValidationFirstScan::LegacyMissingEvidence => None,
            ValidationFirstScan::Recorded {
                document,
                recorded_at,
            } => {
                let body = document.content();
                Some(ValidationPriorScanDocument {
                    content_hash: string(&body["content_hash"])?.into(),
                    producer_version: string(&body["producer_version"])?.into(),
                    producer_build_fingerprint: string(&body["producer_build_fingerprint"])?.into(),
                    snapshot_revision: body["snapshot_revision"].as_i64().ok_or_else(|| {
                        crate::domain::state_inputs::conflict("validation_prior_scan_revision")
                    })?,
                    snapshot_read_at: string(&body["snapshot_read_at"])?.parse().map_err(|_| {
                        crate::domain::state_inputs::conflict("validation_prior_scan_clock")
                    })?,
                    recorded_at: *recorded_at,
                })
            }
        };
        let result = Self {
            job_id: scopes.protocol_id(),
            protocol_hash: scopes.protocol_hash().into(),
            inventory_hash: scopes.content_hash().into(),
            ledger_hash: string(&ledger.content()["content_hash"])?.into(),
            first_evaluation_at: clocks.reserved_at(),
            scan,
        };
        check()?;
        Ok(result)
    }
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn protocol_hash(&self) -> &str {
        &self.protocol_hash
    }
    pub fn inventory_hash(&self) -> &str {
        &self.inventory_hash
    }
    pub fn ledger_hash(&self) -> &str {
        &self.ledger_hash
    }
    pub fn first_evaluation_at(&self) -> DateTime<Utc> {
        self.first_evaluation_at
    }
    pub fn scan(&self) -> Option<&ValidationPriorScanDocument> {
        self.scan.as_ref()
    }
}
