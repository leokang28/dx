//! Reuse M1 ownership and budgets; retain one validated frozen input per attempt.
use super::{
    error::Result, m1_worker::M1JobRepository, research_runs::ResearchRegistration,
    research_samples::ResearchSampleBatch,
};
use crate::domain::{
    m1_job::{M1Job, M1Lease},
    state_inputs::conflict,
};
use std::sync::Arc;
use tokio::sync::watch;

async fn prepare(
    store: &impl M1JobRepository,
    lease: &M1Lease,
    frozen: &mut Option<Arc<ResearchRegistration>>,
) -> Result<Option<ResearchSampleBatch>> {
    if frozen.is_none() {
        *frozen = Some(Arc::new(store.research_registration(lease.job.id).await?));
    }
    let registration = frozen.as_ref().expect("loaded registration");
    let batches = registration.prepared.preparation.batches.len();
    if registration.job_id != lease.job.id
        || lease.job.kind != "research_experiment"
        || registration.prepared.build_fingerprint != crate::BUILD_FINGERPRINT
        || lease.job.build_fingerprint != crate::BUILD_FINGERPRINT
        || registration.request.retry != lease.job.retry
        || lease.job.total_units != batches + 1
        || lease.job.checkpoint > batches
    {
        return Err(conflict("research_worker_context").into());
    }
    if lease.job.checkpoint == batches {
        return Ok(None);
    }
    let registration = Arc::clone(registration);
    let ordinal = lease.job.checkpoint;
    // Pure, capacity-bounded CPU work has no publication authority. Keeping it
    // off the async executor lets heartbeats and shutdown continue to be polled.
    tokio::task::spawn_blocking(move || {
        registration
            .prepared
            .batch(ordinal, &registration.request.rules)
            .map(Some)
    })
    .await
    .map_err(|_| conflict("research_batch_task"))?
}

pub(super) async fn step(
    store: &impl M1JobRepository,
    lease: &M1Lease,
    frozen: &mut Option<Arc<ResearchRegistration>>,
    mut stop: watch::Receiver<bool>,
) -> Result<M1Job> {
    let batch = tokio::select! {
        biased;
        _ = async {
            if stop.wait_for(|value| *value).await.is_err() {
                std::future::pending::<()>().await;
            }
        } => return store.end_m1(lease, None).await,
        result = prepare(store, lease, frozen) => result?,
    };
    // Graceful stop may finish this bounded atomic unit. Cancellation, expired
    // deadline or takeover is always fenced again inside the write transaction.
    match batch {
        Some(batch) => store.commit_research_batch(lease, &batch).await,
        None => store.seal_research(lease).await,
    }
}
