//! Final result, physical references, receipt and terminal attempt form one durable fact.
use super::{
    comparison_runs::ComparisonRegistration,
    comparison_summary_preparation::PreparedComparisonSummary, error::Result,
};
use crate::domain::m1_job::{M1Job, M1Lease};

pub trait ComparisonSummaryRepository {
    fn claim_comparison_summary(
        &self,
        id: uuid::Uuid,
    ) -> impl Future<Output = Result<Option<M1Lease>>> + Send;

    /// Successful lost-ack retries require the same actual committing owner/generation.
    fn commit_comparison_summary(
        &self,
        lease: &M1Lease,
        registration: &ComparisonRegistration,
        summary: &PreparedComparisonSummary,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<M1Job>> + Send;
}
