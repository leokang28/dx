//! Durable episode calculation uses frozen local inputs and the existing task lease.
use super::error::Result;
use crate::domain::{
    episode_contract::{EpisodeContext, conflict},
    episode_inputs::EpisodeInputs,
    episode_request::EpisodeRunRequest,
    episode_tracking::{EpisodeStep, track_episodes},
    m1_job::M1Job,
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EpisodeRun {
    pub id: Uuid,
    pub previous_run_id: Option<Uuid>,
    pub context: EpisodeContext,
    pub input_hash: String,
    pub prepared_hash: String,
    pub sealed: bool,
    pub content_hash: Option<String>,
    pub snapshots: usize,
    pub relations: usize,
    pub frontier: usize,
    pub expiries: usize,
    pub coverage: crate::domain::episode_inputs::EpisodeCoverage,
    pub limitations: Vec<String>,
}

pub async fn read_episode(
    store: &impl EpisodeRepository,
    id: Uuid,
    as_of: chrono::DateTime<chrono::Utc>,
) -> Result<EpisodeRun> {
    let run = store.episode_run(id).await?;
    if !run.sealed || run.content_hash.is_none() {
        return Err(crate::domain::error::DomainError::new(
            "not_ready",
            "episode_run",
            "episode output is not sealed",
        )
        .into());
    }
    if run.context.as_of != as_of {
        return Err(conflict("episode_read_context").into());
    }
    Ok(run)
}

pub trait EpisodeRepository {
    fn create_episode_job(
        &self,
        request: &EpisodeRunRequest,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn episode_request(&self, id: Uuid) -> impl Future<Output = Result<EpisodeRunRequest>> + Send;
    fn episode_input(&self, id: Uuid) -> impl Future<Output = Result<EpisodeInputs>> + Send;
    fn episode_run(&self, id: Uuid) -> impl Future<Output = Result<EpisodeRun>> + Send;
    fn episode_step(&self, id: Uuid) -> impl Future<Output = Result<EpisodeStep>> + Send;
    fn stage_episode(
        &self,
        id: Uuid,
        input: &EpisodeInputs,
        step: &EpisodeStep,
    ) -> impl Future<Output = Result<()>> + Send;
}

struct CancelComputation(std::sync::Arc<std::sync::atomic::AtomicBool>);
impl Drop for CancelComputation {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub async fn prepare_episode(
    store: &impl EpisodeRepository,
    id: Uuid,
    stop: watch::Receiver<bool>,
) -> Result<EpisodeStep> {
    let input = store.episode_input(id).await?;
    if input.context.build_fingerprint != crate::BUILD_FINGERPRINT {
        return Err(conflict("episode_build").into());
    }
    // Keep lease heartbeats responsive while exact matching consumes CPU.
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _cancel_on_drop = CancelComputation(cancelled.clone());
    let mut handle = tokio::task::spawn_blocking(move || {
        let step = track_episodes(&input, || {
            *stop.borrow() || cancelled.load(std::sync::atomic::Ordering::Relaxed)
        })?;
        Ok::<_, crate::domain::error::DomainError>((input, step))
    });
    let (input, step) = (&mut handle)
        .await
        .map_err(|_| conflict("episode_compute"))??;
    store.stage_episode(id, &input, &step).await?;
    Ok(step)
}
