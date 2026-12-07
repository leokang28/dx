//! One complete original Calibration unit, committed by the current parent owner.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_calibration_preparation::PreparedValidationCalibration,
    validation_input_document::{InputDocumentKind, ValidationStoredInputBody, document_root},
    validation_preparation_document::{decode::decode_single_tree, string, tree_space},
    validation_registered_sources::RegistrationSourceCheck,
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_statistics_registration::ValidationStatisticsUsage,
};
use crate::domain::{
    m1_job::M1Lease, state_inputs::conflict, validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

#[cfg(test)]
#[path = "validation_calibration_write_tests.rs"]
mod tests;

pub struct ValidationCalibrationWriteRequest<'a> {
    pub lease: &'a M1Lease,
    pub expected: &'a ValidationStatisticsEncoding,
    pub prepared: &'a PreparedValidationCalibration,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live data, excluding the lease, complete encoding and prepared Calibration.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}
impl ValidationCalibrationWriteRequest<'_> {
    pub(crate) fn validate(&self) -> Result<ValidationStatisticsUsage> {
        self.lease.job.retry.validate()?;
        let p = self.prepared;
        let (sources, units, _) = self.expected.storage_counts();
        if !(1..=300).contains(&self.timeout_seconds)
            || p.protocol_id() != self.lease.job.id
            || p.statistics_hash() != self.expected.content_hash()
            || p.plan_hash() != self.expected.plan_hash()
            || p.source_index() >= sources
            || p.unit_ordinal() >= units
            || self.previous_usage.reference_visits < self.expected.reference_visits()
        {
            return Err(conflict("validation_calibration_write_scope").into());
        }
        self.previous_usage.merge(p.usage())
    }
}

/// Acknowledges this exact original unit. It is not SourceComplete or probability qualification.
/// ```compile_fail
/// let _: dx::application::validation_calibration_writes::ValidationCalibrationCommit = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct ValidationCalibrationCommit {
    pub(crate) protocol_id: Uuid,
    pub(crate) source_index: usize,
    pub(crate) component: ValidationComponent,
    pub(crate) unit_ordinal: usize,
    pub(crate) content_hash: String,
    pub(crate) generation: i64,
    pub(crate) saved_at: DateTime<Utc>,
    pub(crate) committed_at: DateTime<Utc>,
    pub(crate) usage: ValidationStatisticsUsage,
}
impl ValidationCalibrationCommit {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn component(&self) -> ValidationComponent {
        self.component
    }
    pub fn unit_ordinal(&self) -> usize {
        self.unit_ordinal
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
    pub fn committed_at(&self) -> DateTime<Utc> {
        self.committed_at
    }
    /// Includes this call's actual work, including an idempotent retry's verification.
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
    pub(crate) fn matches(&self, p: &PreparedValidationCalibration) -> Result<()> {
        if self.protocol_id != p.protocol_id()
            || self.source_index != p.source_index()
            || self.component != p.component()
            || self.unit_ordinal != p.unit_ordinal()
            || self.content_hash != p.content_hash()
            || self.generation < 1
            || self.saved_at > self.committed_at
        {
            return Err(conflict("validation_calibration_commit_identity").into());
        }
        self.usage.validate()
    }
}
pub trait ValidationCalibrationWriteRepository: Sync {
    /// An error after COMMIT can be a lost acknowledgement. Retry the same preparation with
    /// a current lease; never reset the original unit, first clock or cumulative budget.
    fn publish_validation_calibration(
        &self,
        request: ValidationCalibrationWriteRequest<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationCalibrationCommit>> + Send;
}

/// Recompute the full original page/scan root before committing its Calibration reference.
/// This does not replay Calibration or grant physical identity; the transaction binds it.
pub(crate) fn verify_original_input(
    saved: &ValidationStoredInputBody<'_>,
    expected_hash: &str,
    reserved: usize,
    kind: InputDocumentKind,
    check: RegistrationSourceCheck<'_>,
) -> Result<usize> {
    check()?;
    if saved.content_hash != expected_hash {
        return Err(conflict("validation_calibration_original_page").into());
    }
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let base = budget(maximum, &[reserved, 65536])?;
    let content = decode_single_tree(saved.content, base, check)?;
    let peak = budget(
        maximum,
        &[
            base,
            saved.content.capacity(),
            saved.content.len() * 4,
            tree_space(&content, check)?,
            65536, // The decoder's scratch is live in addition to this verifier's scratch.
        ],
    )?;
    if size(&content, maximum)? != saved.canonical_bytes
        || string(&content["content_hash"])? != expected_hash
        || document_root(&content, kind, check)? != expected_hash
    {
        return Err(conflict("validation_calibration_original_page_body").into());
    }
    check()?;
    Ok(peak)
}
