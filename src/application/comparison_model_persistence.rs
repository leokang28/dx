//! Publish one complete model, receipt and progress under the existing M1 fence.
use super::{
    comparison_model::PreparedComparisonModel, comparison_runs::ComparisonRegistration,
    comparison_training::ComparisonTraining, error::Result,
};
use crate::domain::m1_job::{M1Job, M1Lease};

pub trait ComparisonModelRepository {
    /// Claim only this job's next model unit; the general worker uses the full plan.
    fn claim_comparison_model(
        &self,
        id: uuid::Uuid,
    ) -> impl Future<Output = Result<Option<M1Lease>>> + Send;

    /// A duplicate requires the same live owner and complete original body.
    /// Reserve caller state beyond the borrowed arguments and their nested inputs.
    fn commit_comparison_model(
        &self,
        lease: &M1Lease,
        registration: &ComparisonRegistration,
        training: &ComparisonTraining,
        model: &PreparedComparisonModel<'_>,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<M1Job>> + Send;
}
