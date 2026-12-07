//! One bounded plan page or a complete day manifest. Planning never executes a child.
use super::{facts::PgStore, history_runs::typed};
use crate::{
    application::{
        error::Result,
        history_inputs::{capacity, conflict},
        history_runs::{
            HistoryChildReference, HistoryDayResult, HistoryMutation, HistoryRepository,
        },
    },
    domain::{
        history_request::HistoryRunRequest,
        history_work::{HistoryCursor, HistoryPhase},
        policy::content_hash,
        state_inputs::bounded_encoding,
    },
};
use sqlx::Row;
use uuid::Uuid;

async fn day_result(
    store: &PgStore,
    parent: Uuid,
    request: &HistoryRunRequest,
    day: usize,
) -> Result<HistoryDayResult> {
    let plan = store.history_day_plan(parent, day).await?;
    let source_hash: String = sqlx::query_scalar(
        "SELECT content_hash FROM theme_history_source WHERE job_id=$1 AND ordinal=$2",
    )
    .bind(parent)
    .bind(day as i32)
    .fetch_one(&store.pool)
    .await?;
    let mut episode = None;
    let mut states = Vec::new();
    let mut outcomes = Vec::new();
    let mut after = String::new();
    let mut bytes = 0usize;
    loop {
        // Compact references have independent transfer preflight; a page never
        // loads large frozen child requests or their price histories.
        let sizes=sqlx::query("SELECT w.work_key,octet_length(history_child_reference(w,r)::text)::bigint AS bytes FROM theme_history_work w JOIN theme_history_child_result r USING(parent_id,work_key) WHERE w.parent_id=$1 AND w.day_index=$2 AND w.work_key>$3 ORDER BY w.work_key LIMIT 128")
            .bind(parent).bind(day as i32).bind(&after).fetch_all(&store.pool).await?;
        if sizes.is_empty() {
            break;
        }
        let mut keys = Vec::with_capacity(sizes.len());
        for size in sizes {
            let row_bytes = usize::try_from(size.try_get::<i64, _>("bytes")?)
                .map_err(|_| capacity("history_day_output_bytes"))?;
            bytes = bytes
                .checked_add(row_bytes)
                .ok_or_else(|| capacity("history_day_output_bytes"))?;
            if bytes > request.rules.maximum_day_output_bytes.saturating_mul(2) {
                return Err(capacity("history_day_output_bytes").into());
            }
            keys.push(size.try_get::<String, _>("work_key")?);
        }
        let rows=sqlx::query("SELECT w.work_key,w.kind,history_child_reference(w,r) AS reference FROM theme_history_work w JOIN theme_history_child_result r USING(parent_id,work_key) WHERE w.parent_id=$1 AND w.work_key=ANY($2) ORDER BY w.work_key")
            .bind(parent).bind(&keys).fetch_all(&store.pool).await?;
        if rows.len() != keys.len() {
            return Err(conflict("history_day_inventory").into());
        }
        for (row, key) in rows.into_iter().zip(keys) {
            after = row.try_get("work_key")?;
            if after != key {
                return Err(conflict("history_day_inventory").into());
            }
            let kind: String = row.try_get("kind")?;
            let reference: HistoryChildReference = typed(row.try_get("reference")?)?;
            reference.validate(&kind, parent, day)?;
            match kind.as_str() {
                "theme_episodes" => {
                    if episode.replace(reference).is_some() {
                        return Err(conflict("history_episode_inventory").into());
                    }
                }
                "theme_states" => states.push(reference),
                "theme_outcomes" => outcomes.push(reference),
                _ => return Err(conflict("history_day_kind").into()),
            }
        }
    }
    states.sort_by(|a, b| a.episode_id.cmp(&b.episode_id));
    outcomes.sort_by(|a, b| (a.trigger_day, &a.episode_id).cmp(&(b.trigger_day, &b.episode_id)));
    let mut result = HistoryDayResult {
        parent_id: parent,
        day_index: day,
        source_hash,
        day_plan_hash: plan.content_hash,
        episode: episode.ok_or_else(|| conflict("history_episode_inventory"))?,
        states,
        outcomes,
        limitations: vec![
            "exploratory_only".into(),
            "historical_availability_not_verified".into(),
            "unvalidated_state_parameters".into(),
            "outcome_labels_do_not_feed_state".into(),
            "incomplete_future_evidence_remains_unknown".into(),
            "not_verified_prediction_or_executable_total_return".into(),
        ],
        content_hash: String::new(),
    };
    bounded_encoding(&result, request.rules.maximum_day_output_bytes)?;
    result.content_hash = result.fingerprint()?;
    result.validate()?;
    Ok(result)
}

pub(crate) async fn next(
    store: &PgStore,
    parent: Uuid,
    before: &HistoryCursor,
) -> Result<(HistoryCursor, HistoryMutation)> {
    let request = store.history_request(parent).await?;
    before.validate(&request)?;
    if before.day_index >= request.sources.len()
        || before.micro_steps >= request.rules.maximum_micro_steps
    {
        return Err(capacity("history_micro_steps").into());
    }
    let mut after = before.clone();
    after.micro_steps += 1;
    if before.phase == HistoryPhase::Seal {
        let result = day_result(store, parent, &request, before.day_index).await?;
        after.day_index += 1;
        after.phase = if after.day_index == request.sources.len() {
            HistoryPhase::Seal
        } else {
            HistoryPhase::Episode
        };
        after.after_key = None;
        after.validate(&request)?;
        return Ok((
            after,
            HistoryMutation::FinishDay {
                result: Box::new(result),
            },
        ));
    }
    let input = store.history_input(parent).await?;
    let works = match before.phase {
        HistoryPhase::Episode => {
            let work = super::history_episode_work::episode_work(
                store,
                parent,
                &request,
                &input,
                before.day_index,
            )
            .await?;
            after.phase = HistoryPhase::States;
            after.after_key = None;
            vec![work]
        }
        HistoryPhase::States => {
            let works =
                super::history_state_work::state_page(store, parent, &request, &input, before)
                    .await?;
            if let Some(last) = works.last() {
                after.after_key = last.child.episode_id().map(str::to_owned);
                after.trigger_count+=works.iter().filter(|work|matches!(&work.child,crate::domain::history_work::HistoryChildRequest::State{target,..} if target.candidate==Some(true))).count();
            } else {
                after.phase = HistoryPhase::Outcomes;
                after.after_key = None;
            }
            works
        }
        HistoryPhase::Outcomes => {
            let page =
                super::history_outcome_work::page(store, parent, &request, &input, before).await?;
            if page.after_key.is_none() {
                after.phase = HistoryPhase::Seal;
            }
            after.after_key = page.after_key;
            page.works
        }
        HistoryPhase::Seal => unreachable!("handled day publication above"),
    };
    after.validate(&request)?;
    let mutation = HistoryMutation::Plan { works };
    bounded_encoding(&mutation, request.rules.maximum_metadata_bytes)?;
    // Force an explicit, bounded representation before the lease transaction.
    content_hash(&mutation)?;
    Ok((after, mutation))
}
