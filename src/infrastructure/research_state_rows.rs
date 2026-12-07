//! Complete original state records and their physical row bindings, within the caller's snapshot.
use super::{history_runs::typed, research_candidates::charge};
use crate::{
    application::{
        error::Result, research_states::ResearchStateRun, state_inputs::PreparedStateInput,
    },
    domain::{
        policy::content_hash,
        record::Provenance,
        state_inputs::{bounded_encoding, conflict},
        state_request::StateRunRequest,
        state_rules::{StateRules, ThemeState},
        state_tracking::{StateResult, StateStatus},
        time::{Mode, validate_timestamp},
    },
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

pub(super) async fn read_run(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    remaining: &mut usize,
) -> Result<ResearchStateRun> {
    let row = sqlx::query("SELECT r.episode_id,r.mode,r.provenance,r.first_as_of,r.last_as_of,r.policy_hash,r.build_fingerprint,r.rule_version,r.rule_hash,r.input_hash,r.frozen_input_hash,r.prepared_hash,r.content_hash,r.expected_snapshots,i.episode_id AS intent_episode,i.business_hash,i.input_hash AS intent_hash,i.prior_member_run_id,i.previous_run_id,i.previous_as_of,j.manifest_id,j.kind,j.build_fingerprint AS job_build,j.request_hash,octet_length(i.payload::text)::bigint AS request_bytes,octet_length(i.frozen_input::text)::bigint AS input_bytes,octet_length(r.result::text)::bigint AS result_bytes FROM theme_state_run r JOIN theme_state_intent i ON i.job_id=r.id JOIN m1_job j ON j.id=r.id WHERE r.id=$1 AND r.sealed")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("research_state_source_missing"))?;
    let rules = StateRules::registered(&row.try_get::<String, _>("rule_version")?)?;
    for (column, maximum) in [
        ("request_bytes", 65536),
        ("input_bytes", rules.maximum_input_bytes * 2),
        ("result_bytes", rules.maximum_output_bytes * 2),
    ] {
        charge(
            remaining,
            row.try_get::<Option<i64>, _>(column)?
                .ok_or_else(|| conflict("research_state_source_missing"))?,
            maximum,
        )?;
    }
    let bodies = sqlx::query("SELECT i.payload,i.frozen_input,r.result FROM theme_state_run r JOIN theme_state_intent i ON i.job_id=r.id WHERE r.id=$1 AND r.sealed")
        .bind(id).fetch_one(&mut **tx).await?;
    let request: StateRunRequest = typed(bodies.try_get("payload")?)?;
    let input: PreparedStateInput = typed(bodies.try_get("frozen_input")?)?;
    let result: StateResult = typed(bodies.try_get("result")?)?;
    bounded_encoding(&request, 65536)?;
    let frozen_hash = input.content_hash(&request)?;
    result.validate_for(&input.input, &request.rules, input.previous.as_ref())?;
    let mode: Mode = typed(serde_json::Value::String(row.try_get("mode")?))?;
    let provenance: Provenance = typed(serde_json::Value::String(row.try_get("provenance")?))?;
    let first = &input.input.days[0];
    let last = input.input.days.last().expect("validated nonempty");
    if request.rules != rules
        || input.input.episode_id != row.try_get::<String, _>("episode_id")?
        || input.input.episode_id != row.try_get::<String, _>("intent_episode")?
        || input.input.mode != mode
        || input.input.provenance != provenance
        || first.as_of != row.try_get::<DateTime<Utc>, _>("first_as_of")?
        || last.as_of != row.try_get::<DateTime<Utc>, _>("last_as_of")?
        || input.input.policy_hash != row.try_get::<String, _>("policy_hash")?
        || input.build_fingerprint != row.try_get::<String, _>("build_fingerprint")?
        || input.rule_hash != row.try_get::<String, _>("rule_hash")?
        || result.input_hash != row.try_get::<String, _>("input_hash")?
        || frozen_hash != row.try_get::<String, _>("frozen_input_hash")?
        || frozen_hash != row.try_get::<String, _>("intent_hash")?
        || result.content_hash != row.try_get::<String, _>("prepared_hash")?
        || result.content_hash != row.try_get::<String, _>("content_hash")?
        || result.snapshots.len() != row.try_get::<i32, _>("expected_snapshots")? as usize
        || input.business_hash != row.try_get::<String, _>("business_hash")?
        || input.input_manifest_id != row.try_get::<Uuid, _>("manifest_id")?
        || row.try_get::<String, _>("kind")? != "theme_states"
        || row.try_get::<String, _>("job_build")? != input.build_fingerprint
        || row.try_get::<String, _>("request_hash")?
            != content_hash(&(&input.business_hash, &request.retry))?
        || request.prior_member_run_id != row.try_get::<Option<Uuid>, _>("prior_member_run_id")?
        || request.previous.as_ref().map(|p| p.run_id)
            != row.try_get::<Option<Uuid>, _>("previous_run_id")?
        || request.previous.as_ref().map(|p| p.snapshot_as_of)
            != row.try_get::<Option<DateTime<Utc>>, _>("previous_as_of")?
    {
        return Err(conflict("research_state_source_binding").into());
    }
    let sources = sqlx::query("SELECT s.ordinal,s.episode_run_id,s.report_id,s.member_run_id,s.as_of,s.episode_hash,s.report_hash,s.member_hash,e.sealed AS episode_sealed,e.content_hash AS actual_episode_hash,e.as_of AS episode_as_of,e.policy_hash,e.build_fingerprint,p.sealed AS report_sealed,p.content_hash AS actual_report_hash,p.as_of AS report_as_of,p.input_manifest_id,m.sealed AS member_sealed,m.content_hash AS actual_member_hash,m.as_of AS member_as_of FROM theme_state_source s LEFT JOIN episode_run e ON e.id=s.episode_run_id LEFT JOIN candidate_report p ON p.id=s.report_id LEFT JOIN theme_member_run m ON m.id=s.member_run_id WHERE s.job_id=$1 ORDER BY s.ordinal LIMIT 22")
        .bind(id).fetch_all(&mut **tx).await?;
    if sources.len() != input.input.days.len() {
        return Err(conflict("research_state_source_rows").into());
    }
    for (i, (row, day)) in sources.iter().zip(&input.input.days).enumerate() {
        if row.try_get::<i32, _>("ordinal")? != i as i32
            || row.try_get::<Uuid, _>("episode_run_id")? != day.episode_run_id
            || row.try_get::<Uuid, _>("report_id")? != day.report_id
            || row.try_get::<Option<Uuid>, _>("member_run_id")? != request.sources[i].member_run_id
            || row.try_get::<DateTime<Utc>, _>("as_of")? != day.as_of
            || row.try_get::<String, _>("episode_hash")? != day.episode_run_hash
            || row.try_get::<String, _>("report_hash")? != day.report_hash
            || row.try_get::<Option<String>, _>("member_hash")? != day.confirmation_source_hash
            || row.try_get::<Option<bool>, _>("episode_sealed")? != Some(true)
            || row.try_get::<Option<bool>, _>("report_sealed")? != Some(true)
            || row
                .try_get::<Option<String>, _>("actual_episode_hash")?
                .as_ref()
                != Some(&day.episode_run_hash)
            || row
                .try_get::<Option<String>, _>("actual_report_hash")?
                .as_ref()
                != Some(&day.report_hash)
            || row.try_get::<Option<DateTime<Utc>>, _>("episode_as_of")? != Some(day.as_of)
            || row.try_get::<Option<DateTime<Utc>>, _>("report_as_of")? != Some(day.as_of)
            || row.try_get::<Option<String>, _>("policy_hash")?.as_ref()
                != Some(&input.input.policy_hash)
            || row
                .try_get::<Option<String>, _>("build_fingerprint")?
                .as_ref()
                != Some(&input.build_fingerprint)
            || (i + 1 == sources.len()
                && row.try_get::<Option<Uuid>, _>("input_manifest_id")?
                    != Some(input.input_manifest_id))
            || (request.sources[i].member_run_id.is_some()
                && (row.try_get::<Option<bool>, _>("member_sealed")? != Some(true)
                    || row.try_get::<Option<String>, _>("actual_member_hash")?
                        != day.confirmation_source_hash
                    || row.try_get::<Option<DateTime<Utc>>, _>("member_as_of")? != Some(day.as_of)))
        {
            return Err(conflict("research_state_source_rows").into());
        }
    }
    let snapshots = sqlx::query("SELECT s.ordinal,s.as_of,s.source_episode_run_id,s.episode_id,s.state,s.state_status,s.changed_at,s.content_hash,s.content IS NOT DISTINCT FROM (r.result->'snapshots'->s.ordinal) AS matches_result FROM theme_state_snapshot s JOIN theme_state_run r ON r.id=s.run_id WHERE s.run_id=$1 ORDER BY s.ordinal LIMIT 22")
        .bind(id).fetch_all(&mut **tx).await?;
    if snapshots.len() != result.snapshots.len() {
        return Err(conflict("research_state_snapshot_rows").into());
    }
    for (i, (row, snapshot)) in snapshots.iter().zip(&result.snapshots).enumerate() {
        validate_timestamp(snapshot.changed_at, "research_state_changed_at")?;
        let state: ThemeState = typed(serde_json::Value::String(row.try_get("state")?))?;
        let status: StateStatus = typed(serde_json::Value::String(row.try_get("state_status")?))?;
        if row.try_get::<i32, _>("ordinal")? != i as i32
            || row.try_get::<DateTime<Utc>, _>("as_of")? != snapshot.frame.as_of
            || row.try_get::<Uuid, _>("source_episode_run_id")?
                != input.input.days[i].episode_run_id
            || row.try_get::<String, _>("episode_id")? != snapshot.episode_id
            || row.try_get::<String, _>("content_hash")? != snapshot.content_hash
            || row.try_get::<DateTime<Utc>, _>("changed_at")? != snapshot.changed_at
            || state != snapshot.state
            || status != snapshot.state_status
            || !row.try_get::<bool, _>("matches_result")?
        {
            return Err(conflict("research_state_snapshot_rows").into());
        }
    }
    // Explicitly bind the optional prior member header. Independent source/role proof is separate.
    if let Some(prior) = request.prior_member_run_id {
        let member =
            sqlx::query("SELECT sealed,content_hash,as_of FROM theme_member_run WHERE id=$1")
                .bind(prior)
                .fetch_optional(&mut **tx)
                .await?
                .ok_or_else(|| conflict("research_state_prior_members"))?;
        if !member.try_get::<bool, _>("sealed")?
            || member.try_get::<Option<String>, _>("content_hash")? != input.input.prior_member_hash
            || Some(member.try_get::<DateTime<Utc>, _>("as_of")?) != input.input.prior_member_as_of
        {
            return Err(conflict("research_state_prior_members").into());
        }
    }
    // Keep the original build in input; current executable identity cannot rewrite this record.
    Ok(ResearchStateRun {
        id,
        request,
        input,
        frozen_input_hash: frozen_hash,
        result,
    })
}
