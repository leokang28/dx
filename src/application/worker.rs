use super::{error::Result, reading::InputRepository, replay::*};
use crate::domain::replay::{Job, Lease};
use tokio::{
    sync::watch,
    time::{Duration, MissedTickBehavior},
};

pub trait WorkerStore:
    JobRepository
    + LeaseRepository
    + WorkRepository
    + RecoveryRepository
    + ControlRepository
    + FinishRepository
    + InputRepository
{
}
impl<
    T: JobRepository
        + LeaseRepository
        + WorkRepository
        + RecoveryRepository
        + ControlRepository
        + FinishRepository
        + InputRepository,
> WorkerStore for T
{
}

async fn execute(
    store: &impl WorkerStore,
    mut lease: Lease,
    stop: watch::Receiver<bool>,
) -> Result<Job> {
    loop {
        if lease.job.checkpoint == lease.job.tick_count {
            return store.finish(&lease).await;
        }
        if *stop.borrow() {
            return store.release(&lease).await;
        }
        let started = std::time::Instant::now();
        match process_tick_bounded(store, &lease).await {
            Ok(job) => {
                tracing::info!(job_id=%job.id,generation=lease.generation,checkpoint=job.checkpoint,elapsed_ms=started.elapsed().as_millis() as u64,"replay tick committed");
                lease.job = job;
            }
            Err(error) => {
                tracing::warn!(job_id=%lease.job.id,generation=lease.generation,code=error.code(),retryable=error.retryable(),"replay tick failed");
                if error.code() == "ownership_lost" {
                    return Err(error);
                }
                let job = store
                    .fail_attempt(&lease, error.code(), error.retryable())
                    .await?;
                if job.state != "running" {
                    return Ok(job);
                }
                lease.job = job;
            }
        }
    }
}

async fn run_owned(
    store: &impl WorkerStore,
    lease: Lease,
    stop: watch::Receiver<bool>,
) -> Result<Job> {
    let heartbeat_lease = lease.clone();
    let mut heartbeat = tokio::time::interval(Duration::from_secs(u64::from(
        lease.job.frozen.request.retry.heartbeat_seconds,
    )));
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let execution = execute(store, lease, stop);
    tokio::pin!(execution);
    // A heartbeat may wait for the transaction owned by execution. Both
    // futures must keep advancing while that lock is held.
    let pulse = async {
        loop {
            heartbeat.tick().await;
            if let Err(error) = store.heartbeat(&heartbeat_lease).await {
                if !error.retryable() {
                    return error;
                }
                tracing::warn!(job_id=%heartbeat_lease.job.id,generation=heartbeat_lease.generation,code=error.code(),"heartbeat temporarily unavailable");
            }
        }
    };
    tokio::pin!(pulse);
    tokio::select! {
        biased;
        result=&mut execution=>result,
        error=&mut pulse=>{
            if error.code()=="ownership_lost" {
                let current=store.job(heartbeat_lease.job.id).await?;
                if current.generation==heartbeat_lease.generation && ["succeeded","failed","cancelled"].contains(&current.state.as_str()) {return Ok(current);}
            }
            Err(error)
        }
    }
}

pub async fn run_worker(
    store: &impl WorkerStore,
    mut stop: watch::Receiver<bool>,
    once: bool,
) -> Result<()> {
    loop {
        if *stop.borrow() {
            return Ok(());
        }
        match store.claim().await {
            Ok(Some(lease)) => {
                tracing::info!(job_id=%lease.job.id,generation=lease.generation,attempt=lease.job.attempt_count,"replay claimed");
                match run_owned(store, lease, stop.clone()).await {
                    Ok(job) => {
                        tracing::info!(job_id=%job.id,state=%job.state,checkpoint=job.checkpoint,"replay attempt ended")
                    }
                    Err(error) => tracing::warn!(
                        code = error.code(),
                        "replay ownership ended; durable lease governs recovery"
                    ),
                }
                if once {
                    return Ok(());
                }
            }
            Ok(None) => {
                if once {
                    return Ok(());
                }
            }
            Err(error) => {
                if once || !error.retryable() {
                    return Err(error);
                }
                tracing::warn!(code = error.code(), "replay claim temporarily unavailable");
            }
        }
        tokio::select! {_ = tokio::time::sleep(Duration::from_millis(500))=>{}, changed=stop.changed()=>{if changed.is_err(){return Ok(());}}}
    }
}
