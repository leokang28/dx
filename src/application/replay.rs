use super::error::Result;
use crate::domain::replay::{Job, JobRequest, Lease};
use uuid::Uuid;
pub trait JobRepository: Send + Sync {
    fn create_job(&self, request: JobRequest) -> impl Future<Output = Result<Job>> + Send;
    fn job(&self, id: Uuid) -> impl Future<Output = Result<Job>> + Send;
}
pub trait LeaseRepository: Send + Sync {
    fn claim(&self) -> impl Future<Output = Result<Option<Lease>>> + Send;
    fn heartbeat(&self, lease: &Lease) -> impl Future<Output = Result<()>> + Send;
}
pub trait WorkRepository: Send + Sync {
    fn commit_tick(
        &self,
        lease: &Lease,
        index: u32,
        snapshot: crate::domain::snapshot::Snapshot,
    ) -> impl Future<Output = Result<Job>> + Send;
}
pub trait RecoveryRepository: Send + Sync {
    fn fail_attempt(
        &self,
        lease: &Lease,
        code: &str,
        retryable: bool,
    ) -> impl Future<Output = Result<Job>> + Send;
    fn reap(&self) -> impl Future<Output = Result<u32>> + Send;
}
pub trait ControlRepository: Send + Sync {
    fn cancel(
        &self,
        id: Uuid,
        expected_generation: i64,
    ) -> impl Future<Output = Result<Job>> + Send;
    fn release(&self, lease: &Lease) -> impl Future<Output = Result<Job>> + Send;
}
pub trait FinishRepository: Send + Sync {
    fn finish(&self, lease: &Lease) -> impl Future<Output = Result<Job>> + Send;
}
pub async fn process_tick(
    store: &(impl WorkRepository + super::reading::InputRepository),
    lease: &Lease,
) -> Result<Job> {
    use crate::domain::error::DomainError;
    if lease.job.frozen.build_fingerprint != crate::BUILD_FINGERPRINT {
        return Err(DomainError::new(
            "build_mismatch",
            "build_fingerprint",
            "worker build does not match frozen run",
        )
        .into());
    }
    let index = lease.job.checkpoint;
    let Some(at) = lease.job.frozen.ticks.get(index as usize) else {
        return Err(DomainError::new("invalid_checkpoint", "checkpoint", "no pending tick").into());
    };
    let mut ctx = lease.job.frozen.request.context.clone();
    ctx.as_of = *at;
    let input = store.load(ctx).await?;
    if input.dataset_hash != lease.job.frozen.dataset_hash {
        return Err(DomainError::new(
            "invariant_violation",
            "dataset_hash",
            "frozen dataset changed",
        )
        .into());
    }
    let snapshot = super::snapshots::build_snapshot(&input)?;
    store.commit_tick(lease, index, snapshot).await
}

pub async fn process_tick_bounded(
    store: &(impl WorkRepository + super::reading::InputRepository),
    lease: &Lease,
) -> Result<Job> {
    tokio::time::timeout(
        std::time::Duration::from_secs(u64::from(
            lease.job.frozen.request.retry.unit_timeout_seconds,
        )),
        process_tick(store, lease),
    )
    .await
    .map_err(|_| super::error::AppError::WorkTimeout)?
}
