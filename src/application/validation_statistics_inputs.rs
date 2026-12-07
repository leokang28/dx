//! Complete original inputs with their actual statistics plan, before any evaluation publication.
use super::{
    error::Result,
    validation_input_reads::{ValidationInputReader, ValidationInputUsage},
    validation_registered_sources::RegistrationSourceCheck,
    validation_statistics_registration::{
        ValidationStatisticsQuery, ValidationStatisticsRegistration,
    },
};

pub struct ValidationStatisticsInputQuery<'a> {
    pub statistics: ValidationStatisticsQuery<'a>,
    pub source_index: usize,
}
pub trait ValidationStatisticsInputRepository: Sync {
    type Reader<'a>: ValidationStatisticsInputReader + Send + Sync
    where
        Self: 'a;

    fn statistics_validation_inputs<'a>(
        &'a self,
        query: ValidationStatisticsInputQuery<'_>,
        check: RegistrationSourceCheck<'a>,
    ) -> impl Future<Output = Result<Self::Reader<'a>>> + Send;
}

/// Composition retains the existing input reader and its physical snapshot without forwarding
/// each large asynchronous operation through another recovery layer.
pub trait ValidationStatisticsInputReader {
    type Input: ValidationInputReader + Send + Sync;
    fn input(&self) -> &Self::Input;
    fn statistics(&self) -> &ValidationStatisticsRegistration;
    fn account_preparation(&self, additional: ValidationInputUsage) -> Result<()>;
    fn close(self) -> impl Future<Output = Result<ValidationInputUsage>> + Send;
}
