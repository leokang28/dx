//! A terminal source and its complete original statistics plan, verified in one physical snapshot.
use super::{
    comparison_summary_preparation::budget,
    error::Result,
    validation_planning_failure::ValidationPlanningFailure,
    validation_registered_sources::RegistrationSourceCheck,
    validation_statistics_registration::{
        ValidationStatisticsQuery, ValidationStatisticsRegistration,
    },
};
use crate::domain::{state_inputs::conflict, validation_rules::ValidationRules};

pub struct ValidationFailedSourceQuery<'a> {
    pub statistics: ValidationStatisticsQuery<'a>,
    pub source_index: usize,
}
pub trait ValidationFailedSourceRepository: Sync {
    fn validation_failed_source(
        &self,
        query: ValidationFailedSourceQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<VerifiedValidationFailedSource>> + Send;
}

/// Actual failed/cancelled source, never successful zero samples or a current writing lease.
/// ```compile_fail
/// let _: dx::application::validation_failed_source::VerifiedValidationFailedSource = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct VerifiedValidationFailedSource {
    statistics: ValidationStatisticsRegistration,
    source_index: usize,
    failure: Box<ValidationPlanningFailure>,
    retained: usize,
}
impl VerifiedValidationFailedSource {
    pub(crate) fn from_actual(
        statistics: ValidationStatisticsRegistration,
        source_index: usize,
        failure: Box<ValidationPlanningFailure>,
    ) -> Result<Self> {
        if source_index >= statistics.source_count() {
            return Err(conflict("validation_failed_source_index").into());
        }
        let retained = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                statistics.retained_bytes(),
                failure.retained_bytes(),
                std::mem::size_of::<Self>(),
            ],
        )?;
        Ok(Self {
            statistics,
            source_index,
            failure,
            retained,
        })
    }
    pub fn statistics(&self) -> &ValidationStatisticsRegistration {
        &self.statistics
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn failure(&self) -> &ValidationPlanningFailure {
        &self.failure
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}
