//! Physical immutable protocol registration; this does not grant Test or child ownership.
use super::{
    error::Result, validation_preparation_document::ValidationPreparationDocument,
    validation_protocol::ValidationProtocolRequest,
    validation_registered_sources::RegistrationSourceCheck,
};
use crate::domain::m1_job::M1Job;
use chrono::{DateTime, Utc};
use uuid::Uuid;

pub struct ValidationRegistrationQuery {
    pub job_id: Uuid,
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    pub timeout_seconds: u32,
}

pub struct ValidationRegistrationRequest<'a> {
    pub request: &'a ValidationProtocolRequest,
    /// Other live values, excluding the borrowed request (charged by the repository).
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
}

/// Actual reservation clock and coordinates. Complete original declarations remain in
/// the document; a reservation is not ownership of an executable child.
#[derive(Debug, serde::Serialize)]
pub struct ValidationReservedChild {
    pub(crate) source_ordinal: usize,
    pub(crate) kind: String,
    pub(crate) intent_key: String,
    pub(crate) build_fingerprint: String,
    pub(crate) reserved_at: DateTime<Utc>,
}
impl ValidationReservedChild {
    pub fn source_ordinal(&self) -> usize {
        self.source_ordinal
    }
    pub fn kind(&self) -> &str {
        &self.kind
    }
    pub fn intent_key(&self) -> &str {
        &self.intent_key
    }
    pub fn build_fingerprint(&self) -> &str {
        &self.build_fingerprint
    }
    pub fn reserved_at(&self) -> DateTime<Utc> {
        self.reserved_at
    }
}

/// Complete original document bound to the actual registration rows and clocks.
/// ```compile_fail
/// let _: dx::application::validation_registration::ValidationRegistration = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(r: &mut dx::application::validation_registration::ValidationRegistration) {
///     r.document().content()["sources"] = serde_json::json!([]);
/// }
/// ```
#[derive(Debug)]
pub struct ValidationRegistration {
    pub(crate) job: M1Job,
    pub(crate) registered_at: DateTime<Utc>,
    pub(crate) prepared_at: DateTime<Utc>,
    pub(crate) document: ValidationPreparationDocument,
    pub(crate) children: Vec<ValidationReservedChild>,
    pub(crate) retained: usize,
    pub(crate) source_bytes: usize,
    pub(crate) visits: usize,
}
impl ValidationRegistration {
    pub fn children(&self) -> &[ValidationReservedChild] {
        &self.children
    }
    pub fn job(&self) -> &M1Job {
        &self.job
    }
    pub fn registered_at(&self) -> DateTime<Utc> {
        self.registered_at
    }
    pub fn prepared_at(&self) -> DateTime<Utc> {
        self.prepared_at
    }
    pub fn document(&self) -> &ValidationPreparationDocument {
        &self.document
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn source_bytes_used(&self) -> usize {
        self.source_bytes
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

#[allow(async_fn_in_trait)]
pub trait ValidationRegistrationRepository: Sync {
    /// Actual preparation precedes the short atomic write. A timeout or lost response
    /// can occur after commit: retry this same complete intent to restore the original.
    async fn create_validation_job(
        &self,
        query: ValidationRegistrationRequest<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationRegistration>;

    async fn validation_registration(
        &self,
        query: ValidationRegistrationQuery,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationRegistration>;
}
