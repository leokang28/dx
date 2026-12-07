//! Publish a complete prepared statistics unit under the existing M1 fence.
use super::{
    comparison_runs::ComparisonRegistration,
    comparison_statistics_preparation::PreparedComparisonStatistics,
    comparison_training::ComparisonTraining, error::Result,
};
use crate::domain::m1_job::{M1Job, M1Lease};

pub trait ComparisonStatisticsRepository {
    /// Claim only this job's next statistics unit; the general worker uses the full plan.
    fn claim_comparison_statistics(
        &self,
        id: uuid::Uuid,
    ) -> impl Future<Output = Result<Option<M1Lease>>> + Send;

    /// Training, all six outcomes, receipt and checkpoint form one durable fact.
    /// An acknowledged duplicate requires the same live owner and exact bodies.
    fn commit_comparison_statistics(
        &self,
        lease: &M1Lease,
        registration: &ComparisonRegistration,
        training: &ComparisonTraining,
        statistics: &PreparedComparisonStatistics,
    ) -> impl Future<Output = Result<M1Job>> + Send;
}
