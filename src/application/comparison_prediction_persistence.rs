//! Atomic publication of one complete original prediction page under the M1 fence.
use super::{
    comparison_model_restoration::RestoredComparisonModels,
    comparison_prediction_preparation::PreparedComparisonPrediction,
    comparison_runs::ComparisonRegistration, error::Result,
};
use crate::domain::m1_job::{M1Job, M1Lease};

pub trait ComparisonPredictionRepository {
    /// Claim only this job's next prediction unit; the general worker uses the full plan.
    fn claim_comparison_prediction(
        &self,
        id: uuid::Uuid,
    ) -> impl Future<Output = Result<Option<M1Lease>>> + Send;

    /// Complete body, model links, receipt and checkpoint commit together.
    /// A duplicate still requires a live matching owner and identical original evidence.
    fn commit_comparison_prediction(
        &self,
        lease: &M1Lease,
        registration: &ComparisonRegistration,
        models: &RestoredComparisonModels,
        prediction: &PreparedComparisonPrediction,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<M1Job>> + Send;
}
