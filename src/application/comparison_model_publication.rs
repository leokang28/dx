//! Bind a complete prepared model to its actual immutable publication.
use super::{
    comparison_model::PreparedComparisonModel,
    comparison_runs::ComparisonRegistration,
    comparison_statistics_restoration::{
        ComparisonPublication, ComparisonStatisticsReadRepository,
    },
    comparison_training::ComparisonTraining,
    error::Result,
};

/// Original publication verification grants no model-claim authority.
/// ```compile_fail
/// use dx::application::{comparison_model_publication::ComparisonModelReadRepository,
///     comparison_model_persistence::ComparisonModelRepository};
/// fn cannot_claim<R: ComparisonModelReadRepository>(repository: &R, id: uuid::Uuid) {
///     let _ = repository.claim_comparison_model(id);
/// }
/// ```
pub trait ComparisonModelReadRepository: ComparisonStatisticsReadRepository {
    /// Verify full body, original Train/sources and the physical attempt/receipt.
    /// Historical builds and cancelled jobs retain their original publication.
    fn comparison_model_publication(
        &self,
        registration: &ComparisonRegistration,
        training: &ComparisonTraining,
        model: &PreparedComparisonModel<'_>,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<ComparisonPublication>> + Send;
}
