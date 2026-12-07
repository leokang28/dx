//! Short owner-fenced transactions for actual progress and dependency waiting.
use super::{
    facts::PgStore,
    history_runs::{cursor, json, typed},
    m1_jobs::lock_m1_owner,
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
        history_work::{HistoryChildRequest, HistoryCursor, HistoryPhase, HistoryWork},
        m1_job::{M1Job, M1Lease},
        policy::content_hash,
        state_inputs::bounded_encoding,
    },
};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

pub(crate) fn child_request_hash(work: &HistoryWork) -> Result<String> {
    let (business, retry) = match &work.child {
        HistoryChildRequest::Episode {
            request,
            relation_hashes,
        } => (
            content_hash(&(
                "history-episode-request-v1",
                request.evidence_run_id,
                &request.context,
                request.previous_run_id,
                &request.rules,
                crate::BUILD_FINGERPRINT,
                relation_hashes,
            ))?,
            &request.retry,
        ),
        HistoryChildRequest::State { plan, .. } => (
            plan.request.business_hash(crate::BUILD_FINGERPRINT)?,
            &plan.request.retry,
        ),
        HistoryChildRequest::Outcome { plan } => (
            plan.request.business_hash(crate::BUILD_FINGERPRINT)?,
            &plan.request.retry,
        ),
    };
    Ok(content_hash(&(&business, retry))?)
}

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
            let added=works.iter().filter(|w|matches!(&w.child,HistoryChildRequest::State{target,..} if target.candidate==Some(true))).count();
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

/// Called after locking the full owner/cursor, before inserting any work. Check
/// the complete bounded semantic interval, including scanned triggers not due today.
async fn check_plan_page(
    tx: &mut Transaction<'_, Postgres>,
    parent: Uuid,
    request: &HistoryRunRequest,
    before: &HistoryCursor,
    after: &HistoryCursor,
    works: &[HistoryWork],
) -> Result<()> {
    match before.phase {
        HistoryPhase::Episode => {}
        HistoryPhase::States if after.phase == HistoryPhase::Outcomes => {
            let complete: Option<bool> = sqlx::query_scalar(
                "SELECT NOT EXISTS (
                    SELECT 1 FROM jsonb_array_elements(dp.content#>'{targets,targets}') target
                    WHERE NOT EXISTS (
                        SELECT 1 FROM theme_history_work w
                        JOIN theme_history_child_result r USING(parent_id,work_key)
                        WHERE w.parent_id=dp.parent_id AND w.day_index=dp.day_index
                          AND w.kind='theme_states' AND w.episode_id=target->>'episode_id'
                    )
                 ) AND NOT EXISTS (
                    SELECT 1 FROM theme_history_work w
                    LEFT JOIN theme_history_child_result r USING(parent_id,work_key)
                    WHERE w.parent_id=dp.parent_id AND w.day_index=dp.day_index
                      AND w.kind='theme_states' AND r.child_id IS NULL
                 ) FROM theme_history_day_plan dp WHERE dp.parent_id=$1 AND dp.day_index=$2",
            )
            .bind(parent)
            .bind(before.day_index as i32)
            .fetch_optional(&mut **tx)
            .await?;
            if complete != Some(true) {
                return Err(conflict("history_state_plan_complete").into());
            }
        }
        HistoryPhase::States => {
            let ids: Vec<_> = works
                .iter()
                .map(|work| work.child.episode_id().unwrap_or_default())
                .collect();
            if ids.is_empty()
                || ids.windows(2).any(|pair| pair[0] >= pair[1])
                || ids.first().is_some_and(|id| {
                    before
                        .after_key
                        .as_deref()
                        .is_some_and(|before| *id <= before)
                })
                || ids.last().copied() != after.after_key.as_deref()
            {
                return Err(conflict("history_state_plan_page").into());
            }
            let expected: Vec<String> = sqlx::query_scalar(
                "SELECT target->>'episode_id' FROM theme_history_day_plan dp,
                    LATERAL jsonb_array_elements(dp.content#>'{targets,targets}') target
                 WHERE dp.parent_id=$1 AND dp.day_index=$2
                   AND ($3::text IS NULL OR target->>'episode_id'>$3)
                   AND target->>'episode_id'<=$4
                 ORDER BY target->>'episode_id' LIMIT $5",
            )
            .bind(parent)
            .bind(before.day_index as i32)
            .bind(&before.after_key)
            .bind(&after.after_key)
            .bind((request.rules.plan_page_size + 1) as i64)
            .fetch_all(&mut **tx)
            .await?;
            if expected.len() > request.rules.plan_page_size
                || expected.iter().map(String::as_str).ne(ids)
            {
                return Err(conflict("history_state_plan_page").into());
            }
        }
        HistoryPhase::Outcomes => {
            let (before_day, before_episode) = outcome_position(before.after_key.as_deref())?;
            if after.phase == HistoryPhase::Seal {
                let complete: bool = sqlx::query_scalar(
                    "SELECT NOT EXISTS (
                        SELECT 1 FROM theme_history_work w
                        WHERE w.parent_id=$1 AND w.kind='theme_states' AND w.day_index<=$2
                          AND w.content#>'{child,target,candidate}'='true'::jsonb
                          AND (w.day_index,w.episode_id)>($3,$4)
                     ) AND NOT EXISTS (
                        SELECT 1 FROM theme_history_work w
                        LEFT JOIN theme_history_child_result r USING(parent_id,work_key)
                        WHERE w.parent_id=$1 AND w.day_index=$2 AND w.kind='theme_outcomes'
                          AND r.child_id IS NULL
                     )",
                )
                .bind(parent)
                .bind(before.day_index as i32)
                .bind(before_day)
                .bind(before_episode)
                .fetch_one(&mut **tx)
                .await?;
                if !complete {
                    return Err(conflict("history_outcome_plan_complete").into());
                }
            } else {
                let (after_day, after_episode) = outcome_position(after.after_key.as_deref())?;
                let rows = sqlx::query(
                    "SELECT w.day_index,w.episode_id,
                            history_outcome_due($1,w.day_index,$2,w.episode_id) AS due
                     FROM theme_history_work w
                     WHERE w.parent_id=$1 AND w.kind='theme_states' AND w.day_index<=$2
                       AND w.content#>'{child,target,candidate}'='true'::jsonb
                       AND (w.day_index,w.episode_id)>($3,$4)
                       AND (w.day_index,w.episode_id)<=($5,$6)
                     ORDER BY w.day_index,w.episode_id LIMIT $7",
                )
                .bind(parent)
                .bind(before.day_index as i32)
                .bind(before_day)
                .bind(before_episode)
                .bind(after_day)
                .bind(after_episode)
                .bind((request.rules.plan_page_size + 1) as i64)
                .fetch_all(&mut **tx)
                .await?;
                if rows.is_empty() || rows.len() > request.rules.plan_page_size {
                    return Err(conflict("history_outcome_plan_page").into());
                }
                let mut expected = Vec::new();
                let mut last = None;
                for row in &rows {
                    let day: i32 = row.try_get("day_index")?;
                    let episode: &str = row.try_get("episode_id")?;
                    last = Some((day, episode));
                    if row.try_get::<bool, _>("due")? {
                        expected.push((Some(day as usize), Some(episode)));
                    }
                }
                if last != Some((after_day, after_episode))
                    || expected.into_iter().ne(works
                        .iter()
                        .map(|work| (work.child.trigger_day(), work.child.episode_id())))
                {
                    return Err(conflict("history_outcome_plan_page").into());
                }
            }
        }
        HistoryPhase::Seal => return Err(conflict("history_plan_phase").into()),
    }
    Ok(())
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
            let expected: i64=sqlx::query_scalar("SELECT (content->>'observations')::bigint FROM theme_history_source WHERE job_id=$1 AND ordinal=$2")
                .bind(id).bind(status.work.day_index as i32).fetch_one(&store.pool).await?;
            let plan = day_plan
                .as_ref()
                .ok_or_else(|| conflict("history_day_plan"))?;
            plan.validate()?;
            if output.content_hash != receipt.result_hash
                || plan.episode_run_id != receipt.child_id
                || plan.episode_hash != output.content_hash
                || plan.day_index != status.work.day_index
                || plan.targets
                    != state_targets(&output, expected as usize, &request.episode_rules)?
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
) -> Result<M1Job> {
    let job = lock_m1_owner(tx, lease).await?;
    let row = sqlx::query("SELECT * FROM theme_history_progress WHERE job_id=$1 FOR UPDATE")
        .bind(job.id)
        .fetch_one(&mut **tx)
        .await?;
    if job.kind != "theme_history"
        || job.checkpoint != before.day_index
        || job.checkpoint != lease.job.checkpoint
        || cursor(&row)? != *before
    {
        return Err(conflict("history_cursor_changed").into());
    }
    Ok(job)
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
    // Bound the whole page, not merely each member, before holding ownership.
    bounded_encoding(mutation, request.rules.maximum_metadata_bytes)?;
    if let HistoryMutation::Plan { works } = mutation {
        for work in works {
            work.validate(&request, lease.job.id)?;
        }
    }
    check_confirm(store, lease.job.id, &request, mutation).await?;
    let action_hash = content_hash(mutation)?;
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx)
        .await?;
    let job = lock_cursor(&mut tx, lease, before).await?;
    match mutation {
        HistoryMutation::Plan { works } => {
            check_plan_page(&mut tx, job.id, &request, before, after, works).await?;
            for work in works {
                sqlx::query("INSERT INTO theme_history_work(parent_id,work_key,day_index,kind,episode_id,trigger_day,child_intent_key,request_hash,content,content_hash) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
                    .bind(job.id).bind(&work.work_key).bind(work.day_index as i32).bind(work.child.kind())
                    .bind(work.child.episode_id()).bind(work.child.trigger_day().map(|d|d as i32)).bind(work.child.intent_key())
                    .bind(child_request_hash(work)?).bind(json(work)?).bind(&work.content_hash).execute(&mut *tx).await?;
            }
        }
        HistoryMutation::Register { work_key, child_id } => {
            sqlx::query(
                "INSERT INTO theme_history_child(parent_id,work_key,child_id) VALUES($1,$2,$3)",
            )
            .bind(job.id)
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
            sqlx::query("INSERT INTO theme_history_child_result(parent_id,work_key,child_id,result_hash,snapshot_hash,plan_hash) VALUES($1,$2,$3,$4,$5,$6)")
                .bind(job.id).bind(work_key).bind(receipt.child_id).bind(&receipt.result_hash).bind(&receipt.snapshot_hash).bind(&receipt.plan_hash).execute(&mut *tx).await?;
            if let Some(plan) = day_plan {
                sqlx::query("INSERT INTO theme_history_day_plan(parent_id,day_index,episode_run_id,episode_hash,content,content_hash) VALUES($1,$2,$3,$4,$5,$6)")
                    .bind(job.id).bind(plan.day_index as i32).bind(plan.episode_run_id).bind(&plan.episode_hash).bind(json(plan)?).bind(&plan.content_hash).execute(&mut *tx).await?;
            }
        }
        HistoryMutation::FinishDay { result } => {
            if result.parent_id != job.id {
                return Err(conflict("history_day_parent").into());
            }
            sqlx::query("INSERT INTO theme_history_day(parent_id,day_index,content,content_hash) VALUES($1,$2,$3,$4)")
                .bind(job.id).bind(result.day_index as i32).bind(json(result)?).bind(&result.content_hash).execute(&mut *tx).await?;
            sqlx::query(
                "INSERT INTO m1_committed_unit(job_id,ordinal,generation) VALUES($1,$2,$3)",
            )
            .bind(job.id)
            .bind(before.day_index as i32)
            .bind(job.generation)
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query("INSERT INTO theme_history_micro_receipt(parent_id,sequence,generation,owner_token,before_cursor,after_cursor,action_hash) VALUES($1,$2,$3,$4,$5,$6,$7)")
        .bind(job.id).bind(after.micro_steps as i64).bind(job.generation).bind(lease.owner_token).bind(json(before)?).bind(json(after)?).bind(action_hash).execute(&mut *tx).await?;
    sqlx::query("UPDATE theme_history_progress SET micro_steps=$2,day_index=$3,phase=$4,after_key=$5,trigger_count=$6,waiting_child_id=NULL WHERE job_id=$1")
        .bind(job.id).bind(after.micro_steps as i64).bind(after.day_index as i32).bind(after.phase.as_str()).bind(&after.after_key).bind(after.trigger_count as i64).execute(&mut *tx).await?;
    let done = after.day_index == job.total_units;
    // Re-check the lease clock at publication, including after every DB lock wait.
    let changed=sqlx::query("UPDATE m1_job SET checkpoint=$4,state=CASE WHEN $5 THEN 'succeeded' ELSE 'running' END,owner_token=CASE WHEN $5 THEN NULL ELSE owner_token END,lease_until=CASE WHEN $5 THEN NULL ELSE lease_until END,last_progress_at=clock_timestamp(),updated_at=clock_timestamp() WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3 AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()")
        .bind(job.id).bind(lease.owner_token).bind(job.generation).bind(after.day_index as i32).bind(done).execute(&mut *tx).await?.rows_affected();
    if changed != 1 {
        return Err(crate::domain::error::DomainError::new(
            "ownership_lost",
            "lease",
            "history lease expired during publication",
        )
        .into());
    }
    if done {
        sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='succeeded' WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL")
            .bind(job.id).bind(job.generation).execute(&mut *tx).await?;
    }
    let value: serde_json::Value =
        sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
            .bind(job.id)
            .fetch_one(&mut *tx)
            .await?;
    let next = typed(value)?;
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
    let job = lock_cursor(&mut tx, lease, before).await?;
    let state: Option<String>=sqlx::query_scalar("SELECT j.state FROM theme_history_child c JOIN m1_job j ON j.id=c.child_id JOIN theme_history_work w USING(parent_id,work_key) WHERE c.parent_id=$1 AND c.child_id=$2 AND w.day_index=$3")
        .bind(job.id).bind(child).bind(before.day_index as i32).fetch_optional(&mut *tx).await?;
    let state = state.ok_or_else(|| conflict("history_wait_child"))?;
    if ["succeeded", "failed", "cancelled"].contains(&state.as_str()) {
        tx.commit().await?;
        return Ok(job);
    }
    sqlx::query("UPDATE theme_history_progress SET waiting_child_id=$2 WHERE job_id=$1")
        .bind(job.id)
        .bind(child)
        .execute(&mut *tx)
        .await?;
    let changed=sqlx::query("UPDATE m1_job SET state='waiting',owner_token=NULL,lease_until=NULL,updated_at=clock_timestamp() WHERE id=$1 AND owner_token=$2 AND generation=$3 AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()")
        .bind(job.id).bind(lease.owner_token).bind(job.generation).execute(&mut *tx).await?.rows_affected();
    if changed != 1 {
        return Err(AppError::Domain(crate::domain::error::DomainError::new(
            "ownership_lost",
            "lease",
            "history lease expired before dependency wait",
        )));
    }
    sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='waiting' WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL")
        .bind(job.id).bind(job.generation).execute(&mut *tx).await?;
    let value = sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
        .bind(job.id)
        .fetch_one(&mut *tx)
        .await?;
    let next = typed(value)?;
    tx.commit().await?;
    Ok(next)
}
