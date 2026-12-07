//! Bounded optional membership and state evidence for one frozen outcome plan.
use super::state_sources::{SourceBudget, SourceDay, conflict, decode, membership, report_source};
use crate::{
    application::error::{AppError, Result},
    domain::{
        error::DomainError,
        market_rules::CalendarSnapshot,
        member_result::{MemberCounts, MemberRun},
        member_rules::MemberRules,
        member_window::residual_contract,
        outcome_context::OutcomeFutureState,
        policy::content_hash,
        record::Provenance,
        state_inputs::StateMember,
        state_projection::{merge_calendars, project_confirmed},
        state_rules::{StateRules, ThemeState},
        state_tracking::{StateSnapshot, StateStatus},
        theme_evidence::ThemeOrigin,
        time::{Mode, validate_timestamp},
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

#[derive(Clone, Copy, Debug)]
pub(super) struct MemberSelection {
    pub id: Uuid,
    /// The outcome trigger for core evidence, or the selected dynamic as_of.
    pub as_of: DateTime<Utc>,
    pub current: bool,
}

/// Return the complete active confirmation pool. The caller takes the core
/// intersection without changing the outcome plan's frozen candidate members.
pub(super) async fn confirmed(
    tx: &mut Transaction<'_, Postgres>,
    selection: MemberSelection,
    source: &SourceDay,
    origin: &ThemeOrigin,
    calendar: &CalendarSnapshot,
    budget: &mut SourceBudget,
) -> Result<(MemberRun, Vec<StateMember>)> {
    validate_timestamp(selection.as_of, "outcome_member_as_of")?;
    if selection.id.is_nil() {
        return Err(conflict("outcome_member_identity"));
    }
    let (run, rows) = membership(tx, selection.id, budget).await?;
    if run.frozen_context.origin != *origin
        || run.context.mode != source.context.mode
        || run.rule_hash != MemberRules::baseline().content_hash()?
        || run.frozen_context.window.return_policy_hash
            != content_hash(&source.report_request.return_policy)?
        || run.frozen_context.window.residual_contract_hash
            != residual_contract(&source.report_request.market_rules)?
        || run
            .summary
            .as_ref()
            .is_none_or(|summary| summary.counts != MemberCounts::from_rows(&rows))
    {
        return Err(conflict("outcome_member_source"));
    }
    // Same-time confirmation is admissible for a post-close outcome trigger.
    // Unlike a prior state pool, this contract does not require strict '<'.
    if run.context.as_of > selection.as_of {
        return Err(conflict("outcome_future_members"));
    }
    if selection.current
        && (run.context.as_of != source.context.as_of
            || run.evaluation_report_id != source.report.id
            || run.frozen_context.evaluation_report_hash != source.report.content_hash)
    {
        return Err(conflict("outcome_current_members"));
    }
    let (member_report, member_request) =
        report_source(tx, run.evaluation_report_id, budget).await?;
    if member_report.as_of != run.context.as_of
        || member_report.content_hash != run.frozen_context.evaluation_report_hash
        || member_report.mode != run.context.mode
    {
        return Err(conflict("outcome_member_report"));
    }
    let calendar = merge_calendars(&[
        calendar,
        &source.report_request.calendar,
        &member_request.calendar,
    ])?;
    let (members, exclusions) =
        project_confirmed(&rows, run.context.as_of, selection.as_of, &calendar)?;
    if exclusions.iter().any(|e| {
        e.reasons
            .iter()
            .any(|r| r == "confirmation_calendar_incomplete")
    }) {
        return Err(DomainError::new(
            "capability_missing",
            "outcome_confirmation_calendar",
            "historical confirmation calendar is incomplete",
        )
        .into());
    }
    Ok((run, members))
}

fn capacity() -> AppError {
    DomainError::new(
        "capacity_exceeded",
        "outcome_state_source",
        "selected state snapshot or original pool exceeds the source budget",
    )
    .into()
}

/// Read exactly one sealed state snapshot and its original frozen pool. The
/// outer outcome context validation binds episode, mode, policy and visibility.
pub(super) async fn future_state(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    as_of: DateTime<Utc>,
    source_episode_run_id: Uuid,
    budget: &mut SourceBudget,
) -> Result<OutcomeFutureState> {
    validate_timestamp(as_of, "outcome_state_as_of")?;
    if id.is_nil() || source_episode_run_id.is_nil() {
        return Err(conflict("outcome_state_identity"));
    }
    let sizes = sqlx::query(
        "SELECT octet_length(s.content::text)::bigint AS snapshot_bytes,
                octet_length((j.request_payload#>'{frozen_input,input,pool}')::text)::bigint AS pool_bytes,
                CASE WHEN jsonb_typeof(j.request_payload#>'{frozen_input,input,pool}')='array'
                     THEN jsonb_array_length(j.request_payload#>'{frozen_input,input,pool}') END AS pool_count
         FROM theme_state_snapshot s
         JOIN theme_state_run r ON r.id=s.run_id
         JOIN job j ON j.id=r.id
         WHERE s.run_id=$1 AND s.as_of=$2 AND s.source_episode_run_id=$3 AND r.sealed",
    )
    .bind(id)
    .bind(as_of)
    .bind(source_episode_run_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound)?;
    let rules = StateRules::baseline();
    let pool_count = sizes
        .try_get::<Option<i32>, _>("pool_count")?
        .and_then(|count| usize::try_from(count).ok())
        .ok_or_else(|| conflict("outcome_state_pool"))?;
    if pool_count > rules.maximum_members {
        return Err(capacity());
    }
    let pool_bytes = sizes
        .try_get::<Option<i64>, _>("pool_bytes")?
        .ok_or_else(|| conflict("outcome_state_pool"))?;
    for (bytes, maximum) in [
        (
            sizes.try_get::<i64, _>("snapshot_bytes")?,
            2 * rules.maximum_output_bytes,
        ),
        (pool_bytes, 2 * rules.maximum_input_bytes),
    ] {
        if usize::try_from(bytes).map_err(|_| capacity())? > maximum {
            return Err(capacity());
        }
        budget.charge(bytes)?;
    }
    let row = sqlx::query(
        "SELECT s.content,s.content_hash,s.as_of,s.source_episode_run_id,
                s.episode_id,s.state,s.state_status,s.changed_at,
                r.episode_id AS run_episode_id,r.mode,r.provenance,r.policy_hash,r.rule_hash,r.rule_version,
                r.frozen_input_hash,j.request_payload->>'input_hash' AS intent_input_hash,
                j.request_payload#>'{frozen_input,input,pool}' AS pool
         FROM theme_state_snapshot s
         JOIN theme_state_run r ON r.id=s.run_id
         JOIN job j ON j.id=r.id
         WHERE s.run_id=$1 AND s.as_of=$2 AND s.source_episode_run_id=$3 AND r.sealed",
    )
    .bind(id)
    .bind(as_of)
    .bind(source_episode_run_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound)?;
    let snapshot: StateSnapshot = decode(row.try_get("content")?)?;
    let rules = StateRules::registered(&row.try_get::<String, _>("rule_version")?)?;
    snapshot.validate(&rules)?;
    let state: ThemeState = decode(serde_json::Value::String(row.try_get("state")?))?;
    let status: StateStatus = decode(serde_json::Value::String(row.try_get("state_status")?))?;
    let mode: Mode = decode(serde_json::Value::String(row.try_get("mode")?))?;
    let provenance: Provenance = decode(serde_json::Value::String(row.try_get("provenance")?))?;
    // source_hash binds the per-day prefix tuple, not the whole-run StateInputs
    // object. The sealed snapshot hash and immutable intent FK bind this pool.
    if snapshot.content_hash != row.try_get::<String, _>("content_hash")?
        || snapshot.episode_id != row.try_get::<String, _>("episode_id")?
        || snapshot.episode_id != row.try_get::<String, _>("run_episode_id")?
        || snapshot.policy_hash != row.try_get::<String, _>("policy_hash")?
        || snapshot.rule_hash != row.try_get::<String, _>("rule_hash")?
        || snapshot.state != state
        || snapshot.state_status != status
        || snapshot.mode != mode
        || snapshot.provenance != provenance
        || snapshot.changed_at != row.try_get::<DateTime<Utc>, _>("changed_at")?
        || snapshot.frame.as_of != as_of
        || snapshot.frame.as_of != row.try_get::<DateTime<Utc>, _>("as_of")?
        || source_episode_run_id != row.try_get::<Uuid, _>("source_episode_run_id")?
        || row.try_get::<String, _>("frozen_input_hash")?
            != row.try_get::<String, _>("intent_input_hash")?
    {
        return Err(conflict("outcome_state_snapshot"));
    }
    let members: Vec<StateMember> = decode(row.try_get("pool")?)?;
    if members.len() != pool_count
        || members.len() != snapshot.frame.diffusion.frozen_denominator
        || members
            .windows(2)
            .any(|pair| pair[0].security_id >= pair[1].security_id)
    {
        return Err(conflict("outcome_state_pool"));
    }
    let pool = members
        .into_iter()
        .map(|member| member.security_id)
        .collect::<Vec<_>>();
    Ok(OutcomeFutureState {
        state_run_id: id,
        pool_hash: content_hash(&pool)?,
        pool,
        snapshot,
    })
}
