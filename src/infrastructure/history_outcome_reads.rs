//! Read verified immutable window projections. The original full outcome body
//! remains available through the outcome detail endpoint; no later version is selected.
use super::history_runs::typed;
use crate::{
    application::{
        error::{AppError, Result},
        history_inputs::{capacity, conflict},
        history_runs::HistoryChildReference,
    },
    domain::{
        episode_contract::digest,
        outcome_access::{OutcomeTarget, OutcomeWindowRead, window_eligibility},
        outcome_clock::outcome_clocks,
        outcome_plan::OutcomePlan,
        outcome_returns::OutcomeWindowReturns,
        outcome_rules::OutcomeRules,
        policy::content_hash,
        state_inputs::bounded_encoding,
        time::validate_timestamp,
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};

fn charge(bytes: i64, maximum: usize, remaining: &mut usize) -> Result<()> {
    let bytes = usize::try_from(bytes).map_err(|_| capacity("history_outcome_read_bytes"))?;
    if bytes > maximum || bytes > *remaining {
        return Err(capacity("history_outcome_read_bytes").into());
    }
    *remaining -= bytes;
    Ok(())
}

pub(crate) async fn windows(
    tx: &mut Transaction<'_, Postgres>,
    reference: &HistoryChildReference,
    as_of: DateTime<Utc>,
    evaluation_as_of: DateTime<Utc>,
    remaining: &mut usize,
) -> Result<Vec<OutcomeWindowRead>> {
    reference.receipt.validate("theme_outcomes")?;
    validate_timestamp(as_of, "history_outcome_as_of")?;
    validate_timestamp(evaluation_as_of, "history_outcome_evaluation")?;
    let rules = OutcomeRules::baseline();
    let row=sqlx::query("SELECT r.episode_id,r.plan_hash,r.source_as_of,r.evaluation_as_of,r.visible_from,r.correction_floor,r.previous_run_id,r.revision_kind,r.mode,r.provenance,r.rule_version,r.rule_hash,r.build_fingerprint,r.input_hash,r.frozen_input_hash,r.prepared_hash,r.content_hash,r.expected_windows,p.episode_run_id,p.trigger_as_of,octet_length(p.content::text)::bigint AS plan_bytes FROM theme_outcome_run r JOIN theme_outcome_plan p ON p.plan_hash=r.plan_hash WHERE r.id=$1 AND r.sealed")
        .bind(reference.receipt.child_id).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    let result_hash: String = row.try_get("content_hash")?;
    let plan_hash: String = row.try_get("plan_hash")?;
    let kind: String = row.try_get("revision_kind")?;
    let previous: Option<uuid::Uuid> = row.try_get("previous_run_id")?;
    let visible: DateTime<Utc> = row.try_get("visible_from")?;
    if reference.episode_id.as_deref() != Some(row.try_get::<&str, _>("episode_id")?)
        || reference.receipt.result_hash != result_hash
        || reference.receipt.plan_hash.as_ref() != Some(&plan_hash)
        || row.try_get::<DateTime<Utc>, _>("evaluation_as_of")? != evaluation_as_of
        || row.try_get::<DateTime<Utc>, _>("source_as_of")? != evaluation_as_of
        || visible != evaluation_as_of
        || visible > as_of
        || row
            .try_get::<Option<DateTime<Utc>>, _>("correction_floor")?
            .is_some()
        || !matches!(kind.as_str(), "initial" | "completion")
        || (kind == "initial") != previous.is_none()
        || row.try_get::<&str, _>("mode")? != "exploratory"
        || row.try_get::<&str, _>("provenance")? != "source"
        || row.try_get::<String, _>("rule_version")? != rules.version
        || row.try_get::<String, _>("rule_hash")? != rules.content_hash()?
        || row.try_get::<i32, _>("expected_windows")? != 4
        || row.try_get::<String, _>("prepared_hash")? != result_hash
    {
        return Err(conflict("history_outcome_reference").into());
    }
    for key in [
        "build_fingerprint",
        "input_hash",
        "frozen_input_hash",
        "content_hash",
        "plan_hash",
    ] {
        if !digest(row.try_get::<&str, _>(key)?) {
            return Err(conflict("history_outcome_reference").into());
        }
    }
    charge(
        row.try_get("plan_bytes")?,
        rules.maximum_input_bytes.saturating_mul(2),
        remaining,
    )?;
    let plan: OutcomePlan = typed(
        sqlx::query_scalar("SELECT content FROM theme_outcome_plan WHERE plan_hash=$1")
            .bind(&plan_hash)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    bounded_encoding(&plan, rules.maximum_input_bytes)?;
    plan.validate(&rules)?;
    if plan.content_hash != plan_hash
        || plan.candidate.episode_id != row.try_get::<String, _>("episode_id")?
        || plan.candidate.episode_run_id != row.try_get::<uuid::Uuid, _>("episode_run_id")?
        || plan.candidate.trigger_at != row.try_get::<DateTime<Utc>, _>("trigger_as_of")?
        || plan.candidate.trigger_at > evaluation_as_of
    {
        return Err(conflict("history_outcome_plan").into());
    }
    let clocks = outcome_clocks(&plan, &rules, evaluation_as_of)?;
    let metadata=sqlx::query("SELECT w.ordinal,w.horizon,w.content_hash,octet_length(w.content::text)::bigint AS bytes,w.content IS NOT DISTINCT FROM (r.result#>'{returns,windows}'->w.ordinal) AS matches_result FROM theme_outcome_window w JOIN theme_outcome_run r ON r.id=w.run_id WHERE w.run_id=$1 AND r.sealed ORDER BY w.ordinal LIMIT 5")
        .bind(reference.receipt.child_id).fetch_all(&mut **tx).await?;
    if metadata.len() != 4 {
        return Err(conflict("history_outcome_window_inventory").into());
    }
    for (ordinal, record) in metadata.iter().enumerate() {
        if record.try_get::<i32, _>("ordinal")? as usize != ordinal
            || !record.try_get::<bool, _>("matches_result")?
            || record.try_get::<i32, _>("horizon")? as usize != rules.horizons[ordinal]
            || !digest(record.try_get::<&str, _>("content_hash")?)
        {
            return Err(conflict("history_outcome_window_inventory").into());
        }
        charge(record.try_get("bytes")?, 32 * 1024 * 1024, remaining)?;
    }
    let rows=sqlx::query("SELECT ordinal,content,content_hash FROM theme_outcome_window WHERE run_id=$1 ORDER BY ordinal LIMIT 5")
        .bind(reference.receipt.child_id).fetch_all(&mut **tx).await?;
    if rows.len() != 4 {
        return Err(conflict("history_outcome_window_inventory").into());
    }
    let mut result = Vec::with_capacity(4);
    for (ordinal, record) in rows.into_iter().enumerate() {
        let window: OutcomeWindowReturns = typed(record.try_get("content")?)?;
        if record.try_get::<i32, _>("ordinal")? as usize != ordinal
            || record.try_get::<String, _>("content_hash")?
                != metadata[ordinal].try_get::<String, _>("content_hash")?
            || content_hash(&window)? != record.try_get::<String, _>("content_hash")?
            || window.clock != clocks[ordinal]
        {
            return Err(conflict("history_outcome_window_hash").into());
        }
        for target in OutcomeTarget::ALL {
            let denominator = if target == OutcomeTarget::BenchmarkReturn {
                1
            } else {
                usize::try_from(plan.total_weight_units)
                    .map_err(|_| conflict("history_outcome_denominator"))?
            };
            if target.measure(&window).denominator != denominator {
                return Err(conflict("history_outcome_denominator").into());
            }
        }
        let eligibility = window_eligibility(&window, as_of)?;
        result.push(OutcomeWindowRead {
            result_hash: result_hash.clone(),
            plan_hash: plan_hash.clone(),
            query_as_of: as_of,
            window,
            eligibility,
        });
    }
    Ok(result)
}
