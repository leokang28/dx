//! State computation freezes all sources before durable execution and publishes atomically.
use super::{error::Result, state_inputs::PreparedStateInput};
use crate::domain::{
    m1_job::M1Job,
    state_inputs::conflict,
    state_request::StateRunRequest,
    state_tracking::{StateResult, track_states_cancellable},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StateRun {
    pub id: Uuid,
    pub episode_id: String,
    pub mode: crate::domain::time::Mode,
    pub provenance: crate::domain::record::Provenance,
    pub first_as_of: DateTime<Utc>,
    pub last_as_of: DateTime<Utc>,
    pub policy_hash: String,
    pub build_fingerprint: String,
    pub rule_version: String,
    pub rule_hash: String,
    pub input_hash: String,
    pub frozen_input_hash: String,
    pub prepared_hash: String,
    pub sealed: bool,
    pub content_hash: Option<String>,
    pub snapshots: usize,
    pub limitations: Vec<String>,
}

pub async fn read_state(
    store: &impl StateRepository,
    id: Uuid,
    as_of: DateTime<Utc>,
) -> Result<StateRun> {
    let run = store.state_run(id).await?;
    if !run.sealed || run.content_hash.is_none() {
        return Err(crate::domain::error::DomainError::new(
            "not_ready",
            "state_run",
            "state output is not sealed",
        )
        .into());
    }
    if run.last_as_of != as_of {
        return Err(conflict("state_read_context").into());
    }
    Ok(run)
}

pub trait StateRepository {
    fn create_state_job(
        &self,
        request: &StateRunRequest,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn state_request(&self, id: Uuid) -> impl Future<Output = Result<StateRunRequest>> + Send;
    fn state_input(&self, id: Uuid) -> impl Future<Output = Result<PreparedStateInput>> + Send;
    fn state_run(&self, id: Uuid) -> impl Future<Output = Result<StateRun>> + Send;
    fn state_result(&self, id: Uuid) -> impl Future<Output = Result<StateResult>> + Send;
    fn stage_state(
        &self,
        id: Uuid,
        input: &PreparedStateInput,
        output: &StateResult,
    ) -> impl Future<Output = Result<()>> + Send;
}

struct CancelComputation(std::sync::Arc<std::sync::atomic::AtomicBool>);
impl Drop for CancelComputation {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub async fn prepare_state(
    store: &impl StateRepository,
    id: Uuid,
    stop: watch::Receiver<bool>,
) -> Result<StateResult> {
    let input = store.state_input(id).await?;
    let request = store.state_request(id).await?;
    input.validate(&request)?;
    if input.build_fingerprint != crate::BUILD_FINGERPRINT {
        return Err(conflict("state_build").into());
    }
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _cancel_on_drop = CancelComputation(cancelled.clone());
    let (input, output) = tokio::task::spawn_blocking(move || {
        let output = track_states_cancellable(
            &input.input,
            &request.rules,
            input.previous.as_ref(),
            || *stop.borrow() || cancelled.load(std::sync::atomic::Ordering::Relaxed),
        )?;
        Ok::<_, crate::domain::error::DomainError>((input, output))
    })
    .await
    .map_err(|_| conflict("state_compute"))??;
    store.stage_state(id, &input, &output).await?;
    Ok(output)
}
