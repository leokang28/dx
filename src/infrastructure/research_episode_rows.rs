//! Complete immutable episode step roots, independent of a history-day DTO.
use super::{
    history_runs::typed,
    research_candidates::{charge, conflict},
};
use crate::{
    application::{error::Result, history_inputs::HistoryDaySource},
    domain::{
        episode_contract::EpisodeRules, episode_tracking::EpisodeStep, policy::content_hash,
        state_inputs::bounded_encoding, time::Mode,
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

pub(super) struct EpisodeStepSource<'a> {
    pub evidence_run_id: Uuid,
    pub evidence_hash: &'a str,
    pub policy_hash: &'a str,
    pub input_manifest_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub session_date: NaiveDate,
    pub mode: Mode,
    pub projected_observations: usize,
}
impl<'a> From<&'a HistoryDaySource> for EpisodeStepSource<'a> {
    fn from(s: &'a HistoryDaySource) -> Self {
        Self {
            evidence_run_id: s.evidence_run_id,
            evidence_hash: &s.evidence_hash,
            policy_hash: &s.policy_hash,
            input_manifest_id: s.input_manifest_id,
            as_of: s.as_of,
            session_date: s.session_date,
            mode: s.mode,
            projected_observations: s.projected_observations,
        }
    }
}
pub(super) async fn episode_step(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    source: &EpisodeStepSource<'_>,
    expected_hash: &str,
    build: &str,
    remaining: &mut usize,
) -> Result<EpisodeStep> {
    let rules = EpisodeRules::baseline();
    let row = sqlx::query("SELECT octet_length(step::text)::bigint AS bytes,sealed,content_hash,expected_snapshots,(SELECT count(*) FROM episode_snapshot WHERE run_id=e.id) AS actual_snapshots FROM episode_run e WHERE id=$1")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("research_episode_source"))?;
    if !row.try_get::<bool, _>("sealed")?
        || row.try_get::<Option<String>, _>("content_hash")?.as_deref() != Some(expected_hash)
        || usize::try_from(row.try_get::<i32, _>("expected_snapshots")?).ok()
            != Some(source.projected_observations)
        || usize::try_from(row.try_get::<i64, _>("actual_snapshots")?).ok()
            != Some(source.projected_observations)
        || source.projected_observations > rules.max_observations
    {
        return Err(conflict("research_episode_inventory"));
    }
    charge(
        remaining,
        row.try_get::<Option<i64>, _>("bytes")?
            .ok_or_else(|| conflict("research_episode_source"))?,
        rules.max_output_bytes * 2,
    )?;
    let step: EpisodeStep = typed(
        sqlx::query_scalar("SELECT step FROM episode_run WHERE id=$1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?,
    )?;
    bounded_encoding(&step, rules.max_output_bytes)?;
    if step.content_hash != expected_hash
        || step.fingerprint()? != expected_hash
        || step.context.build_fingerprint != build
        || step.context.source_run_id != source.evidence_run_id
        || step.context.source_hash != source.evidence_hash
        || step.context.policy_hash != source.policy_hash
        || step.context.input_manifest_id != source.input_manifest_id
        || step.context.as_of != source.as_of
        || step.context.session_date != source.session_date
        || step.context.mode != source.mode
        || step.snapshots.len() != source.projected_observations
    {
        return Err(conflict("research_episode_source"));
    }
    // Compare actual snapshot rows with the frozen step, including the denormalized
    // identities used by later readers. Extra or missing rows fail independently.
    charge(
        remaining,
        (source.projected_observations * 192) as i64,
        rules.max_observations * 192,
    )?;
    let rows = sqlx::query("SELECT x.value->>'snapshot_id' AS snapshot_id,s.content_hash,s.theme_id,s.content IS NOT DISTINCT FROM x.value AND s.episode_id=x.value->>'episode_id' AND s.source_run_id=e.source_run_id AND to_jsonb(s.members)=x.value#>'{observation,members}' AND s.origin=x.value#>'{observation,origin}' AS matches_step FROM episode_run e CROSS JOIN LATERAL jsonb_array_elements(e.step->'snapshots') x(value) LEFT JOIN episode_snapshot s ON s.run_id=e.id AND s.snapshot_id=x.value->>'snapshot_id' WHERE e.id=$1 LIMIT 21025")
        .bind(id).fetch_all(&mut **tx).await?;
    if rows.len() != step.snapshots.len() {
        return Err(conflict("research_episode_inventory"));
    }
    let expected: BTreeMap<_, _> = step
        .snapshots
        .iter()
        .map(|s| (s.snapshot_id.as_str(), s))
        .collect();
    for row in rows {
        let key: String = row.try_get("snapshot_id")?;
        let snapshot = expected
            .get(key.as_str())
            .ok_or_else(|| conflict("research_episode_inventory"))?;
        if row.try_get::<Option<String>, _>("content_hash")?.as_deref()
            != Some(content_hash(snapshot)?.as_str())
        {
            return Err(conflict("research_snapshot_hash"));
        }
        if row.try_get::<Option<bool>, _>("matches_step")? != Some(true)
            || row.try_get::<Option<String>, _>("theme_id")?.as_deref()
                != Some(snapshot.observation.theme_id()?.as_str())
        {
            return Err(conflict("research_snapshot_body"));
        }
    }
    Ok(step)
}
