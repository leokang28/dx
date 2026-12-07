//! Execute the original fixed plan through existing preparations and fenced writers.
use super::{
    comparison_b0_preparation::{PreparedComparisonB0, prepare_comparison_b0},
    comparison_linear_preparation::{PreparedComparisonCandidates, prepare_comparison_candidates},
    comparison_model::{ComparisonModelInput, freeze_comparison_model},
    comparison_model_restoration::{RestoredComparisonModels, restore_comparison_models},
    comparison_prediction_preparation::{
        PreparedComparisonPrediction, prepare_comparison_prediction,
    },
    comparison_runs::ComparisonRegistration,
    comparison_samples::size,
    comparison_statistics_preparation::{
        PreparedComparisonStatistics, prepare_comparison_statistics,
    },
    comparison_summary_preparation::{PreparedComparisonSummary, prepare_comparison_summary},
    comparison_training::{ComparisonTraining, prepare_comparison_training},
    comparison_tuning_preparation::{PreparedComparisonTuning, prepare_comparison_tuning},
    comparison_work_plan::ComparisonWorkKind,
    error::Result,
    m1_worker::M1JobRepository,
};
use crate::domain::{
    m1_job::{M1Job, M1Lease},
    research_capabilities::ResearchBaseline,
    state_inputs::conflict,
};
use tokio::sync::watch;

#[derive(Default)]
pub(super) struct State {
    registration: Option<ComparisonRegistration>,
    // Actual complete-model authority is reused only between prediction units.
    // Every prediction consumer still rechecks its physical publications.
    models: Option<RestoredComparisonModels>,
}

enum Prepared {
    Statistics {
        training: ComparisonTraining,
        batch: PreparedComparisonStatistics,
    },
    B0 {
        training: ComparisonTraining,
        model: PreparedComparisonB0,
    },
    Linear {
        training: ComparisonTraining,
        candidates: PreparedComparisonCandidates,
        tuning: PreparedComparisonTuning,
    },
    Prediction(PreparedComparisonPrediction),
    Summary(Box<PreparedComparisonSummary>),
}

async fn prepare(
    store: &impl M1JobRepository,
    lease: &M1Lease,
    state: &mut State,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<Box<Prepared>> {
    check()?;
    if state.registration.is_none() {
        state.registration = Some(store.comparison_registration(lease.job.id).await?);
    }
    let reg = state
        .registration
        .as_ref()
        .expect("restored comparison registration");
    let plan = reg.header().plan();
    if reg.job_id() != lease.job.id
        || lease.job.kind != "research_comparison"
        || plan.build_fingerprint != crate::BUILD_FINGERPRINT
        || lease.job.build_fingerprint != crate::BUILD_FINGERPRINT
        || reg.request().retry != lease.job.retry
        || plan.units().len() != lease.job.total_units
    {
        return Err(conflict("comparison_worker_context").into());
    }
    let unit = plan
        .units()
        .get(lease.job.checkpoint)
        .ok_or_else(|| conflict("comparison_worker_checkpoint"))?;
    if unit.ordinal != lease.job.checkpoint {
        return Err(conflict("comparison_worker_checkpoint").into());
    }
    if !matches!(unit.work, ComparisonWorkKind::Prediction { .. }) {
        state.models = None;
    }
    check()?;
    let prepared = match &unit.work {
        ComparisonWorkKind::Statistics { batch, .. } => {
            let training = prepare_comparison_training(store, reg, check).await?;
            let batch = prepare_comparison_statistics(store, reg, &training, *batch, check).await?;
            Prepared::Statistics { training, batch }
        }
        ComparisonWorkKind::Model { baseline, .. } => {
            // The first zero-input B0 has no physical Train yet. Its original
            // writer atomically publishes this complete empty Train with B0.
            let training = prepare_comparison_training(store, reg, check).await?;
            let reserved = size(&training, reg.request().rules.maximum_frozen_bytes)?;
            if *baseline == ResearchBaseline::B0 {
                let model = prepare_comparison_b0(store, reg, reserved, check).await?;
                Prepared::B0 { training, model }
            } else {
                let candidates =
                    prepare_comparison_candidates(store, reg, *baseline, reserved, check).await?;
                let tuning =
                    prepare_comparison_tuning(store, reg, &candidates, reserved, check).await?;
                Prepared::Linear {
                    training,
                    candidates,
                    tuning,
                }
            }
        }
        ComparisonWorkKind::Prediction { .. } => {
            if state.models.is_none() {
                state.models = Some(restore_comparison_models(store, reg, 0, check).await?);
            }
            let models = state.models.as_ref().expect("restored original models");
            let page =
                prepare_comparison_prediction(store, reg, models, unit.ordinal, 0, check).await?;
            Prepared::Prediction(page)
        }
        ComparisonWorkKind::Summary => Prepared::Summary(Box::new(
            prepare_comparison_summary(store, reg, 0, check).await?,
        )),
    };
    check()?;
    Ok(Box::new(prepared))
}

async fn publish(
    store: &impl M1JobRepository,
    lease: &M1Lease,
    state: &State,
    prepared: &Prepared,
) -> Result<M1Job> {
    let reg = state.registration.as_ref().expect("prepared registration");
    match prepared {
        Prepared::Statistics { training, batch } => {
            store
                .commit_comparison_statistics(lease, reg, training, batch)
                .await
        }
        Prepared::B0 { training, model } => {
            let body = freeze_comparison_model(
                reg,
                training,
                ComparisonModelInput::B0 { prepared: model },
                0,
                &|| Ok(()),
            )?;
            store
                .commit_comparison_model(lease, reg, training, &body, 0)
                .await
        }
        Prepared::Linear {
            training,
            candidates,
            tuning,
        } => {
            let body = freeze_comparison_model(
                reg,
                training,
                ComparisonModelInput::Linear { candidates, tuning },
                0,
                &|| Ok(()),
            )?;
            store
                .commit_comparison_model(lease, reg, training, &body, 0)
                .await
        }
        Prepared::Prediction(page) => {
            let models = state
                .models
                .as_ref()
                .ok_or_else(|| conflict("comparison_worker_models"))?;
            store
                .commit_comparison_prediction(lease, reg, models, page, 0)
                .await
        }
        Prepared::Summary(summary) => {
            store
                .commit_comparison_summary(lease, reg, summary, 0)
                .await
        }
    }
}

pub(super) async fn step(
    store: &impl M1JobRepository,
    lease: &M1Lease,
    state: &mut State,
    mut stop: watch::Receiver<bool>,
) -> Result<M1Job> {
    let requested = stop.clone();
    let check = || {
        if *requested.borrow() {
            Err(conflict("comparison_worker_shutdown").into())
        } else {
            Ok(())
        }
    };
    let prepared = tokio::select! {
        biased;
        _=async { if stop.wait_for(|v|*v).await.is_err() {std::future::pending::<()>().await;} } => return store.end_m1(lease,None).await,
        result=Box::pin(prepare(store,lease,state,&check)) => result?,
    };
    // Once publication begins, graceful shutdown may finish this bounded unit.
    // Cancellation, deadline and takeover are still fenced inside the writer.
    // The caller's original unit timeout owns and drops this entire step future.
    Box::pin(publish(store, lease, state, &prepared)).await
}
