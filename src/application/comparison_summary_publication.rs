//! Read-only physical verification of the complete final publication.
use super::{
    comparison_prediction_publication::ComparisonPredictionReadRepository,
    comparison_runs::ComparisonRegistration,
    comparison_statistics_restoration::ComparisonPublication,
    comparison_summary_preparation::PreparedComparisonSummary, error::Result,
};

/// A verified final result does not grant a claim or commit capability.
/// ```compile_fail
/// use dx::application::comparison_summary_publication::ComparisonSummaryReadRepository;
/// fn cannot_claim<R: ComparisonSummaryReadRepository>(repository: &R, id: uuid::Uuid) {
///     let _ = repository.claim_comparison_summary(id);
/// }
/// ```
pub trait ComparisonSummaryReadRepository: ComparisonPredictionReadRepository {
    fn comparison_summary_publication(
        &self,
        registration: &ComparisonRegistration,
        summary: &PreparedComparisonSummary,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<ComparisonPublication>> + Send;
}
