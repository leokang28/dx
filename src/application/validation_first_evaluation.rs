//! Start one physical evaluation, or restore its unchanged original record.
use super::{
    error::Result, validation_first_assessment::ValidationFirstAssessment,
    validation_first_record::ValidationFirstRecord,
    validation_registered_sources::RegistrationSourceCheck,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationFirstAction {
    /// May create the unique first record. A repeated call restores that same record.
    Start,
    /// Requires an existing first record; never creates or resets an evaluation.
    Resume,
    /// Reads the first record, which is not a complete statistics result.
    ReadOnly,
}

pub struct ValidationFirstEvaluationQuery {
    pub job_id: Uuid,
    pub action: ValidationFirstAction,
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    pub timeout_seconds: u32,
}

/// The original physical record and its original-boundary conditions. This is neither
/// completed statistics nor permission to execute reserved children.
/// ```compile_fail
/// let _: dx::application::validation_first_evaluation::ValidationFirstEvaluation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct ValidationFirstEvaluation {
    pub(crate) record: ValidationFirstRecord,
    pub(crate) assessment: ValidationFirstAssessment,
}
impl ValidationFirstEvaluation {
    pub fn record(&self) -> &ValidationFirstRecord {
        &self.record
    }
    pub fn assessment(&self) -> &ValidationFirstAssessment {
        &self.assessment
    }
    pub fn reference_visits(&self) -> usize {
        self.assessment.reference_visits()
    }
    pub fn source_bytes_used(&self) -> usize {
        self.record.source_bytes_used()
    }
    pub fn retained_bytes(&self) -> usize {
        self.record.retained_bytes() + self.assessment.retained_bytes()
    }
    pub fn into_record(self) -> ValidationFirstRecord {
        self.record
    }
}

pub trait ValidationFirstEvaluationRepository: Sync {
    /// An error after commit can leave the original record durable. Retry the same job;
    /// neither an error nor a successful reservation grants first-use or child authority.
    fn validation_first_evaluation(
        &self,
        query: ValidationFirstEvaluationQuery,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationFirstEvaluation>> + Send;
}
