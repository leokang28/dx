//! Bind a complete private prediction to its original physical publication.
use super::{
    comparison_model_publication::ComparisonModelReadRepository,
    comparison_model_restoration::RestoredComparisonModels,
    comparison_prediction_preparation::{
        PreparedComparisonPrediction, prepare_comparison_prediction,
    },
    comparison_runs::ComparisonRegistration,
    comparison_statistics_restoration::ComparisonPublication,
    error::Result,
};

/// Read authority never grants a prediction claim or publication write.
/// ```compile_fail
/// use dx::application::{comparison_prediction_publication::ComparisonPredictionReadRepository,
///     comparison_prediction_persistence::ComparisonPredictionRepository};
/// fn cannot_claim<R: ComparisonPredictionReadRepository>(repository: &R, id: uuid::Uuid) {
///     let _ = repository.claim_comparison_prediction(id);
/// }
/// ```
pub trait ComparisonPredictionReadRepository: ComparisonModelReadRepository + Sync {
    /// Verify the complete body, original input, seven models and physical references.
    /// Cancelled jobs and historical builds retain their original publication identity.
    fn comparison_prediction_publication(
        &self,
        registration: &ComparisonRegistration,
        models: &RestoredComparisonModels,
        prediction: &PreparedComparisonPrediction,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<ComparisonPublication>> + Send;

    /// Compute the complete prediction and verify its physical publication. Adapters
    /// with one read snapshot may retain the actual input between these two operations.
    fn comparison_published_prediction<'a>(
        &'a self,
        registration: &'a ComparisonRegistration,
        models: &'a RestoredComparisonModels,
        ordinal: usize,
        reserved_bytes: usize,
        check: &'a (dyn Fn() -> Result<()> + Sync),
    ) -> impl Future<Output = Result<(PreparedComparisonPrediction, ComparisonPublication)>> + Send + 'a
    where
        Self: Sized,
    {
        async move {
            check()?;
            let prediction = prepare_comparison_prediction(
                self,
                registration,
                models,
                ordinal,
                reserved_bytes,
                check,
            )
            .await?;
            check()?;
            let publication = self
                .comparison_prediction_publication(
                    registration,
                    models,
                    &prediction,
                    reserved_bytes,
                )
                .await?;
            check()?;
            Ok((prediction, publication))
        }
    }
}
