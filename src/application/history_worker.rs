//! One bounded history action per step; dependencies release the parent execution slot.
use super::{error::Result, history_runs::HistoryMutation, m1_worker::M1JobRepository};
use crate::domain::{
    error::DomainError,
    history_rules::HistoryRules,
    history_work::HistoryCursor,
    m1_job::{M1Job, M1Lease},
};
use tokio::sync::watch;
use uuid::Uuid;

enum Action {
    Commit {
        after: HistoryCursor,
        mutation: HistoryMutation,
    },
    Wait {
        child_id: Uuid,
    },
}

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "history worker coordinates or child identity differ",
    )
}

async fn prepare_step(
    store: &impl M1JobRepository,
    lease: &M1Lease,
) -> Result<(HistoryCursor, Action)> {
    let before = store.history_cursor(lease.job.id).await?;
    if lease.job.kind != "theme_history"
        || before.day_index != lease.job.checkpoint
        || before.day_index >= lease.job.total_units
    {
        return Err(conflict("history_worker_cursor").into());
    }
    if before.micro_steps >= HistoryRules::baseline().maximum_micro_steps {
        return Err(DomainError::new(
            "capacity_exceeded",
            "history_micro_steps",
            "history execution exhausted its registered micro-step budget",
        )
        .into());
    }
    let Some(status) = store
        .history_pending_work(lease.job.id, before.day_index)
        .await?
    else {
        let (after, mutation) = store.history_next_plan(lease.job.id, &before).await?;
        return Ok((before, Action::Commit { after, mutation }));
    };
    if status.work.day_index != before.day_index || status.receipt.is_some() {
        return Err(conflict("history_pending_work").into());
    }
    let mut after = before.clone();
    after.micro_steps += 1;
    let Some(child_id) = status.child_id else {
        // The persisted work owns a fixed child intent. A lost creation response
        // is recovered by this same call, before registering the actual id.
        let child = store
            .history_create_child(lease.job.id, &status.work.work_key)
            .await?;
        if child.kind != status.work.child.kind() {
            return Err(conflict("history_child_kind").into());
        }
        return Ok((
            before,
            Action::Commit {
                after,
                mutation: HistoryMutation::Register {
                    work_key: status.work.work_key,
                    child_id: child.id,
                },
            },
        ));
    };
    let child = store.m1_job(child_id).await?;
    if child.id != child_id || child.kind != status.work.child.kind() {
        return Err(conflict("history_child_kind").into());
    }
    match child.state.as_str() {
        "succeeded" => {
            let mutation = store.history_confirm_child(lease.job.id, &status).await?;
            Ok((before, Action::Commit { after, mutation }))
        }
        "queued" | "retry_wait" | "running" => Ok((before, Action::Wait { child_id })),
        "failed" | "cancelled" => {
            tracing::error!(
                parent_id=%lease.job.id,
                parent_generation=lease.job.generation,
                child_id=%child_id,
                child_state=%child.state,
                child_error_code=child.last_error.as_deref().unwrap_or("unknown"),
                work_key=%status.work.work_key,
                day_index=before.day_index,
                "history dependency terminated without a successful sealed result"
            );
            Err(DomainError::new(
                "history_dependency_failed",
                "history_child",
                "owned history dependency failed or was cancelled",
            )
            .into())
        }
        _ => Err(conflict("history_child_state").into()),
    }
}

pub async fn step(
    store: &impl M1JobRepository,
    lease: &M1Lease,
    stop: watch::Receiver<bool>,
) -> Result<M1Job> {
    let mut shutdown = stop;
    // Cancel potentially long source freezing before the fenced mutation. Once
    // mutation starts, its short transaction decides whether ownership still holds.
    let (before, action) = tokio::select! {
        biased;
        _ = async {
            if shutdown.wait_for(|value| *value).await.is_err() {
                std::future::pending::<()>().await;
            }
        } => return store.end_m1(lease, None).await,
        result = prepare_step(store, lease) => result?,
    };
    match action {
        Action::Commit { after, mutation } => {
            store
                .commit_history(lease, &before, &after, &mutation)
                .await
        }
        Action::Wait { child_id } => store.wait_history(lease, &before, child_id).await,
    }
}
