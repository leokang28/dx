//! Comparison task control uses the original durable worker and immutable intent.
use crate::{
    application::{
        comparison_request::ComparisonRequest,
        comparison_runs::ComparisonRepository,
        error::{AppError, Result},
        m1_worker::{M1JobRepository, run_m1_worker},
        theme_runs::FrozenEvidenceOnly,
    },
    domain::{m1_job::M1Job, state_inputs::conflict},
    infrastructure::facts::PgStore,
};
use serde::Serialize;
use std::io::Write;
use tokio::sync::watch;
use uuid::Uuid;

/// Delivery failure does not undo already committed task facts.
pub fn write_json(value: &impl Serialize) -> anyhow::Result<()> {
    let mut output = std::io::stdout().lock();
    serde_json::to_writer(&mut output, value)?;
    writeln!(output)?;
    output.flush()?;
    Ok(())
}
pub async fn checked_job(store: &PgStore, id: Uuid) -> Result<M1Job> {
    let job = tokio::time::timeout(std::time::Duration::from_secs(10), store.m1_job(id))
        .await
        .map_err(|_| AppError::WorkTimeout)??;
    if job.kind != "research_comparison" {
        return Err(conflict("comparison_job").into());
    }
    Ok(job)
}
pub async fn cancel(store: &PgStore, id: Uuid) -> Result<M1Job> {
    checked_job(store, id).await?;
    tokio::time::timeout(std::time::Duration::from_secs(10), store.cancel_m1(id))
        .await
        .map_err(|_| AppError::WorkTimeout)?
}

#[derive(Serialize)]
struct Execution<'a> {
    /// Engineering state only. Model/ability/research conclusions require body reads.
    job: &'a M1Job,
    error: Option<&'a str>,
}
pub async fn execute(
    store: PgStore,
    request: ComparisonRequest,
    run: bool,
    stop: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let registered = store.create_comparison_job(&request).await?;
    let error = if run && !["succeeded", "failed", "cancelled"].contains(&registered.state.as_str())
    {
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(registered.id))
            .await
            .err()
    } else {
        None
    };
    let job = checked_job(&store, registered.id).await?;
    write_json(&Execution {
        job: &job,
        error: error.as_ref().map(AppError::code),
    })?;
    if let Some(error) = error {
        return Err(error.into());
    }
    if run && job.state != "succeeded" {
        anyhow::bail!("comparison_not_complete: inspect persistent task status");
    }
    Ok(())
}
