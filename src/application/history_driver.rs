//! Drive one persistent history scope without occupying its dependency-wait slot.
use super::{
    direct_inputs::DirectSource,
    error::{AppError, Result},
    m1_worker::{M1JobRepository, run_m1_owned},
};
use crate::domain::{error::DomainError, m1_job::M1Job};
use chrono::{DateTime, Utc};
use std::time::Duration;
use tokio::{sync::watch, time::Instant};
use uuid::Uuid;

const DATABASE_TIMEOUT: Duration = Duration::from_secs(10);
const FINAL_READ_TIMEOUT: Duration = Duration::from_secs(5);
const IDLE_WAIT: Duration = Duration::from_millis(250);

fn terminal(job: &M1Job) -> bool {
    ["succeeded", "failed", "cancelled"].contains(&job.state.as_str())
}

async fn bounded<T>(future: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(DATABASE_TIMEOUT, future)
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
}

async fn pause(stop: &mut watch::Receiver<bool>, duration: Duration) {
    tokio::select! {
        _ = tokio::time::sleep(duration) => {},
        _ = async {
            if stop.wait_for(|value| *value).await.is_err() {
                std::future::pending::<()>().await;
            }
        } => {},
    }
}

fn remaining(deadline: DateTime<Utc>, local_deadline: Instant) -> Duration {
    // A wall-clock adjustment must never extend the initial immutable budget.
    (deadline - Utc::now())
        .to_std()
        .unwrap_or_default()
        .min(local_deadline.saturating_duration_since(Instant::now()))
}

async fn expire(store: &impl M1JobRepository, id: Uuid) -> Result<M1Job> {
    // Claim performs the server-clock reaper. If its clock has not expired yet,
    // release any claimed lease and report a local timeout, never completion.
    let result = tokio::time::timeout(FINAL_READ_TIMEOUT, async {
        if let Some(lease) = store.claim_m1(Some(id)).await? {
            store.end_m1(&lease, None).await?;
        }
        store.m1_job(id).await
    })
    .await;
    match result {
        Ok(Ok(job)) if terminal(&job) => Ok(job),
        Ok(Err(error)) if !error.retryable() => Err(error),
        _ => Err(AppError::WorkTimeout),
    }
}

/// Finish the parent and its owned children, or return a genuine partial/terminal
/// state on shutdown/failure. Local waiting never renews the stored total deadline.
pub async fn drive_history(
    store: &impl M1JobRepository,
    sources: &impl DirectSource,
    id: Uuid,
    mut stop: watch::Receiver<bool>,
) -> Result<M1Job> {
    let initial = bounded(store.m1_job(id)).await?;
    if initial.kind != "theme_history" {
        return Err(DomainError::invalid("history_job", "history parent required").into());
    }
    if terminal(&initial) || *stop.borrow() {
        return Ok(initial);
    }
    let deadline = initial.deadline_at;
    let local_deadline = Instant::now() + (deadline - Utc::now()).to_std().unwrap_or_default();
    let mut consecutive_errors = 0_u32;
    loop {
        let budget = remaining(deadline, local_deadline);
        if budget.is_zero() {
            return expire(store, id).await;
        }
        let step = tokio::time::timeout(budget, async {
            let parent = bounded(store.m1_job(id)).await?;
            if parent.kind != "theme_history" || parent.deadline_at != deadline {
                return Err(DomainError::new(
                    "context_conflict",
                    "history_deadline",
                    "persistent history identity or deadline changed",
                )
                .into());
            }
            if terminal(&parent) || *stop.borrow() {
                return Ok(Some(parent));
            }
            if let Some(lease) = bounded(store.claim_m1(Some(id))).await? {
                // The existing worker retains lease heartbeats and graceful
                // shutdown/release semantics for both the parent and its child.
                run_m1_owned(store, sources, lease, stop.clone()).await?;
            } else {
                pause(&mut stop, IDLE_WAIT).await;
            }
            Ok::<Option<M1Job>, AppError>(None)
        })
        .await;
        let error = match step {
            Ok(Ok(Some(parent))) => return Ok(parent),
            Ok(Ok(None)) => {
                consecutive_errors = 0;
                continue;
            }
            Err(_) => return expire(store, id).await,
            Ok(Err(error)) if error.code() == "ownership_lost" => continue,
            Ok(Err(error)) if !error.retryable() || *stop.borrow() => return Err(error),
            Ok(Err(error)) => error,
        };
        consecutive_errors = consecutive_errors.saturating_add(1);
        let base = 250_u64 << consecutive_errors.saturating_sub(1).min(3);
        let salt = u64::from(u32::from_be_bytes(id.as_bytes()[..4].try_into().unwrap()));
        let jitter = salt.wrapping_add(u64::from(consecutive_errors)) % (base / 2 + 1);
        let wait =
            Duration::from_millis(base / 2 + jitter).min(remaining(deadline, local_deadline));
        tracing::warn!(parent_id=%id,error_code=error.code(),consecutive_errors,wait_ms=wait.as_millis(),"history driver temporarily unavailable");
        pause(&mut stop, wait).await;
    }
}
