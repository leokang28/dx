//! Research CLI orchestration over the same durable ports used by the worker.
use crate::{
    application::{
        error::{AppError, Result},
        m1_worker::{M1JobRepository, run_m1_worker},
        research_persistence::ResearchPersistenceRepository,
        research_runs::ResearchRepository,
        theme_runs::FrozenEvidenceOnly,
    },
    domain::{m1_job::M1Job, research_request::ResearchRunRequest, state_inputs::conflict},
    infrastructure::facts::PgStore,
};
use tokio::sync::watch;
use uuid::Uuid;

pub async fn checked_job(store: &PgStore, id: Uuid) -> Result<M1Job> {
    let job = tokio::time::timeout(std::time::Duration::from_secs(10), store.m1_job(id))
        .await
        .map_err(|_| AppError::WorkTimeout)??;
    if job.kind != "research_experiment" {
        return Err(conflict("research_job").into());
    }
    Ok(job)
}

pub async fn execute(
    store: PgStore,
    request: ResearchRunRequest,
    run: bool,
    stop: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let registered = store.create_research_job(&request).await?;
    let error = if run && !["succeeded", "failed", "cancelled"].contains(&registered.state.as_str())
    {
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(registered.id))
            .await
            .err()
    } else {
        None
    };
    let job = checked_job(&store, registered.id).await?;
    let result = if job.state == "succeeded" {
        Some(store.research_result(job.id).await?)
    } else {
        None
    };
    println!(
        "{}",
        serde_json::to_string(
            &serde_json::json!({"job":job,"result":result,"error":error.as_ref().map(AppError::code)})
        )?
    );
    if let Some(error) = error {
        return Err(error.into());
    }
    if run && job.state != "succeeded" {
        anyhow::bail!("research_not_complete: inspect persistent task status");
    }
    Ok(())
}
