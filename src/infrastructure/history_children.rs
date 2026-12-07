//! Registered child execution and references to actual sealed products.
use super::facts::PgStore;
use crate::{
    application::{
        episode_runs::EpisodeRepository,
        error::Result,
        history_inputs::conflict,
        history_runs::{HistoryDayPlan, HistoryMutation, HistoryRepository, HistoryWorkStatus},
        outcome_runs::OutcomeRepository,
        state_runs::StateRepository,
    },
    domain::{
        history_state_plan::state_targets,
        history_work::{HistoryChildReceipt, HistoryChildRequest},
        m1_job::M1Job,
    },
};
use uuid::Uuid;

pub(crate) async fn create(store: &PgStore, parent: Uuid, key: &str) -> Result<M1Job> {
    let parent_state: Option<String> =
        sqlx::query_scalar("SELECT state FROM job WHERE id=$1 AND kind='theme_history'")
            .bind(parent)
            .fetch_optional(&store.pool)
            .await?;
    match parent_state.as_deref() {
        Some("succeeded" | "failed" | "cancelled") | None => {
            return Err(conflict("history_parent_terminal").into());
        }
        Some(_) => {}
    }
    let status = store.history_work(parent, key).await?;
    let existing_owner: Option<Option<Uuid>> =
        sqlx::query_scalar("SELECT parent_job_id FROM job WHERE intent_key=$1")
            .bind(status.work.child.intent_key())
            .fetch_optional(&store.pool)
            .await?;
    if let Some(owner) = existing_owner
        && owner != Some(parent)
    {
        return Err(conflict("history_child_ownership").into());
    }
    let job = match &status.work.child {
        HistoryChildRequest::Episode {
            request,
            relation_hashes,
        } => {
            store
                .create_history_episode_job(request, relation_hashes)
                .await?
        }
        HistoryChildRequest::State { plan, .. } => store.create_state_job(&plan.request).await?,
        HistoryChildRequest::Outcome { plan } => store.create_outcome_job(&plan.request).await?,
    };
    sqlx::query("UPDATE job SET parent_job_id=$1 WHERE id=$2 AND parent_job_id IS NULL")
        .bind(parent)
        .bind(job.id)
        .execute(&store.pool)
        .await?;
    Ok(job)
}

pub(crate) async fn confirm(
    store: &PgStore,
    parent: Uuid,
    selected: &HistoryWorkStatus,
) -> Result<HistoryMutation> {
    let stored = store.history_work(parent, &selected.work.work_key).await?;
    if stored.work.content_hash != selected.work.content_hash
        || stored.child_id != selected.child_id
        || stored.receipt.is_some()
    {
        return Err(conflict("history_child_confirmation").into());
    }
    let child_id = stored
        .child_id
        .ok_or_else(|| conflict("history_child_registration"))?;
    let mut receipt = HistoryChildReceipt {
        child_id,
        result_hash: String::new(),
        snapshot_hash: None,
        plan_hash: None,
    };
    let mut day_plan = None;
    match &stored.work.child {
        HistoryChildRequest::Episode { .. } => {
            let output = store.episode_step(child_id).await?;
            let request = store.history_request(parent).await?;
            let input = store.history_input(parent).await?;
            let count = input
                .days
                .get(stored.work.day_index)
                .ok_or_else(|| conflict("history_day_index"))?
                .observations;
            receipt.result_hash = output.content_hash.clone();
            day_plan = Some(Box::new(HistoryDayPlan::new(
                stored.work.day_index,
                child_id,
                output.content_hash.clone(),
                state_targets(&output, count, &request.episode_rules)?,
            )?));
        }
        HistoryChildRequest::State { plan, .. } => {
            let output = store.state_result(child_id).await?;
            let snapshot = output
                .snapshots
                .last()
                .ok_or_else(|| conflict("history_state_confirmation"))?;
            if Some(snapshot.frame.as_of) != plan.request.sources.last().map(|source| source.as_of)
                || snapshot.episode_id != plan.request.episode_id
            {
                return Err(conflict("history_state_confirmation").into());
            }
            receipt.result_hash = output.content_hash;
            receipt.snapshot_hash = Some(snapshot.content_hash.clone());
        }
        HistoryChildRequest::Outcome { plan } => {
            let output = store.outcome_run(child_id).await?;
            if !output.sealed || output.evaluation_as_of != plan.request.evaluation_as_of {
                return Err(conflict("history_outcome_confirmation").into());
            }
            receipt.result_hash = output
                .content_hash
                .ok_or_else(|| conflict("history_outcome_confirmation"))?;
            receipt.plan_hash = Some(output.plan_hash);
        }
    }
    receipt.validate(stored.work.child.kind())?;
    Ok(HistoryMutation::Confirm {
        work_key: stored.work.work_key,
        receipt,
        day_plan,
    })
}
