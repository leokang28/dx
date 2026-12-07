use crate::{
    application::{
        direct_inputs::*,
        error::{AppError, Result},
    },
    domain::{m1_job::*, replay::RetryPolicy},
};
use tokio::sync::watch;
use uuid::Uuid;

pub trait M1JobRepository:
    DirectInputRepository
    + super::member_runs::MemberRepository
    + super::episode_runs::EpisodeRepository
    + super::state_runs::StateRepository
    + super::outcome_runs::OutcomeRepository
    + super::history_runs::HistoryRepository
    + super::research_runs::ResearchRepository
    + super::research_persistence::ResearchPersistenceRepository
    + super::comparison_prediction_publication::ComparisonPredictionReadRepository
    + super::comparison_statistics_persistence::ComparisonStatisticsRepository
    + super::comparison_model_persistence::ComparisonModelRepository
    + super::comparison_prediction_persistence::ComparisonPredictionRepository
    + super::comparison_summary_persistence::ComparisonSummaryRepository
{
    fn create_capture_job(
        &self,
        request: &CaptureJobRequest,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn m1_job(&self, id: Uuid) -> impl Future<Output = Result<M1Job>> + Send;
    fn claim_m1(&self, id: Option<Uuid>) -> impl Future<Output = Result<Option<M1Lease>>> + Send;
    fn heartbeat_m1(&self, lease: &M1Lease) -> impl Future<Output = Result<()>> + Send;
    fn commit_m1(
        &self,
        lease: &M1Lease,
        commit: M1Commit,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn end_m1(
        &self,
        lease: &M1Lease,
        error: Option<(&str, bool)>,
    ) -> impl Future<Output = Result<M1Job>> + Send;
    fn cancel_m1(&self, id: Uuid) -> impl Future<Output = Result<M1Job>> + Send;
}

async fn capture_step(
    store: &impl M1JobRepository,
    sources: &impl DirectSource,
    lease: &M1Lease,
) -> Result<M1Job> {
    let manifest = store.manifest(lease.job.manifest_id).await?;
    if lease.job.checkpoint == manifest.plan.units.len() {
        return store.commit_m1(lease, M1Commit::InputManifest).await;
    }
    if let Some(unit) = store.sealed_unit(manifest.id, lease.job.checkpoint).await? {
        sources.reread(&unit).await?;
        return store.commit_m1(lease, M1Commit::InputUnit(unit.id)).await;
    }
    let scope = manifest
        .plan
        .units
        .get(lease.job.checkpoint)
        .ok_or_else(|| {
            crate::domain::error::DomainError::invalid("checkpoint", "invalid capture checkpoint")
        })?;
    let capture = sources.capture(scope).await?;
    let unit = store
        .start_unit(manifest.id, lease.job.checkpoint, &capture)
        .await?;
    let result = async {
        for (index, page) in capture.members.chunks(1024).enumerate() {
            store.stage_page(unit, index, page).await?;
        }
        store.commit_m1(lease, M1Commit::InputUnit(unit)).await
    }
    .await;
    if result.is_err() {
        let _ = store.fail_unit(unit).await;
    }
    result
}
async fn execute(
    store: &impl M1JobRepository,
    sources: &impl DirectSource,
    mut lease: M1Lease,
    stop: watch::Receiver<bool>,
) -> Result<M1Job> {
    let mut research = None;
    let mut comparison = super::comparison_worker::State::default();
    loop {
        if *stop.borrow() {
            return store.end_m1(&lease, None).await;
        }
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(u64::from(lease.job.retry.unit_timeout_seconds)),
            async {
                if lease.job.kind == "research_comparison" {
                    Box::pin(super::comparison_worker::step(
                        store,
                        &lease,
                        &mut comparison,
                        stop.clone(),
                    ))
                    .await
                } else if lease.job.kind == "research_experiment" {
                    Box::pin(super::research_worker::step(
                        store,
                        &lease,
                        &mut research,
                        stop.clone(),
                    ))
                    .await
                } else {
                    // Bound the dispatcher's poll frame as more job kinds are
                    // added. This is still an owned future: timeout/cancellation
                    // drops the step, without detaching work from its lease.
                    Box::pin(execute_step(store, sources, &lease, &stop)).await
                }
            },
        )
        .await
        .unwrap_or(Err(AppError::WorkTimeout));
        match result {
            Ok(job) => {
                tracing::info!(job_id=%job.id,checkpoint=job.checkpoint,state=%job.state,"M1 unit committed");
                if job.state != "running" {
                    return Ok(job);
                }
                lease.job = job;
            }
            Err(error) => {
                if let AppError::Storage { code, retryable } = &error {
                    tracing::warn!(job_id=%lease.job.id,checkpoint=lease.job.checkpoint,sqlstate=%code,retryable,"M1 unit database failure");
                }
                if error.code() == "ownership_lost" {
                    return Err(error);
                }
                return store
                    .end_m1(&lease, Some((error.code(), error.retryable())))
                    .await;
            }
        }
    }
}
async fn execute_step(
    store: &impl M1JobRepository,
    sources: &impl DirectSource,
    lease: &M1Lease,
    stop: &watch::Receiver<bool>,
) -> Result<M1Job> {
    if lease.job.kind == "theme_history" {
        // Keep the history coordinator's source-freezing future off every
        // existing job kind's stack; cancellation still drops the owned future.
        return Box::pin(super::history_worker::step(store, lease, stop.clone())).await;
    }
    if lease.job.kind == "capture_inputs" {
        return capture_step(store, sources, lease).await;
    }
    if lease.job.kind == "theme_outcomes" {
        if lease.job.checkpoint != 0 || lease.job.total_units != 1 {
            return Err(crate::domain::error::DomainError::invalid(
                "checkpoint",
                "invalid outcome checkpoint",
            )
            .into());
        }
        let mut shutdown = stop.clone();
        let output = tokio::select! {
            biased;
            _ = async { if shutdown.wait_for(|value| *value).await.is_err() { std::future::pending::<()>().await; } } => return store.end_m1(lease, None).await,
            result = super::outcome_runs::prepare_outcome(store, lease.job.id, stop.clone()) => result?,
        };
        return store
            .commit_m1(
                lease,
                M1Commit::OutcomeRun {
                    id: lease.job.id,
                    output: Box::new(output),
                },
            )
            .await;
    }
    if lease.job.kind == "theme_states" {
        if lease.job.checkpoint != 0 || lease.job.total_units != 1 {
            return Err(crate::domain::error::DomainError::invalid(
                "checkpoint",
                "invalid state checkpoint",
            )
            .into());
        }
        let mut shutdown = stop.clone();
        let output = tokio::select! {
            biased;
            _ = async { if shutdown.wait_for(|value| *value).await.is_err() { std::future::pending::<()>().await; } } => return store.end_m1(lease, None).await,
            result = super::state_runs::prepare_state(store, lease.job.id, stop.clone()) => result?,
        };
        return store
            .commit_m1(
                lease,
                M1Commit::StateRun {
                    id: lease.job.id,
                    output: Box::new(output),
                },
            )
            .await;
    }
    if lease.job.kind == "theme_episodes" {
        if lease.job.checkpoint != 0 || lease.job.total_units != 1 {
            return Err(crate::domain::error::DomainError::invalid(
                "checkpoint",
                "invalid episode checkpoint",
            )
            .into());
        }
        let mut shutdown = stop.clone();
        let output = tokio::select! {
            biased;
            _ = async { if shutdown.wait_for(|value| *value).await.is_err() { std::future::pending::<()>().await; } } => return store.end_m1(lease, None).await,
            result = super::episode_runs::prepare_episode(store, lease.job.id, stop.clone()) => result?,
        };
        return store
            .commit_m1(
                lease,
                M1Commit::EpisodeRun {
                    id: lease.job.id,
                    output: Box::new(output),
                },
            )
            .await;
    }
    if lease.job.kind == "theme_members" {
        if lease.job.checkpoint != 0 || lease.job.total_units != 1 {
            return Err(crate::domain::error::DomainError::invalid(
                "checkpoint",
                "invalid member checkpoint",
            )
            .into());
        }
        let mut shutdown = stop.clone();
        let output = tokio::select! {
            biased;
            _ = async {
                if shutdown.wait_for(|value| *value).await.is_err() {
                    std::future::pending::<()>().await;
                }
            } => return store.end_m1(lease, None).await,
            result = super::member_runs::prepare_members(store, lease.job.id, stop.clone()) => result?,
        };
        return store
            .commit_m1(
                lease,
                M1Commit::MemberRun {
                    id: lease.job.id,
                    output: Box::new(output),
                },
            )
            .await;
    }
    if lease.job.kind == "theme_evidence" {
        if lease.job.checkpoint != 0 || lease.job.total_units != 1 {
            return Err(crate::domain::error::DomainError::invalid(
                "checkpoint",
                "invalid theme checkpoint",
            )
            .into());
        }
        // Staging is immutable and resumable. Stop before publication, even while
        // a batch waits for a database lock; dropping its transaction rolls it back.
        let mut shutdown = stop.clone();
        let output = tokio::select! {
            biased;
            _ = async {
                if shutdown.wait_for(|value| *value).await.is_err() {
                    std::future::pending::<()>().await;
                }
            } => return store.end_m1(lease, None).await,
            result = super::theme_runs::prepare_theme(store, lease.job.id) => result?,
        };
        return store
            .commit_m1(
                lease,
                M1Commit::ThemeRun {
                    id: lease.job.id,
                    output: Box::new(output),
                },
            )
            .await;
    }
    if lease.job.kind != "candidate_report" {
        return Err(
            crate::domain::error::DomainError::invalid("kind", "unsupported M1 task kind").into(),
        );
    }
    let request = store.report_request(lease.job.id).await?;
    let commit = match lease.job.checkpoint {
        0 => {
            let (run, similarities) = super::news_discovery::prepare_news(
                store,
                sources,
                request.news_request(lease.job.id),
            )
            .await?;
            M1Commit::NewsRun {
                id: run.id,
                similarities,
            }
        }
        1 => {
            let (run, output) = super::market_discovery::prepare_market(
                store,
                sources,
                request.market_request(lease.job.id),
            )
            .await?;
            M1Commit::MarketRun {
                id: run.id,
                output: Box::new(output),
            }
        }
        2 => M1Commit::Report {
            id: lease.job.id,
            summary: Box::new(super::daily_report::prepare_report(store, lease.job.id).await?),
        },
        _ => {
            return Err(crate::domain::error::DomainError::invalid(
                "checkpoint",
                "invalid report checkpoint",
            )
            .into());
        }
    };
    store.commit_m1(lease, commit).await
}
pub async fn run_m1_owned(
    store: &impl M1JobRepository,
    sources: &impl DirectSource,
    lease: M1Lease,
    stop: watch::Receiver<bool>,
) -> Result<M1Job> {
    let work = execute(store, sources, lease.clone(), stop);
    tokio::pin!(work);
    let mut heartbeat = tokio::time::interval(std::time::Duration::from_secs(u64::from(
        lease.job.retry.heartbeat_seconds,
    )));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Keep polling work while heartbeat waits for its transaction's row lock.
    // Awaiting heartbeat inside the tick branch would suspend the lock owner.
    let pulse = async {
        loop {
            heartbeat.tick().await;
            if let Err(error) = store.heartbeat_m1(&lease).await {
                if !error.retryable() {
                    return error;
                }
                tracing::warn!(job_id=%lease.job.id,code=error.code(),"M1 heartbeat unavailable");
            }
        }
    };
    tokio::pin!(pulse);
    let result = tokio::select! {
        biased;
        result=&mut work=>result,
        error=&mut pulse=>Err(error),
    };
    // Cancellation can win while a bounded read fails before the next pulse.
    // Both paths resolve the same persisted terminal state; a new generation
    // must still reject this worker, even when its replacement has finished.
    if let Err(error) = &result
        && error.code() == "ownership_lost"
    {
        let current = store.m1_job(lease.job.id).await?;
        if current.generation == lease.job.generation
            && ["succeeded", "failed", "cancelled", "waiting"].contains(&current.state.as_str())
        {
            return Ok(current);
        }
    }
    result
}
pub async fn run_m1_worker(
    store: &impl M1JobRepository,
    sources: &impl DirectSource,
    mut stop: watch::Receiver<bool>,
    once: bool,
    job: Option<Uuid>,
) -> Result<()> {
    loop {
        if *stop.borrow() {
            return Ok(());
        }
        match store.claim_m1(job).await {
            Ok(Some(lease)) => {
                let result = run_m1_owned(store, sources, lease, stop.clone()).await;
                if once {
                    result?;
                    return Ok(());
                }
                if let Err(error) = result {
                    tracing::warn!(code = error.code(), "M1 attempt ended");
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
                tracing::warn!(code = error.code(), "M1 claim unavailable");
            }
        }
        tokio::select! {_=tokio::time::sleep(std::time::Duration::from_millis(500))=>{},changed=stop.changed()=>{if changed.is_err(){return Ok(());}}}
    }
}
pub fn retry_delay(retry: &RetryPolicy, job: Uuid, attempt: i32) -> u32 {
    let exponent = (attempt - 1).clamp(0, 10) as u32;
    let base = retry
        .backoff_seconds
        .saturating_mul(1 << exponent)
        .min(retry.max_backoff_seconds);
    let salt = u32::from_be_bytes(job.as_bytes()[..4].try_into().expect("uuid prefix"));
    (base / 2 + salt.wrapping_add(attempt as u32) % (base / 2 + 1)).max(1)
}
