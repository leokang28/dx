//! Read a fixed history prefix and its bounded child references in one transaction.
use super::{
    facts::PgStore,
    history_query_view::{charge, count, view},
    history_runs::typed,
};
use crate::{
    application::{
        error::Result,
        history_inputs::{HistoryDaySource, conflict},
        history_queries::*,
        history_runs::{HistoryChildReference, HistoryDayPlan, HistoryDayResult},
    },
    domain::{
        history_rules::HistoryRules,
        record::Provenance,
        state_inputs::bounded_encoding,
        state_rules::{StateRules, ThemeState},
        state_tracking::{StateSnapshot, StateStatus},
        time::{Mode, validate_timestamp},
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

async fn read_tx(store: &PgStore) -> Result<Transaction<'static, Postgres>> {
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

async fn fixed_view(
    tx: &mut Transaction<'_, Postgres>,
    context: &HistoryReadContext,
) -> Result<HistoryView> {
    context.validate()?;
    let result = view(
        tx,
        &HistoryViewRequest {
            parent_id: context.parent_id,
            through_day: Some(context.through_day),
            as_of: context.as_of,
        },
    )
    .await?;
    if result.context != *context {
        return Err(conflict("history_query_context").into());
    }
    Ok(result)
}

fn selected_day(view: &HistoryView, day: usize) -> Result<&HistoryDayIndex> {
    // Validate usize before any SQL narrowing, including detail endpoints that
    // are not protected by a page cursor.
    view.days
        .get(day)
        .filter(|index| index.day_index == day)
        .ok_or_else(|| conflict("history_day_index").into())
}

fn validate_result(
    result: &HistoryDayResult,
    view: &HistoryView,
    index: &HistoryDayIndex,
) -> Result<()> {
    result.validate()?;
    if result.parent_id != view.context.parent_id
        || result.day_index != index.day_index
        || result.source_hash != index.source_hash
        || result.day_plan_hash != index.day_plan_hash
        || result.content_hash != index.content_hash
        || result.states.len() != index.states
        || result.outcomes.len() != index.outcomes
    {
        return Err(conflict("history_query_day_result").into());
    }
    Ok(())
}

async fn day_result(
    tx: &mut Transaction<'_, Postgres>,
    view: &HistoryView,
    index: &HistoryDayIndex,
    remaining: &mut usize,
) -> Result<HistoryDayResult> {
    let metadata = sqlx::query(
        "SELECT octet_length(d.content::text)::bigint AS bytes,
                p.artifact_id AS episode_run_id,
                p.content->>'episode_hash' AS episode_hash,
                e.sealed,e.content_hash,e.as_of,e.source_run_id,e.rule_hash,
                e.policy_hash=(j.request_payload#>'{frozen_input,days}'->d.ordinal->>'policy_hash') AS same_policy,
                (j.request_payload#>'{frozen_input,days}'->d.ordinal->>'evidence_run_id')::uuid AS evidence_run_id
         FROM job_unit_receipt d
         JOIN job_unit_receipt p
           ON p.job_id=d.job_id AND p.unit_kind='history_day_plan' AND p.ordinal=d.ordinal
         JOIN episode_run e ON e.id=p.artifact_id
         JOIN job j ON j.id=d.job_id
         WHERE d.job_id=$1 AND d.unit_kind='history_day' AND d.ordinal=$2",
    )
    .bind(view.context.parent_id)
    .bind(index.day_index as i32)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| conflict("history_query_day_inventory"))?;
    charge(
        remaining,
        metadata.try_get("bytes")?,
        HistoryRules::baseline().maximum_day_output_bytes * 2,
    )?;
    if !metadata.try_get::<bool, _>("sealed")?
        || metadata.try_get::<Option<String>, _>("content_hash")?
            != metadata.try_get::<Option<String>, _>("episode_hash")?
        || metadata.try_get::<DateTime<Utc>, _>("as_of")? != index.as_of
        || metadata.try_get::<Uuid, _>("source_run_id")?
            != metadata.try_get::<Uuid, _>("evidence_run_id")?
        || metadata.try_get::<String, _>("rule_hash")? != view.context.rule_hashes.episode
        || metadata.try_get::<Option<bool>, _>("same_policy")? != Some(true)
    {
        return Err(conflict("history_query_episode").into());
    }
    let row = sqlx::query(
        "SELECT content FROM job_unit_receipt
         WHERE job_id=$1 AND unit_kind='history_day' AND ordinal=$2",
    )
    .bind(view.context.parent_id)
    .bind(index.day_index as i32)
    .fetch_one(&mut **tx)
    .await?;
    let result: HistoryDayResult = typed(row.try_get("content")?)?;
    validate_result(&result, view, index)?;
    if result.episode.receipt.child_id != metadata.try_get::<Uuid, _>("episode_run_id")?
        || Some(result.episode.receipt.result_hash.as_str())
            != metadata
                .try_get::<Option<String>, _>("episode_hash")?
                .as_deref()
    {
        return Err(conflict("history_query_episode_receipt").into());
    }
    Ok(result)
}

async fn state_reference(
    tx: &mut Transaction<'_, Postgres>,
    view: &HistoryView,
    index: &HistoryDayIndex,
    episode_run_id: Uuid,
    reference: &HistoryChildReference,
    remaining: &mut usize,
) -> Result<()> {
    reference.validate("theme_states", view.context.parent_id, index.day_index)?;
    let window = reference
        .state_window
        .as_ref()
        .ok_or_else(|| conflict("history_state_window"))?;
    let first = selected_day(view, window.window_start_index)?;
    let rows = index.day_index - window.window_start_index + 1;
    let r = sqlx::query(
        "SELECT r.sealed,r.content_hash AS run_hash,r.prepared_hash,r.episode_id,r.mode,
                r.provenance,r.policy_hash,r.rule_version,r.rule_hash,r.input_hash,
                (r.result->>'input_hash')=r.input_hash AS same_input,
                r.first_as_of,r.last_as_of,r.expected_snapshots,
                r.prior_member_run_id,r.previous_run_id,r.previous_as_of,
                j.request_payload#>>'{frozen_input,previous,content_hash}' AS window_previous_hash,
                s.ordinal,s.as_of,s.source_episode_run_id,s.episode_id AS snapshot_episode,
                s.state,s.state_status,s.changed_at,s.content_hash AS snapshot_hash,
                octet_length(s.content::text)::bigint AS bytes,
                s.content IS NOT DISTINCT FROM (r.result->'snapshots'->s.ordinal) AS matches_result,
                CASE WHEN s.ordinal=0 THEN j.request_payload#>>'{frozen_input,previous,content_hash}'
                     ELSE (SELECT previous.content_hash FROM theme_state_snapshot previous
                           WHERE previous.run_id=r.id AND previous.ordinal=s.ordinal-1)
                END AS previous_hash,
                e.session_date,e.sealed AS episode_sealed,e.as_of AS episode_as_of,
                e.policy_hash AS episode_policy_hash
         FROM theme_state_run r
         JOIN job j ON j.id=r.id
         JOIN theme_state_snapshot s ON s.run_id=r.id AND s.as_of=r.last_as_of
         JOIN episode_run e ON e.id=s.source_episode_run_id
         WHERE r.id=$1",
    )
    .bind(reference.receipt.child_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| conflict("history_query_state"))?;
    let rules = StateRules::registered(&r.try_get::<String, _>("rule_version")?)?;
    charge(
        remaining,
        r.try_get("bytes")?,
        rules.maximum_output_bytes * 2,
    )?;
    let mode: Mode = typed(serde_json::Value::String(r.try_get("mode")?))?;
    let provenance: Provenance = typed(serde_json::Value::String(r.try_get("provenance")?))?;
    if !r.try_get::<bool, _>("sealed")?
        || !r.try_get::<bool, _>("episode_sealed")?
        || r.try_get::<Option<String>, _>("run_hash")?.as_ref()
            != Some(&reference.receipt.result_hash)
        || r.try_get::<String, _>("prepared_hash")? != reference.receipt.result_hash
        || r.try_get::<String, _>("snapshot_hash")?
            != *reference
                .receipt
                .snapshot_hash
                .as_ref()
                .ok_or_else(|| conflict("history_state_receipt"))?
        || Some(&r.try_get::<String, _>("episode_id")?) != reference.episode_id.as_ref()
        || r.try_get::<String, _>("snapshot_episode")? != r.try_get::<String, _>("episode_id")?
        || r.try_get::<String, _>("rule_hash")? != view.context.rule_hashes.state
        || rules.content_hash()? != view.context.rule_hashes.state
        || r.try_get::<Option<Uuid>, _>("prior_member_run_id")? != window.prior_member_run_id
        || r.try_get::<Option<Uuid>, _>("previous_run_id")?
            != window
                .previous_snapshot
                .as_ref()
                .map(|previous| previous.run_id)
        || r.try_get::<Option<DateTime<Utc>>, _>("previous_as_of")?
            != window
                .previous_snapshot
                .as_ref()
                .map(|previous| previous.snapshot_as_of)
        || r.try_get::<Option<String>, _>("window_previous_hash")?
            .as_deref()
            != window
                .previous_snapshot
                .as_ref()
                .map(|previous| previous.content_hash.as_str())
        || mode != view.context.mode
        || provenance != Provenance::Source
        || r.try_get::<DateTime<Utc>, _>("first_as_of")? != window.window_start
        || window.window_start != first.as_of
        || r.try_get::<DateTime<Utc>, _>("last_as_of")? != index.as_of
        || r.try_get::<DateTime<Utc>, _>("as_of")? != index.as_of
        || r.try_get::<DateTime<Utc>, _>("episode_as_of")? != index.as_of
        || count(r.try_get("expected_snapshots")?)? != rows
        || count(r.try_get("ordinal")?)? != rows - 1
        || r.try_get::<Uuid, _>("source_episode_run_id")? != episode_run_id
        || r.try_get::<String, _>("policy_hash")?
            != r.try_get::<String, _>("episode_policy_hash")?
        || !r.try_get::<bool, _>("matches_result")?
        || r.try_get::<Option<bool>, _>("same_input")? != Some(true)
    {
        return Err(conflict("history_query_state").into());
    }
    let body = sqlx::query("SELECT content FROM theme_state_snapshot WHERE run_id=$1 AND as_of=$2")
        .bind(reference.receipt.child_id)
        .bind(index.as_of)
        .fetch_one(&mut **tx)
        .await?;
    let snapshot: StateSnapshot = typed(body.try_get("content")?)?;
    bounded_encoding(&snapshot, rules.maximum_output_bytes)?;
    snapshot.validate(&rules)?;
    validate_timestamp(snapshot.changed_at, "state_changed_at")?;
    validate_timestamp(snapshot.frame.as_of, "state_as_of")?;
    let state: ThemeState = typed(serde_json::Value::String(r.try_get("state")?))?;
    let status: StateStatus = typed(serde_json::Value::String(r.try_get("state_status")?))?;
    if Some(&snapshot.episode_id) != reference.episode_id.as_ref()
        || Some(&snapshot.content_hash) != reference.receipt.snapshot_hash.as_ref()
        || snapshot.mode != mode
        || snapshot.provenance != provenance
        || snapshot.policy_hash != r.try_get::<String, _>("policy_hash")?
        || snapshot.previous_hash != r.try_get::<Option<String>, _>("previous_hash")?
        || snapshot.state != state
        || snapshot.state_status != status
        || snapshot.changed_at != r.try_get::<DateTime<Utc>, _>("changed_at")?
        || snapshot.frame.as_of != index.as_of
        || snapshot.frame.session_date != r.try_get::<NaiveDate, _>("session_date")?
    {
        return Err(conflict("history_query_state_snapshot").into());
    }
    Ok(())
}

/// Reuses the same caller-owned snapshot and transfer budget; never acquires a pool connection.
pub(super) async fn day_detail(
    tx: &mut Transaction<'_, Postgres>,
    view: &HistoryView,
    day: usize,
    remaining: &mut usize,
) -> Result<HistoryDayDetail> {
    let context = &view.context;
    let index = selected_day(view, day)?;
    let metadata = sqlx::query(
        "SELECT octet_length((j.request_payload#>'{frozen_input,days}'->$2)::text)::bigint AS source_bytes,
                octet_length(p.content::text)::bigint AS plan_bytes,
                j.request_payload->'source_hashes'->>$2 AS source_hash,
                p.content_hash AS plan_hash,
                p.artifact_id AS episode_run_id,
                p.content->>'episode_hash' AS episode_hash
         FROM job j
         JOIN job_unit_receipt p
           ON p.job_id=j.id AND p.unit_kind='history_day_plan' AND p.ordinal=$2
         WHERE j.id=$1 AND j.kind='theme_history'",
    )
    .bind(context.parent_id)
    .bind(day as i32)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| conflict("history_query_day_detail"))?;
    charge(
        remaining,
        metadata.try_get("source_bytes")?,
        HistoryRules::baseline().maximum_metadata_bytes * 2,
    )?;
    charge(
        remaining,
        metadata.try_get("plan_bytes")?,
        HistoryRules::baseline().maximum_day_output_bytes * 2,
    )?;
    let result = day_result(tx, view, index, remaining).await?;
    let row = sqlx::query(
        "SELECT j.request_payload#>'{frozen_input,days}'->$2 AS source,
                p.content AS plan
         FROM job j
         JOIN job_unit_receipt p
           ON p.job_id=j.id AND p.unit_kind='history_day_plan' AND p.ordinal=$2
         WHERE j.id=$1 AND j.kind='theme_history'",
    )
    .bind(context.parent_id)
    .bind(day as i32)
    .fetch_one(&mut **tx)
    .await?;
    let source: HistoryDaySource = typed(row.try_get("source")?)?;
    let plan: HistoryDayPlan = typed(row.try_get("plan")?)?;
    if source.as_of != index.as_of
        || metadata
            .try_get::<Option<String>, _>("source_hash")?
            .as_deref()
            != Some(index.source_hash.as_str())
        || plan.content_hash != metadata.try_get::<String, _>("plan_hash")?
        || plan.content_hash != index.day_plan_hash
        || plan.episode_run_id != metadata.try_get::<Uuid, _>("episode_run_id")?
        || Some(plan.episode_hash.as_str())
            != metadata
                .try_get::<Option<String>, _>("episode_hash")?
                .as_deref()
        || plan.targets.retirements.len() != index.retirements
    {
        return Err(conflict("history_query_day_detail").into());
    }
    let detail = HistoryDayDetail {
        context: context.clone(),
        source,
        plan,
        result,
    };
    detail.validate()?;
    bounded_encoding(&detail, HISTORY_DETAIL_BYTES)?;
    Ok(detail)
}

impl HistoryQueryRepository for PgStore {
    async fn history_view(&self, request: &HistoryViewRequest) -> Result<HistoryView> {
        request.validate()?;
        let mut tx = read_tx(self).await?;
        let result = view(&mut tx, request).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn history_page(&self, request: &HistoryPageRequest) -> Result<HistoryPage> {
        request.validate()?;
        let mut tx = read_tx(self).await?;
        let view = fixed_view(&mut tx, &request.context).await?;
        let mut remaining = HISTORY_PAGE_BYTES * 2;
        let (total, items) = if request.collection == HistoryCollection::Days {
            let total = view.days.len();
            let start = request
                .after_ordinal(total)?
                .map_or(0, |ordinal| ordinal + 1);
            let lookahead = &view.days[start..total.min(start + request.limit + 1)];
            let items = lookahead
                .iter()
                .take(request.limit)
                .cloned()
                .map(|index| HistoryPageItem::Day { index })
                .collect();
            (total, items)
        } else {
            let day = request
                .day_index
                .ok_or_else(|| conflict("history_day_index"))?;
            let index = selected_day(&view, day)?;
            let result = day_result(&mut tx, &view, index, &mut remaining).await?;
            let references = match request.collection {
                HistoryCollection::States => &result.states,
                HistoryCollection::Outcomes => &result.outcomes,
                HistoryCollection::Days => unreachable!(),
            };
            let total = references.len();
            let start = request
                .after_ordinal(total)?
                .map_or(0, |ordinal| ordinal + 1);
            // The complete bounded day was validated above, including semantic
            // order. Lookahead never substitutes for the exact inventory count.
            let selected = &references[start..total.min(start + request.limit + 1)];
            let mut items = Vec::with_capacity(request.limit.min(total - start));
            for reference in selected.iter().take(request.limit) {
                match request.collection {
                    HistoryCollection::States => {
                        state_reference(
                            &mut tx,
                            &view,
                            index,
                            result.episode.receipt.child_id,
                            reference,
                            &mut remaining,
                        )
                        .await?;
                        items.push(HistoryPageItem::State {
                            reference: Box::new(reference.clone()),
                        });
                    }
                    HistoryCollection::Outcomes => {
                        let windows = super::history_outcome_reads::windows(
                            &mut tx,
                            reference,
                            request.context.as_of,
                            index.as_of,
                            &mut remaining,
                        )
                        .await?;
                        items.push(HistoryPageItem::Outcome {
                            reference: Box::new(reference.clone()),
                            windows,
                        });
                    }
                    HistoryCollection::Days => unreachable!(),
                }
            }
            (total, items)
        };
        let page = HistoryPage::new(request, total, items)?;
        tx.commit().await?;
        Ok(page)
    }

    async fn history_day_detail(
        &self,
        context: &HistoryReadContext,
        day: usize,
    ) -> Result<HistoryDayDetail> {
        context.validate()?;
        if day > context.through_day {
            return Err(conflict("history_day_index").into());
        }
        let mut tx = read_tx(self).await?;
        let view = fixed_view(&mut tx, context).await?;
        let mut remaining = HISTORY_DETAIL_BYTES * 2;
        let detail = day_detail(&mut tx, &view, day, &mut remaining).await?;
        tx.commit().await?;
        Ok(detail)
    }
}
