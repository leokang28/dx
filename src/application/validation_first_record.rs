//! The actual original first record, restored in one read-only snapshot.
use super::{
    error::Result, validation_history_children::ValidationHistoryChildren,
    validation_recorded_ledger::ValidationRecordedLedger,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration::ValidationRegistration,
    validation_registration_scope::ValidationRegistrationScopes,
    validation_reservation_scopes::ValidationReservationClocks,
    validation_scan_document::ValidationScanDocument,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

#[path = "validation_prior_scan.rs"]
pub(crate) mod prior_scan;
pub use prior_scan::{ValidationPriorScan, ValidationPriorScanDocument};

pub struct ValidationFirstRecordQuery {
    pub job_id: Uuid,
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    pub timeout_seconds: u32,
}

#[derive(Debug)]
pub enum ValidationFirstScan {
    /// The original pre-scan format; absence never becomes a fabricated certification.
    LegacyMissingEvidence,
    Recorded {
        document: ValidationScanDocument,
        recorded_at: DateTime<Utc>,
    },
}
#[derive(Debug)]
pub struct ValidationFirstPrior {
    pub(crate) ledger: ValidationRecordedLedger,
    pub(crate) first_evaluation_at: DateTime<Utc>,
}
impl ValidationFirstPrior {
    pub fn ledger(&self) -> &ValidationRecordedLedger {
        &self.ledger
    }
    pub fn first_evaluation_at(&self) -> DateTime<Utc> {
        self.first_evaluation_at
    }
}

/// Actual storage integrity, not final statistics, first-use eligibility or child authority.
/// ```compile_fail
/// let _: dx::application::validation_first_record::ValidationFirstRecord = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn erase(r: &mut dx::application::validation_first_record::ValidationFirstRecord) { r.prior().clear(); }
/// ```
#[derive(Debug)]
pub struct ValidationFirstRecord {
    pub(crate) registration: ValidationRegistration,
    pub(crate) scopes: ValidationRegistrationScopes,
    pub(crate) clocks: ValidationReservationClocks,
    pub(crate) ledger: ValidationRecordedLedger,
    pub(crate) children: ValidationHistoryChildren,
    pub(crate) scan: ValidationFirstScan,
    pub(crate) prior: Vec<ValidationFirstPrior>,
    pub(crate) source_bytes: usize,
    pub(crate) visits: usize,
    pub(crate) retained: usize,
}
impl ValidationFirstRecord {
    pub fn registration(&self) -> &ValidationRegistration {
        &self.registration
    }
    pub fn scopes(&self) -> &ValidationRegistrationScopes {
        &self.scopes
    }
    pub fn clocks(&self) -> &ValidationReservationClocks {
        &self.clocks
    }
    pub fn ledger(&self) -> &ValidationRecordedLedger {
        &self.ledger
    }
    pub fn children(&self) -> &ValidationHistoryChildren {
        &self.children
    }
    pub fn scan(&self) -> &ValidationFirstScan {
        &self.scan
    }
    pub fn prior(&self) -> &[ValidationFirstPrior] {
        &self.prior
    }
    pub fn source_bytes_used(&self) -> usize {
        self.source_bytes
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}
#[allow(async_fn_in_trait)]
pub trait ValidationFirstRecordRepository: Sync {
    async fn validation_first_record(
        &self,
        query: ValidationFirstRecordQuery,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationFirstRecord>;
}
