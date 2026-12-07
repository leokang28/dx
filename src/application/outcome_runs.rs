//! Bounded outcome computation uses frozen inputs and the existing durable job lease.
use super::{error::Result, outcome_inputs::PreparedOutcomeInput};
use crate::domain::{
    error::DomainError,
    m1_job::M1Job,
    outcome_plan::conflict,
    outcome_request::OutcomeRunRequest,
    outcome_result::{OutcomeResult, calculate_outcomes},
    outcome_version::OutcomeRevisionKind,
    record::Provenance,
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OutcomeRun {
    pub id: Uuid,
    pub plan_hash: String,
    pub episode_id: String,
    pub mode: Mode,
    pub provenance: Provenance,
    pub source_as_of: DateTime<Utc>,
    pub evaluation_as_of: DateTime<Utc>,
    pub visible_from: DateTime<Utc>,
    pub correction_floor: Option<DateTime<Utc>>,
    pub previous_run_id: Option<Uuid>,
    pub revision_kind: OutcomeRevisionKind,
    pub build_fingerprint: String,
    pub rule_version: String,
    pub rule_hash: String,
    pub input_hash: String,
    pub frozen_input_hash: String,
    pub prepared_hash: String,
    pub sealed: bool,
    pub content_hash: Option<String>,
    pub windows: usize,
}
pub trait OutcomeRepository {
    fn create_outcome_job(
        &self,
        request: &OutcomeRunRequest,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn outcome_request(&self, id: Uuid) -> impl Future<Output = Result<OutcomeRunRequest>> + Send;
    fn outcome_input(&self, id: Uuid) -> impl Future<Output = Result<PreparedOutcomeInput>> + Send;
    fn outcome_run(&self, id: Uuid) -> impl Future<Output = Result<OutcomeRun>> + Send;
    fn outcome_result(&self, id: Uuid) -> impl Future<Output = Result<OutcomeResult>> + Send;
    fn stage_outcome(
        &self,
        id: Uuid,
        input: &PreparedOutcomeInput,
        output: &OutcomeResult,
    ) -> impl Future<Output = Result<()>> + Send;
}
pub async fn read_outcome(
    store: &impl OutcomeRepository,
    id: Uuid,
    as_of: DateTime<Utc>,
) -> Result<OutcomeRun> {
    validate_timestamp(as_of, "outcome_read_as_of")?;
    let run = store.outcome_run(id).await?;
    if !run.sealed || run.content_hash.is_none() {
        return Err(
            DomainError::new("not_ready", "outcome_run", "outcome output is not sealed").into(),
        );
    }
    if as_of < run.visible_from {
        return Err(DomainError::new(
            "version_not_visible",
            "outcome_run",
            "explicit outcome version is not visible at the requested clock",
        )
        .into());
    }
    Ok(run)
}
#[derive(Serialize)]
pub struct OutcomeDetail {
    pub run: OutcomeRun,
    pub result: OutcomeResult,
}
pub async fn read_outcome_detail(
    store: &impl OutcomeRepository,
    id: Uuid,
    as_of: DateTime<Utc>,
) -> Result<OutcomeDetail> {
    let run = read_outcome(store, id, as_of).await?;
    let result = store.outcome_result(id).await?;
    result.check_visible(as_of)?;
    if run.content_hash.as_deref() != Some(result.content_hash.as_str())
        || run.prepared_hash != result.content_hash
        || run.input_hash != result.input_hash
        || run.plan_hash != result.plan.content_hash
        || run.episode_id != result.plan.candidate.episode_id
        || run.mode != result.plan.candidate.mode
        || run.provenance != result.plan.candidate.provenance
        || run.rule_version != result.rule_version
        || run.rule_hash != result.rule_hash
        || run.evaluation_as_of != result.evaluation_as_of
        || run.visible_from != result.version.visible_from
        || run.correction_floor != result.version.knowledge_floor()
        || run.previous_run_id
            != result
                .version
                .previous
                .as_ref()
                .map(|previous| previous.run_id)
        || run.revision_kind != result.version.kind
        || run.windows != result.returns.windows.len()
    {
        return Err(conflict("outcome_detail").into());
    }
    Ok(OutcomeDetail { run, result })
}
struct CancelComputation(std::sync::Arc<std::sync::atomic::AtomicBool>);
impl Drop for CancelComputation {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
pub async fn prepare_outcome(
    store: &impl OutcomeRepository,
    id: Uuid,
    stop: watch::Receiver<bool>,
) -> Result<OutcomeResult> {
    let input = store.outcome_input(id).await?;
    let request = store.outcome_request(id).await?;
    input.validate(&request)?;
    if input.build_fingerprint != crate::BUILD_FINGERPRINT {
        return Err(conflict("outcome_build").into());
    }
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _cancel_on_drop = CancelComputation(cancelled.clone());
    let (input, output) = tokio::task::spawn_blocking(move || {
        let mut check = || {
            if *stop.borrow() || cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                Err(DomainError::new(
                    "cancelled",
                    "outcome_compute",
                    "outcome computation cancelled",
                ))
            } else {
                Ok(())
            }
        };
        let output = calculate_outcomes(&input.data, &input.version, &request.rules, &mut check)?;
        Ok::<_, DomainError>((input, output))
    })
    .await
    .map_err(|_| conflict("outcome_compute"))??;
    store.stage_outcome(id, &input, &output).await?;
    Ok(output)
}
