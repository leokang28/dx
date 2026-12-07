//! Read-only state planning. A later member confirmation cannot change an old window.
use super::{episode_history::ancestors, facts::PgStore, history_runs::typed};
use crate::{
    application::{
        episode_runs::EpisodeRepository,
        error::{AppError, Result},
        history_inputs::{PreparedHistoryInput, capacity, conflict},
        history_runs::{HistoryRepository, HistoryWorkStatus},
    },
    domain::{
        episode_contract::EpisodeSnapshot,
        history_request::HistoryRunRequest,
        history_state_plan::{
            HistoryStateCoordinate, HistoryStateProgress, HistoryStateSnapshotRef,
            HistoryStateTarget, plan_state_prefix,
        },
        history_work::{HistoryChildRequest, HistoryCursor, HistoryPhase, HistoryWork},
        policy::content_hash,
        state_inputs::bounded_encoding,
        state_request::StateSourceRequest,
        theme_evidence::ThemeOrigin,
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

// PostgreSQL jsonb adds whitespace; compact domain checks still run after decode.
fn charge(remaining: &mut usize, bytes: i64) -> Result<()> {
    *remaining = remaining
        .checked_sub(usize::try_from(bytes).map_err(|_| capacity("history_metadata_bytes"))?)
        .ok_or_else(|| capacity("history_metadata_bytes"))?;
    Ok(())
}

/// Complete chronological episode coordinates, shared with outcome planning.
pub(crate) async fn episode_prefix(
    store: &PgStore,
    parent: Uuid,
    input: &PreparedHistoryInput,
    day: usize,
) -> Result<Vec<StateSourceRequest>> {
    if parent.is_nil() || day >= input.days.len() {
        return Err(conflict("history_day_index").into());
    }
    // Only scalar references are needed here, not up to 63 complete target lists.
    let rows = sqlx::query(
        "SELECT d.ordinal AS day_index,d.artifact_id AS episode_run_id,
                d.content->>'episode_hash' AS episode_hash,
                e.content_hash,e.sealed,e.as_of,e.source_run_id,e.policy_hash
         FROM job_unit_receipt d
         JOIN episode_run e ON e.id=d.artifact_id
         WHERE d.job_id=$1 AND d.unit_kind='history_day_plan' AND d.ordinal<=$2
         ORDER BY d.ordinal LIMIT $3",
    )
    .bind(parent)
    .bind(day as i32)
    .bind((day + 2) as i64)
    .fetch_all(&store.pool)
    .await?;
    if rows.len() != day + 1 {
        return Err(conflict("history_episode_prefix").into());
    }
    let mut result = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let source = &input.days[index];
        if row.try_get::<i32, _>("day_index")? != index as i32
            || !row.try_get::<bool, _>("sealed")?
            || row.try_get::<Option<String>, _>("content_hash")?
                != row.try_get::<Option<String>, _>("episode_hash")?
            || row.try_get::<DateTime<Utc>, _>("as_of")? != source.as_of
            || row.try_get::<Uuid, _>("source_run_id")? != source.evidence_run_id
            || row.try_get::<String, _>("policy_hash")? != input.policy_hash
        {
            return Err(conflict("history_episode_prefix").into());
        }
        result.push(StateSourceRequest {
            episode_run_id: row.try_get("episode_run_id")?,
            as_of: source.as_of,
            member_run_id: None,
        });
    }
    Ok(result)
}

/// All earlier work for these episodes must have a receipt and an actual sealed
/// matching final snapshot. Missing receipts cannot silently restart a window.
/// `remaining` shares the caller's PostgreSQL text-transfer budget (at most twice
/// its compact metadata budget); this result also has its own compact bound.
pub(crate) async fn confirmed_states(
    store: &PgStore,
    parent: Uuid,
    request: &HistoryRunRequest,
    episodes: &[String],
    before_day: usize,
    remaining: &mut usize,
) -> Result<BTreeMap<String, Vec<HistoryWorkStatus>>> {
    request.validate()?;
    if parent.is_nil()
        || before_day > request.sources.len()
        || episodes.len() > request.rules.plan_page_size
    {
        return Err(conflict("history_state_coordinate").into());
    }
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx)
        .await?;
    let selected = sqlx::query(
        "SELECT step_key AS work_key,octet_length(content::text)::bigint AS bytes
         FROM job_unit_receipt
         WHERE job_id=$1 AND unit_kind='history_work'
           AND content#>>'{child,kind}'='state'
           AND content#>>'{child,target,episode_id}'=ANY($2)
           AND (content->>'day_index')::int<$3
         ORDER BY content#>>'{child,target,episode_id}' COLLATE \"C\",(content->>'day_index')::int
         LIMIT $4",
    )
    .bind(parent)
    .bind(episodes)
    .bind(before_day as i32)
    .bind((episodes.len() * before_day + 1) as i64)
    .fetch_all(&mut *tx)
    .await?;
    if selected.len() > episodes.len() * before_day {
        return Err(conflict("history_state_work_count").into());
    }
    let mut local_remaining = request.rules.maximum_metadata_bytes * 2;
    for row in &selected {
        charge(&mut local_remaining, row.try_get("bytes")?)?;
        charge(remaining, row.try_get("bytes")?)?;
    }
    let mut result: BTreeMap<String, Vec<HistoryWorkStatus>> = BTreeMap::new();
    for page in selected.chunks(request.rules.plan_page_size) {
        let keys: Vec<String> = page.iter().map(|row| row.get("work_key")).collect();
        let rows = sqlx::query(
            "SELECT w.content,w.content_hash,c.child_job_id AS child_id,
                    r.content AS receipt_content,
                    s.sealed,s.content_hash AS run_hash,s.episode_id AS run_episode,
                    s.last_as_of,s.rule_hash,
                    t.content_hash AS actual_snapshot_hash,t.as_of,t.source_episode_run_id
             FROM job_unit_receipt w
             LEFT JOIN job_unit_receipt c
               ON c.job_id=w.job_id AND c.unit_kind='history_child' AND c.step_key=w.step_key
             LEFT JOIN job_unit_receipt r
               ON r.job_id=w.job_id AND r.unit_kind='history_result' AND r.step_key=w.step_key
             LEFT JOIN theme_state_run s ON s.id=c.child_job_id
             LEFT JOIN theme_state_snapshot t ON t.run_id=s.id AND t.as_of=s.last_as_of
             WHERE w.job_id=$1 AND w.unit_kind='history_work' AND w.step_key=ANY($2)
             ORDER BY w.content#>>'{child,target,episode_id}' COLLATE \"C\",(w.content->>'day_index')::int",
        )
        .bind(parent)
        .bind(&keys)
        .fetch_all(&mut *tx)
        .await?;
        if rows.len() != page.len() {
            return Err(conflict("history_state_work_count").into());
        }
        for row in rows {
            let status = super::history_runs::work_status(&row)?;
            status.work.validate(request, parent)?;
            let HistoryChildRequest::State { plan, .. } = &status.work.child else {
                return Err(conflict("history_state_work_kind").into());
            };
            let receipt = status
                .receipt
                .as_ref()
                .ok_or_else(|| conflict("history_state_unconfirmed"))?;
            let source = plan
                .request
                .sources
                .last()
                .ok_or_else(|| conflict("history_state_sources"))?;
            if row.try_get::<Option<bool>, _>("sealed")? != Some(true)
                || row.try_get::<Option<String>, _>("run_hash")?.as_deref()
                    != Some(receipt.result_hash.as_str())
                || row.try_get::<Option<String>, _>("actual_snapshot_hash")?
                    != receipt.snapshot_hash
                || row.try_get::<Option<String>, _>("run_episode")?.as_deref()
                    != Some(plan.request.episode_id.as_str())
                || row.try_get::<Option<DateTime<Utc>>, _>("as_of")? != Some(source.as_of)
                || row.try_get::<Option<DateTime<Utc>>, _>("last_as_of")? != Some(source.as_of)
                || row.try_get::<Option<Uuid>, _>("source_episode_run_id")?
                    != Some(source.episode_run_id)
                || row.try_get::<Option<String>, _>("rule_hash")?
                    != Some(request.state_rules.content_hash()?)
            {
                return Err(conflict("history_state_receipt").into());
            }
            result
                .entry(plan.request.episode_id.clone())
                .or_default()
                .push(status);
        }
    }
    tx.commit().await?;
    bounded_encoding(&result, request.rules.maximum_metadata_bytes)?;
    Ok(result)
}

async fn origins(
    tx: &mut Transaction<'_, Postgres>,
    request: &HistoryRunRequest,
    run: &crate::application::episode_runs::EpisodeRun,
    ancestors: &[Uuid],
    targets: &[HistoryStateTarget],
    remaining: &mut usize,
) -> Result<BTreeMap<String, ThemeOrigin>> {
    let ids: Vec<_> = targets
        .iter()
        .map(|target| target.snapshot_id.clone())
        .collect();
    let selected = sqlx::query("SELECT s.run_id,s.snapshot_id,octet_length(s.content::text)::bigint AS bytes FROM episode_snapshot s JOIN episode_run r ON r.id=s.run_id WHERE s.run_id=ANY($1) AND s.snapshot_id=ANY($2) AND r.sealed ORDER BY s.snapshot_id COLLATE \"C\" LIMIT $3")
        .bind(ancestors).bind(&ids).bind((targets.len()+1) as i64).fetch_all(&mut **tx).await?;
    if selected.len() != targets.len() {
        return Err(conflict("history_state_target_snapshot").into());
    }
    for row in &selected {
        charge(remaining, row.try_get("bytes")?)?;
    }
    let mut result = BTreeMap::new();
    for row in selected {
        // Decode one full snapshot at a time to verify its actual hash. Projecting
        // only origin would trust an unverified fragment of an arbitrary branch.
        let row = sqlx::query("SELECT s.snapshot_id,s.episode_id,s.content,s.content_hash,r.chain_id,r.as_of,r.sequence,r.source_run_id,r.policy_hash,r.build_fingerprint FROM episode_snapshot s JOIN episode_run r ON r.id=s.run_id WHERE s.run_id=$1 AND s.snapshot_id=$2 AND r.sealed")
            .bind(row.get::<Uuid, _>("run_id")).bind(row.get::<String, _>("snapshot_id"))
            .fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
        let snapshot: EpisodeSnapshot = typed(row.try_get("content")?)?;
        snapshot.validate(&request.episode_rules)?;
        let target = targets
            .iter()
            .find(|target| target.snapshot_id == snapshot.snapshot_id)
            .ok_or_else(|| conflict("history_state_target_snapshot"))?;
        if content_hash(&snapshot)? != row.try_get::<String, _>("content_hash")?
            || snapshot.snapshot_id != row.try_get::<String, _>("snapshot_id")?
            || snapshot.episode_id != row.try_get::<String, _>("episode_id")?
            || snapshot.episode_id != target.episode_id
            || snapshot.context.chain_id != run.context.chain_id
            || snapshot.context.chain_id != row.try_get::<String, _>("chain_id")?
            || snapshot.context.policy_hash != run.context.policy_hash
            || snapshot.context.policy_hash != row.try_get::<String, _>("policy_hash")?
            || snapshot.context.build_fingerprint != run.context.build_fingerprint
            || snapshot.context.build_fingerprint
                != row.try_get::<String, _>("build_fingerprint")?
            || snapshot.context.as_of > run.context.as_of
            || snapshot.context.as_of != row.try_get::<DateTime<Utc>, _>("as_of")?
            || i64::from(snapshot.context.sequence) != i64::from(row.try_get::<i32, _>("sequence")?)
            || snapshot.context.source_run_id != row.try_get::<Uuid, _>("source_run_id")?
            || result
                .insert(target.episode_id.clone(), snapshot.observation.origin)
                .is_some()
        {
            return Err(conflict("history_state_target_snapshot").into());
        }
    }
    Ok(result)
}

fn prior(input: &PreparedHistoryInput, day: usize, origin: &ThemeOrigin) -> Result<Option<Uuid>> {
    let mut selected = None;
    for member in input
        .prior_members
        .iter()
        .chain(input.days[..day].iter().flat_map(|source| &source.members))
    {
        if &member.origin != origin || member.as_of >= input.days[day].as_of {
            continue;
        }
        match selected {
            Some((as_of, id)) if as_of == member.as_of && id != member.run_id => {
                return Err(conflict("history_member_ambiguity").into());
            }
            Some((as_of, _)) if as_of > member.as_of => {}
            _ => selected = Some((member.as_of, member.run_id)),
        }
    }
    Ok(selected.map(|(_, id)| id))
}

pub(crate) async fn state_page(
    store: &PgStore,
    parent: Uuid,
    request: &HistoryRunRequest,
    input: &PreparedHistoryInput,
    cursor: &HistoryCursor,
) -> Result<Vec<HistoryWork>> {
    input.validate(request)?;
    cursor.validate(request)?;
    let day = cursor.day_index;
    if parent.is_nil() || day >= input.days.len() || cursor.phase != HistoryPhase::States {
        return Err(conflict("history_state_coordinate").into());
    }
    let today = store.history_day_plan(parent, day).await?;
    let targets: Vec<_> = today
        .targets
        .targets
        .into_iter()
        .filter(|target| {
            cursor
                .after_key
                .as_ref()
                .is_none_or(|after| &target.episode_id > after)
        })
        .take(request.rules.plan_page_size)
        .collect();
    if targets.is_empty() {
        return Ok(vec![]);
    }
    let run = store.episode_run(today.episode_run_id).await?;
    if !run.sealed
        || run.content_hash.as_ref() != Some(&today.episode_hash)
        || run.context.as_of != input.days[day].as_of
        || run.context.source_run_id != input.days[day].evidence_run_id
        || run.context.policy_hash != input.policy_hash
        || run.context.build_fingerprint != input.build_fingerprint
    {
        return Err(conflict("history_state_episode").into());
    }
    // Current run plus bounded predecessors, never every run sharing a chain id.
    let mut branch = vec![run.id];
    branch.extend(ancestors(store, run.previous_run_id).await?);
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx)
        .await?;
    let mut remaining = request.rules.maximum_metadata_bytes * 2;
    let origins = origins(&mut tx, request, &run, &branch, &targets, &mut remaining).await?;
    tx.commit().await?;
    let episodes = targets
        .iter()
        .map(|target| target.episode_id.clone())
        .collect::<Vec<_>>();
    let mut previous =
        confirmed_states(store, parent, request, &episodes, day, &mut remaining).await?;
    let prefix = episode_prefix(store, parent, input, day).await?;
    let mut works = Vec::with_capacity(targets.len());
    for target in targets {
        let origin = origins
            .get(&target.episode_id)
            .ok_or_else(|| conflict("history_state_origin"))?;
        let earlier = previous.remove(&target.episode_id).unwrap_or_default();
        let mut sources = prefix.clone();
        let mut progress = None;
        for (index, old) in earlier.iter().enumerate() {
            let HistoryChildRequest::State { plan, .. } = &old.work.child else {
                return Err(conflict("history_state_work_kind").into());
            };
            let receipt = old
                .receipt
                .as_ref()
                .ok_or_else(|| conflict("history_state_unconfirmed"))?;
            if (index > 0 && earlier[index - 1].work.day_index + 1 != plan.day_index)
                || plan.window.first_day_index != earlier[0].work.day_index
            {
                return Err(conflict("history_state_continuity").into());
            }
            let source = plan
                .request
                .sources
                .last()
                .ok_or_else(|| conflict("history_state_sources"))?;
            let resolved = sources
                .get_mut(plan.day_index)
                .ok_or_else(|| conflict("history_state_sources"))?;
            if resolved.episode_run_id != source.episode_run_id || resolved.as_of != source.as_of {
                return Err(conflict("history_state_sources").into());
            }
            resolved.member_run_id = source.member_run_id;
            progress = Some(HistoryStateProgress {
                window: plan.window.clone(),
                day_index: plan.day_index,
                source_prefix_hash: plan.source_prefix_hash.clone(),
                last_sealed: Some(HistoryStateSnapshotRef {
                    run_id: receipt.child_id,
                    snapshot_as_of: source.as_of,
                    content_hash: receipt
                        .snapshot_hash
                        .clone()
                        .ok_or_else(|| conflict("history_state_receipt"))?,
                }),
            });
        }
        let mut members = input.days[day]
            .members
            .iter()
            .filter(|member| &member.origin == origin);
        sources[day].member_run_id = members.next().map(|member| member.run_id);
        if members.next().is_some() {
            return Err(conflict("history_member_ambiguity").into());
        }
        let plan = plan_state_prefix(
            request,
            HistoryStateCoordinate {
                parent_id: parent,
                episode_id: &target.episode_id,
                day_index: day,
            },
            &sources,
            progress.as_ref(),
            prior(input, day, origin)?,
        )?;
        let work = HistoryWork::new(
            parent,
            day,
            HistoryChildRequest::State {
                plan: Box::new(plan),
                target,
                origin: origin.clone(),
            },
        )?;
        work.validate(request, parent)?;
        works.push(work);
    }
    bounded_encoding(&works, request.rules.maximum_metadata_bytes)?;
    Ok(works)
}
