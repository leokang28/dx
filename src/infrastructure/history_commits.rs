//! Short owner-fenced transactions for actual progress and dependency waiting.
use super::{
    facts::PgStore,
    history_runs::{HistoryProgressState, decode_progress, json},
    m1_jobs::{self, lock_m1_owner},
};
use crate::{
    application::{
        episode_runs::EpisodeRepository,
        error::{AppError, Result},
        history_inputs::conflict,
        history_runs::*,
        outcome_runs::OutcomeRepository,
        state_runs::StateRepository,
    },
    domain::{
        episode_contract::digest,
        history_request::HistoryRunRequest,
        history_state_plan::state_targets,
        history_work::{HistoryChildRequest, HistoryCursor, HistoryPhase},
        m1_job::{M1Job, M1Lease},
        state_inputs::bounded_encoding,
    },
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

fn validate_transition(
    request: &HistoryRunRequest,
    before: &HistoryCursor,
    after: &HistoryCursor,
    mutation: &HistoryMutation,
) -> Result<()> {
    before.validate(request)?;
    after.validate(request)?;
    if before.day_index >= request.sources.len()
        || before.micro_steps.checked_add(1) != Some(after.micro_steps)
    {
        return Err(conflict("history_micro_sequence").into());
    }
    let mut unchanged = before.clone();
    unchanged.micro_steps = after.micro_steps;
    match mutation {
        HistoryMutation::Register { .. } | HistoryMutation::Confirm { .. } => {
            if &unchanged != after {
                return Err(conflict("history_child_cursor").into());
            }
        }
        HistoryMutation::FinishDay { result } => {
            unchanged.day_index += 1;
            unchanged.phase = if unchanged.day_index == request.sources.len() {
                HistoryPhase::Seal
            } else {
                HistoryPhase::Episode
            };
            unchanged.after_key = None;
            if before.phase != HistoryPhase::Seal
                || result.day_index != before.day_index
                || &unchanged != after
            {
                return Err(conflict("history_day_cursor").into());
            }
            result.validate()?;
        }
        HistoryMutation::Plan { works } => {
            if works.len() > request.rules.plan_page_size || before.day_index != after.day_index {
                return Err(conflict("history_plan_page").into());
            }
            let expected_kind = match before.phase {
                HistoryPhase::Episode => "theme_episodes",
                HistoryPhase::States => "theme_states",
                HistoryPhase::Outcomes => "theme_outcomes",
                HistoryPhase::Seal => return Err(conflict("history_plan_phase").into()),
            };
            if works.iter().any(|work| {
                work.day_index != before.day_index || work.child.kind() != expected_kind
            }) {
                return Err(conflict("history_plan_kind").into());
            }
            let added = works
                .iter()
                .filter(|w| {
                    matches!(
                        &w.child,
                        HistoryChildRequest::State { target, .. } if target.candidate == Some(true)
                    )
                })
                .count();
            if after.trigger_count != before.trigger_count + added {
                return Err(conflict("history_trigger_count").into());
            }
            let phase_ok = match before.phase {
                HistoryPhase::Episode => {
                    works.len() == 1
                        && after.phase == HistoryPhase::States
                        && after.after_key.is_none()
                }
                HistoryPhase::States => {
                    (after.phase == HistoryPhase::States
                        && !works.is_empty()
                        && after.after_key > before.after_key)
                        || (works.is_empty()
                            && after.phase == HistoryPhase::Outcomes
                            && after.after_key.is_none())
                }
                HistoryPhase::Outcomes => {
                    (after.phase == HistoryPhase::Outcomes && after.after_key > before.after_key)
                        || (works.is_empty()
                            && after.phase == HistoryPhase::Seal
                            && after.after_key.is_none())
                }
                HistoryPhase::Seal => false,
            };
            if !phase_ok {
                return Err(conflict("history_plan_cursor").into());
            }
        }
    }
    Ok(())
}

pub(crate) fn outcome_position(key: Option<&str>) -> Result<(i32, &str)> {
    let Some(key) = key else {
        return Ok((-1, ""));
    };
    let Some((day, episode)) = key.split_once(':') else {
        return Err(conflict("history_outcome_plan_page").into());
    };
    if day.len() != 2 || !day.bytes().all(|byte| byte.is_ascii_digit()) || !digest(episode) {
        return Err(conflict("history_outcome_plan_page").into());
    }
    let day = day
        .parse::<i32>()
        .map_err(|_| conflict("history_outcome_plan_page"))?;
    Ok((day, episode))
}

async fn check_confirm(
    store: &PgStore,
    id: Uuid,
    request: &HistoryRunRequest,
    mutation: &HistoryMutation,
) -> Result<()> {
    let HistoryMutation::Confirm {
        work_key,
        receipt,
        day_plan,
    } = mutation
    else {
        return Ok(());
    };
    let status = store.history_work(id, work_key).await?;
    if status.child_id != Some(receipt.child_id) || status.receipt.is_some() {
        return Err(conflict("history_child_confirmation").into());
    }
    receipt.validate(status.work.child.kind())?;
    match &status.work.child {
        HistoryChildRequest::Episode { .. } => {
            let output = store.episode_step(receipt.child_id).await?;
            let input = store.history_input(id).await?;
            let expected = input
                .days
                .get(status.work.day_index)
                .ok_or_else(|| conflict("history_day_index"))?
                .observations;
            let plan = day_plan
                .as_ref()
                .ok_or_else(|| conflict("history_day_plan"))?;
            plan.validate()?;
            if output.content_hash != receipt.result_hash
                || plan.episode_run_id != receipt.child_id
                || plan.episode_hash != output.content_hash
                || plan.day_index != status.work.day_index
                || plan.targets != state_targets(&output, expected, &request.episode_rules)?
            {
                return Err(conflict("history_episode_confirmation").into());
            }
        }
        HistoryChildRequest::State { plan, .. } => {
            let output = store.state_result(receipt.child_id).await?;
            let last = output
                .snapshots
                .last()
                .ok_or_else(|| conflict("history_state_confirmation"))?;
            if day_plan.is_some()
                || output.content_hash != receipt.result_hash
                || receipt.snapshot_hash.as_deref() != Some(last.content_hash.as_str())
                || last.frame.as_of != request.sources[status.work.day_index].as_of
                || last.episode_id != plan.request.episode_id
            {
                return Err(conflict("history_state_confirmation").into());
            }
        }
        HistoryChildRequest::Outcome { plan } => {
            let output = store.outcome_result(receipt.child_id).await?;
            if day_plan.is_some()
                || output.content_hash != receipt.result_hash
                || receipt.plan_hash.as_deref() != Some(output.plan.content_hash.as_str())
                || output.evaluation_as_of != plan.request.evaluation_as_of
                || output.plan.candidate.episode_id != plan.request.episode_id
                || plan
                    .plan_hash
                    .as_ref()
                    .is_some_and(|hash| hash != &output.plan.content_hash)
            {
                return Err(conflict("history_outcome_confirmation").into());
            }
        }
    }
    Ok(())
}

async fn lock_cursor(
    tx: &mut Transaction<'_, Postgres>,
    lease: &M1Lease,
    before: &HistoryCursor,
) -> Result<(M1Job, HistoryProgressState)> {
    let job = lock_m1_owner(tx, lease).await?;
    let state_val: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT progress_state FROM job WHERE id=$1")
            .bind(job.id)
            .fetch_one(&mut **tx)
            .await?;
    let progress = decode_progress(state_val)?;
    if job.kind != "theme_history"
        || job.checkpoint != before.day_index
        || job.checkpoint != lease.job.checkpoint
        || progress.cursor != *before
    {
        return Err(conflict("history_cursor_changed").into());
    }
    Ok((job, progress))
}

pub(crate) async fn commit(
    store: &PgStore,
    lease: &M1Lease,
    before: &HistoryCursor,
    after: &HistoryCursor,
    mutation: &HistoryMutation,
) -> Result<M1Job> {
    let request = store.history_request(lease.job.id).await?;
    validate_transition(&request, before, after, mutation)?;
    bounded_encoding(mutation, request.rules.maximum_metadata_bytes)?;
    if let HistoryMutation::Plan { works } = mutation {
        for work in works {
            work.validate(&request, lease.job.id)?;
            let conflict_owner: Option<Option<Uuid>> =
                sqlx::query_scalar("SELECT parent_job_id FROM job WHERE intent_key=$1")
                    .bind(work.child.intent_key())
                    .fetch_optional(&store.pool)
                    .await?;
            if let Some(owner) = conflict_owner
                && owner != Some(lease.job.id)
            {
                return Err(conflict("history_child_ownership").into());
            }
        }
        match before.phase {
            HistoryPhase::States => {
                let day_plan = store
                    .history_day_plan(lease.job.id, before.day_index)
                    .await?;
                let remaining: Vec<_> = day_plan
                    .targets
                    .targets
                    .iter()
                    .filter(|t| {
                        before
                            .after_key
                            .as_deref()
                            .is_none_or(|a| t.episode_id.as_str() > a)
                    })
                    .collect();
                if after.phase == HistoryPhase::Outcomes {
                    if !remaining.is_empty() {
                        return Err(conflict("history_state_plan_complete").into());
                    }
                    let unconfirmed: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM job_unit_receipt w
                         LEFT JOIN job_unit_receipt r
                           ON r.job_id=w.job_id AND r.unit_kind='history_result' AND r.step_key=w.step_key
                         WHERE w.job_id=$1 AND w.unit_kind='history_work'
                           AND w.content#>>'{child,kind}'='state'
                           AND (w.content->>'day_index')::int=$2 AND r.step_key IS NULL",
                    )
                    .bind(lease.job.id)
                    .bind(before.day_index as i32)
                    .fetch_one(&store.pool)
                    .await?;
                    if unconfirmed > 0 {
                        return Err(conflict("history_state_plan_complete").into());
                    }
                } else {
                    if works.len() > remaining.len()
                        || works
                            .iter()
                            .zip(&remaining)
                            .any(|(w, t)| w.episode_id() != Some(t.episode_id.as_str()))
                        || after.after_key.as_deref() != works.last().and_then(|w| w.episode_id())
                    {
                        return Err(conflict("history_state_plan_page").into());
                    }
                }
            }
            HistoryPhase::Outcomes => {
                let input = store.history_input(lease.job.id).await?;
                let expected = super::history_outcome_work::page(
                    store,
                    lease.job.id,
                    &request,
                    &input,
                    before,
                )
                .await?;
                if after.phase == HistoryPhase::Seal {
                    if !expected.works.is_empty() || expected.after_key.is_some() {
                        return Err(conflict("history_outcome_plan_complete").into());
                    }
                    let unconfirmed: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM job_unit_receipt w
                         LEFT JOIN job_unit_receipt r
                           ON r.job_id=w.job_id AND r.unit_kind='history_result' AND r.step_key=w.step_key
                         WHERE w.job_id=$1 AND w.unit_kind='history_work'
                           AND w.content#>>'{child,kind}'='outcome'
                           AND (w.content->>'day_index')::int=$2 AND r.step_key IS NULL",
                    )
                    .bind(lease.job.id)
                    .bind(before.day_index as i32)
                    .fetch_one(&store.pool)
                    .await?;
                    if unconfirmed > 0 {
                        return Err(conflict("history_outcome_plan_complete").into());
                    }
                } else {
                    let expected_keys: Vec<_> =
                        expected.works.iter().map(|w| w.work_key.as_str()).collect();
                    let actual_keys: Vec<_> = works.iter().map(|w| w.work_key.as_str()).collect();
                    if actual_keys != expected_keys || after.after_key != expected.after_key {
                        return Err(conflict("history_outcome_plan_page").into());
                    }
                }
            }
            _ => {}
        }
    }
    check_confirm(store, lease.job.id, &request, mutation).await?;
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx)
        .await?;
    let (job, mut progress) = lock_cursor(&mut tx, lease, before).await?;
    match mutation {
        HistoryMutation::Plan { works } => {
            for work in works {
                let ord = progress.next_seq;
                progress.next_seq += 1;
                sqlx::query(
                    "INSERT INTO job_unit_receipt(job_id,unit_kind,ordinal,generation,step_key,content_hash,content)
                     VALUES($1,'history_work',$2,$3,$4,$5,$6)",
                )
                .bind(job.id)
                .bind(ord)
                .bind(job.generation)
                .bind(&work.work_key)
                .bind(&work.content_hash)
                .bind(json(work)?)
                .execute(&mut *tx)
                .await?;
            }
        }
        HistoryMutation::Register { work_key, child_id } => {
            let ord = progress.next_seq;
            progress.next_seq += 1;
            sqlx::query(
                "INSERT INTO job_unit_receipt(job_id,unit_kind,ordinal,generation,step_key,child_job_id)
                 VALUES($1,'history_child',$2,$3,$4,$5)",
            )
            .bind(job.id)
            .bind(ord)
            .bind(job.generation)
            .bind(work_key)
            .bind(child_id)
            .execute(&mut *tx)
            .await?;
        }
        HistoryMutation::Confirm {
            work_key,
            receipt,
            day_plan,
        } => {
            let ord = progress.next_seq;
            progress.next_seq += 1;
            sqlx::query(
                "INSERT INTO job_unit_receipt(job_id,unit_kind,ordinal,generation,step_key,child_job_id,content_hash,content)
                 VALUES($1,'history_result',$2,$3,$4,$5,$6,$7)",
            )
            .bind(job.id)
            .bind(ord)
            .bind(job.generation)
            .bind(work_key)
            .bind(receipt.child_id)
            .bind(&receipt.result_hash)
            .bind(json(receipt)?)
            .execute(&mut *tx)
            .await?;
            if let Some(plan) = day_plan {
                sqlx::query(
                    "INSERT INTO job_unit_receipt(job_id,unit_kind,ordinal,generation,artifact_id,content_hash,content)
                     VALUES($1,'history_day_plan',$2,$3,$4,$5,$6)",
                )
                .bind(job.id)
                .bind(plan.day_index as i32)
                .bind(job.generation)
                .bind(plan.episode_run_id)
                .bind(&plan.content_hash)
                .bind(json(plan)?)
                .execute(&mut *tx)
                .await?;
            }
        }
        HistoryMutation::FinishDay { result } => {
            if result.parent_id != job.id {
                return Err(conflict("history_day_parent").into());
            }
            sqlx::query(
                "INSERT INTO job_unit_receipt(job_id,unit_kind,ordinal,generation,content_hash,content)
                 VALUES($1,'history_day',$2,$3,$4,$5)",
            )
            .bind(job.id)
            .bind(result.day_index as i32)
            .bind(job.generation)
            .bind(&result.content_hash)
            .bind(json(result)?)
            .execute(&mut *tx)
            .await?;
        }
    }
    progress.cursor = after.clone();
    progress.waiting_child_id = None;
    let done = after.day_index == job.total_units;
    let row = sqlx::query(
        "UPDATE job
         SET checkpoint=$4,
             progress_state=$5,
             state=CASE WHEN $6 THEN 'succeeded' ELSE 'running' END,
             owner_token=CASE WHEN $6 THEN NULL ELSE owner_token END,
             lease_until=CASE WHEN $6 THEN NULL ELSE lease_until END,
             last_progress_at=clock_timestamp(),
             updated_at=clock_timestamp()
         WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3
           AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()
         RETURNING *",
    )
    .bind(job.id)
    .bind(lease.owner_token)
    .bind(job.generation)
    .bind(after.day_index as i32)
    .bind(json(&progress)?)
    .bind(done)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        crate::domain::error::DomainError::new(
            "ownership_lost",
            "lease",
            "history lease expired during publication",
        )
    })?;
    if done {
        sqlx::query(
            "UPDATE job_attempt SET ended_at=clock_timestamp(),outcome='succeeded'
             WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL",
        )
        .bind(job.id)
        .bind(job.generation)
        .execute(&mut *tx)
        .await?;
    }
    let next = m1_jobs::decode(row)?;
    tx.commit().await?;
    Ok(next)
}

pub(crate) async fn wait(
    store: &PgStore,
    lease: &M1Lease,
    before: &HistoryCursor,
    child: Uuid,
) -> Result<M1Job> {
    let mut tx = store.pool.begin().await?;
    let (job, mut progress) = lock_cursor(&mut tx, lease, before).await?;
    let state: Option<String> = sqlx::query_scalar(
        "SELECT j.state FROM job_unit_receipt c
         JOIN job j ON j.id=c.child_job_id
         JOIN job_unit_receipt w ON w.job_id=c.job_id AND w.unit_kind='history_work' AND w.step_key=c.step_key
         WHERE c.job_id=$1 AND c.unit_kind='history_child' AND c.child_job_id=$2
           AND (w.content->>'day_index')::int=$3",
    )
    .bind(job.id)
    .bind(child)
    .bind(before.day_index as i32)
    .fetch_optional(&mut *tx)
    .await?;
    let state = state.ok_or_else(|| conflict("history_wait_child"))?;
    if ["succeeded", "failed", "cancelled"].contains(&state.as_str()) {
        tx.commit().await?;
        return Ok(job);
    }
    progress.waiting_child_id = Some(child);
    let row = sqlx::query(
        "UPDATE job
         SET state='waiting',progress_state=$4,owner_token=NULL,lease_until=NULL,updated_at=clock_timestamp()
         WHERE id=$1 AND owner_token=$2 AND generation=$3
           AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()
         RETURNING *",
    )
    .bind(job.id)
    .bind(lease.owner_token)
    .bind(job.generation)
    .bind(json(&progress)?)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        AppError::Domain(crate::domain::error::DomainError::new(
            "ownership_lost",
            "lease",
            "history lease expired before dependency wait",
        ))
    })?;
    sqlx::query(
        "UPDATE job_attempt SET ended_at=clock_timestamp(),outcome='waiting'
         WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL",
    )
    .bind(job.id)
    .bind(job.generation)
    .execute(&mut *tx)
    .await?;
    let next = m1_jobs::decode(row)?;
    tx.commit().await?;
    Ok(next)
}
