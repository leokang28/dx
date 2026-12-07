//! One owned publication; a commit acknowledgement is not a complete-source recovery proof.
use super::{
    error::Result,
    validation_input_publication::{PreparedValidationInputWrite, ValidationInputWriteKind},
    validation_registered_sources::RegistrationSourceCheck,
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_statistics_registration::ValidationStatisticsUsage,
};
use crate::domain::{m1_job::M1Lease, state_inputs::conflict};
use chrono::{DateTime, Utc};
use uuid::Uuid;

pub struct ValidationInputWriteRequest<'a> {
    pub lease: &'a M1Lease,
    pub expected: &'a ValidationStatisticsEncoding,
    pub prepared: &'a PreparedValidationInputWrite,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live data, excluding the lease, encoding and prepared write.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}
impl ValidationInputWriteRequest<'_> {
    pub(crate) fn validate(&self) -> Result<ValidationStatisticsUsage> {
        self.lease.job.retry.validate()?;
        let p = self.prepared;
        if !(1..=300).contains(&self.timeout_seconds)
            || p.protocol_id() != self.lease.job.id
            || p.statistics_hash() != self.expected.content_hash()
            || p.plan_hash() != self.expected.plan_hash()
            || p.source_index() >= self.expected.storage_counts().0
            || self.previous_usage.reference_visits < self.expected.reference_visits()
        {
            return Err(conflict("validation_input_write_scope").into());
        }
        self.previous_usage.merge(p.usage())
    }
}

/// Coordinates of this exact committed body, preserving its first clocks and generation.
/// A successful scan acknowledgement is not SourceComplete or authority for another write.
/// ```compile_fail
/// let _: dx::application::validation_input_writes::ValidationInputCommit = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct ValidationInputCommit {
    pub(crate) protocol_id: Uuid,
    pub(crate) source_index: usize,
    pub(crate) unit_ordinal: Option<usize>,
    pub(crate) page_ordinal: Option<usize>,
    pub(crate) content_hash: String,
    pub(crate) generation: i64,
    pub(crate) saved_at: DateTime<Utc>,
    pub(crate) published_at: DateTime<Utc>,
    pub(crate) usage: ValidationStatisticsUsage,
}
impl ValidationInputCommit {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn unit_ordinal(&self) -> Option<usize> {
        self.unit_ordinal
    }
    pub fn page_ordinal(&self) -> Option<usize> {
        self.page_ordinal
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn generation(&self) -> i64 {
        self.generation
    }
    pub fn saved_at(&self) -> DateTime<Utc> {
        self.saved_at
    }
    pub fn published_at(&self) -> DateTime<Utc> {
        self.published_at
    }
    /// Includes this call's work, even when an immutable publication already existed.
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
    pub(crate) fn matches(&self, prepared: &PreparedValidationInputWrite) -> Result<()> {
        let (unit, page) = match prepared.kind() {
            ValidationInputWriteKind::Page {
                unit_ordinal,
                page_ordinal,
                ..
            } => (Some(*unit_ordinal), Some(*page_ordinal)),
            ValidationInputWriteKind::CompleteScan { .. } => (None, None),
        };
        if self.protocol_id != prepared.protocol_id()
            || self.source_index != prepared.source_index()
            || self.unit_ordinal != unit
            || self.page_ordinal != page
            || self.content_hash != prepared.content_hash()
            || self.generation < 1
            || self.saved_at > self.published_at
        {
            return Err(conflict("validation_input_commit_identity").into());
        }
        self.usage.validate()
    }
}
pub trait ValidationInputWriteRepository: Sync {
    /// Error after COMMIT can mean lost acknowledgement. Retry the same input with a current
    /// lease; terminal jobs remain readable through the independent publication reader.
    fn publish_validation_input(
        &self,
        request: ValidationInputWriteRequest<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationInputCommit>> + Send;
}

#[path = "validation_input_scan_write.rs"]
pub(crate) mod scan;
