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
        history_work::{
            HistoryChildReceipt, HistoryChildRequest, HistoryCursor, HistoryPhase, HistoryWork,
        },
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
    let input = store.history_input(parent).await?;
    let source_hash = content_hash(
        input
            .days
            .get(day)
            .ok_or_else(|| conflict("history_day_index"))?,
    )?;
    let rows = sqlx::query(
        "SELECT w.step_key,w.content AS work_content,r.content AS receipt_content
         FROM job_unit_receipt w
         JOIN job_unit_receipt r
           ON r.job_id=w.job_id AND r.unit_kind='history_result' AND r.step_key=w.step_key
         WHERE w.job_id=$1 AND w.unit_kind='history_work'
           AND (w.content->>'day_index')::int=$2
         ORDER BY w.step_key",
    )
    .bind(parent)
    .bind(day as i32)
    .fetch_all(&store.pool)
    .await?;

    let mut episode = None;
    let mut states = Vec::new();
    let mut outcomes = Vec::new();
    for row in rows {
        let work: HistoryWork = typed(row.try_get("work_content")?)?;
        let receipt: HistoryChildReceipt = typed(row.try_get("receipt_content")?)?;
        let kind = work.child.kind();
        let state_window = match &work.child {
            HistoryChildRequest::State { plan, .. } => Some(plan.window.clone()),
            _ => None,
        };
        let reference = HistoryChildReference {
            work_key: work.work_key.clone(),
            episode_id: work.child.episode_id().map(str::to_owned),
            trigger_day: work.child.trigger_day(),
            receipt,
            state_window,
        };
        reference.validate(kind, parent, day)?;
        match kind {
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
                after.trigger_count += works
                    .iter()
                    .filter(|work| {
                        matches!(
                            &work.child,
                            HistoryChildRequest::State { target, .. } if target.candidate == Some(true)
                        )
                    })
                    .count();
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
    content_hash(&mutation)?;
    Ok((after, mutation))
}
