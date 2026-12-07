//! Complete causal trigger scans. A page may contain no maturities, but its
//! durable cursor still identifies the actual last scanned trigger.
use super::{
    facts::PgStore,
    history_commits::outcome_position,
    history_runs::typed,
    history_state_work::{confirmed_states, episode_prefix},
    state_sources::SourceBudget,
};
use crate::{
    application::{
        error::Result,
        history_inputs::{PreparedHistoryInput, conflict},
    },
    domain::{
        history_outcome_plan::{
            HistoryOutcomePredecessor, HistoryOutcomeSelection, maturity_days, plan_outcome_version,
        },
        history_request::HistoryRunRequest,
        history_work::{HistoryChildRequest, HistoryCursor, HistoryWork},
        outcome_plan::OutcomePlan,
        outcome_request::OutcomeSourceRequest,
        outcome_version::OutcomePrevious,
        theme_evidence::ThemeOrigin,
    },
};
use sqlx::Row;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(crate) struct OutcomeWorkPage {
    pub works: Vec<HistoryWork>,
    pub after_key: Option<String>,
}

fn member(input: &PreparedHistoryInput, day: usize, origin: &ThemeOrigin) -> Option<Uuid> {
    input.days[day]
        .members
        .iter()
        .find(|member| &member.origin == origin)
        .map(|member| member.run_id)
}
fn core(input: &PreparedHistoryInput, trigger: usize, origin: &ThemeOrigin) -> Option<Uuid> {
    input
        .prior_members
        .iter()
        .chain(input.days[..=trigger].iter().flat_map(|day| &day.members))
        .filter(|member| &member.origin == origin && member.as_of <= input.days[trigger].as_of)
        .max_by_key(|member| member.as_of)
        .map(|member| member.run_id)
}

async fn predecessor(
    store: &PgStore,
    parent: Uuid,
    trigger: usize,
    day: usize,
    episode: &str,
    budget: &mut SourceBudget,
) -> Result<(OutcomePlan, OutcomePrevious)> {
    let row = sqlx::query(
        "SELECT r.child_job_id AS child_id,
                r.content_hash AS result_hash,
                r.content->>'plan_hash' AS plan_hash,
                o.evaluation_as_of,o.visible_from,o.correction_floor,
                o.plan,octet_length(o.plan::text)::bigint AS bytes
         FROM job_unit_receipt w
         JOIN job_unit_receipt r
           ON r.job_id=w.job_id AND r.unit_kind='history_result' AND r.step_key=w.step_key
         JOIN outcome_run o
           ON o.id=r.child_job_id AND o.sealed
          AND o.content_hash=r.content_hash
          AND o.plan_hash=(r.content->>'plan_hash')
         WHERE w.job_id=$1 AND w.unit_kind='history_work'
           AND w.content#>>'{child,kind}'='outcome'
           AND (w.content#>>'{child,plan,trigger_day}')::int=$2
           AND (w.content->>'day_index')::int<$3
           AND w.content#>>'{child,plan,request,episode_id}'=$4
         ORDER BY (w.content->>'day_index')::int DESC LIMIT 1",
    )
    .bind(parent)
    .bind(trigger as i32)
    .bind(day as i32)
    .bind(episode)
    .fetch_optional(&store.pool)
    .await?
    .ok_or_else(|| conflict("history_outcome_predecessor"))?;
    budget.charge(row.try_get("bytes")?)?;
    let previous = OutcomePrevious {
        run_id: row.try_get("child_id")?,
        result_hash: row.try_get("result_hash")?,
        plan_hash: row.try_get("plan_hash")?,
        evaluation_as_of: row.try_get("evaluation_as_of")?,
        visible_from: row.try_get("visible_from")?,
        correction_floor: row.try_get("correction_floor")?,
    };
    let plan: OutcomePlan = typed(row.try_get("plan")?)?;
    if plan.content_hash != previous.plan_hash {
        return Err(conflict("history_outcome_plan_hash").into());
    }
    Ok((plan, previous))
}

pub(crate) async fn page(
    store: &PgStore,
    parent: Uuid,
    request: &HistoryRunRequest,
    input: &PreparedHistoryInput,
    cursor: &HistoryCursor,
) -> Result<OutcomeWorkPage> {
    cursor.validate(request)?;
    let (before_day, before_episode) = outcome_position(cursor.after_key.as_deref())?;
    let rows = sqlx::query(
        "SELECT (content->>'day_index')::int AS day_index,
                content#>>'{child,target,episode_id}' AS episode_id
         FROM job_unit_receipt
         WHERE job_id=$1 AND unit_kind='history_work'
           AND content#>>'{child,kind}'='state'
           AND (content->>'day_index')::int<=$2
           AND content#>'{child,target,candidate}'='true'::jsonb
           AND ((content->>'day_index')::int, content#>>'{child,target,episode_id}')>($3,$4)
         ORDER BY (content->>'day_index')::int, content#>>'{child,target,episode_id}'
         LIMIT $5",
    )
    .bind(parent)
    .bind(cursor.day_index as i32)
    .bind(before_day)
    .bind(before_episode)
    .bind(request.rules.plan_page_size as i64)
    .fetch_all(&store.pool)
    .await?;
    if rows.is_empty() {
        return Ok(OutcomeWorkPage {
            works: vec![],
            after_key: None,
        });
    }
    let episodes = rows
        .iter()
        .map(|row| row.try_get::<String, _>("episode_id"))
        .collect::<std::result::Result<BTreeSet<_>, _>>()?
        .into_iter()
        .collect::<Vec<_>>();
    let mut metadata_remaining = request.rules.maximum_metadata_bytes.saturating_mul(2);
    let states = confirmed_states(
        store,
        parent,
        request,
        &episodes,
        cursor.day_index + 1,
        &mut metadata_remaining,
    )
    .await?;
    let episode_sources = episode_prefix(store, parent, input, cursor.day_index).await?;
    let mut budget = SourceBudget::new();
    let mut works = Vec::new();
    let mut after_key = None;
    for row in rows {
        let trigger = row.try_get::<i32, _>("day_index")? as usize;
        let episode: String = row.try_get("episode_id")?;
        after_key = Some(format!("{trigger:02}:{episode}"));
        let selected = states
            .get(&episode)
            .ok_or_else(|| conflict("history_trigger_state"))?;
        let by_day: BTreeMap<_, _> = selected
            .iter()
            .map(|state| (state.work.day_index, state))
            .collect();
        let initial = by_day
            .get(&trigger)
            .ok_or_else(|| conflict("history_trigger_state"))?;
        let HistoryChildRequest::State {
            origin: trigger_origin,
            target,
            ..
        } = &initial.work.child
        else {
            return Err(conflict("history_trigger_state").into());
        };
        if target.candidate != Some(true) {
            return Err(conflict("history_trigger_candidate").into());
        }
        let prior = if trigger == cursor.day_index {
            None
        } else {
            Some(
                predecessor(
                    store,
                    parent,
                    trigger,
                    cursor.day_index,
                    &episode,
                    &mut budget,
                )
                .await?,
            )
        };
        if let Some((plan, _)) = &prior
            && !maturity_days(request, trigger, plan)?.contains(&cursor.day_index)
        {
            continue;
        }
        let core_member_run_id = prior.as_ref().map_or_else(
            || core(input, trigger, trigger_origin),
            |(plan, _)| plan.candidate.core.as_ref().map(|core| core.member_run_id),
        );
        let mut origin = trigger_origin.clone();
        let mut sources = Vec::with_capacity(episode_sources.len());
        for (day, episode_source) in episode_sources.iter().enumerate() {
            let selected_state = by_day.get(&day);
            if let Some(state) = selected_state {
                let HistoryChildRequest::State { origin: actual, .. } = &state.work.child else {
                    return Err(conflict("history_outcome_state").into());
                };
                origin = actual.clone();
            }
            sources.push(OutcomeSourceRequest {
                report_id: input.days[day].report_id,
                as_of: input.days[day].as_of,
                episode_run_id: Some(episode_source.episode_run_id),
                member_run_id: if day < trigger {
                    None
                } else {
                    member(input, day, &origin)
                },
                state_run_id: if day < trigger {
                    None
                } else {
                    selected_state.and_then(|state| state.child_id)
                },
            });
        }
        let plan = plan_outcome_version(
            request,
            HistoryOutcomeSelection {
                parent_id: parent,
                trigger_day: trigger,
                day_index: cursor.day_index,
                episode_id: &episode,
                source_prefix: &sources,
                core_member_run_id,
                predecessor: prior
                    .as_ref()
                    .map(|(plan, previous)| HistoryOutcomePredecessor { plan, previous }),
            },
        )?;
        let work = HistoryWork::new(
            parent,
            cursor.day_index,
            HistoryChildRequest::Outcome {
                plan: Box::new(plan),
            },
        )?;
        work.validate(request, parent)?;
        works.push(work);
    }
    Ok(OutcomeWorkPage { works, after_key })
}
