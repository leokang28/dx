//! Bounded traversal of physical episode_relation edges in the caller's read snapshot.
use super::{history_runs::typed, research_candidates::charge};
use crate::{
    application::{
        error::{AppError, Result},
        research_lineage::{
            ResearchLineageInventory, ResearchLineageSource, ResearchSnapshotReference,
        },
    },
    domain::{
        episode_contract::{EpisodeRules, EpisodeSnapshot, digest},
        error::DomainError,
        policy::content_hash,
        research_candidates::ResearchCandidateDay,
        research_rules::ResearchRules,
        state_inputs::bounded_encoding,
    },
};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

fn conflict(field: &str) -> AppError {
    DomainError::new(
        "context_conflict",
        field,
        "physical research lineage source differs",
    )
    .into()
}
fn capacity(field: &str) -> AppError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete research lineage exceeds registered capacity",
    )
    .into()
}

// Sizes are proven before body transfer. Each page is at most 128 one-MiB snapshots.
async fn snapshots(
    tx: &mut Transaction<'_, Postgres>,
    keys: &[ResearchSnapshotReference],
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<Vec<(ResearchLineageSource, EpisodeSnapshot)>> {
    let runs: Vec<_> = keys.iter().map(|k| k.run_id).collect();
    let ids: Vec<_> = keys.iter().map(|k| k.snapshot_id.as_str()).collect();
    let metadata = sqlx::query(
        r#"
        SELECT k.ordinal,s.run_id,s.snapshot_id,s.content_hash,e.content_hash AS run_hash,
               octet_length(s.content::text)::bigint AS bytes,
               e.sealed AND e.content_hash=e.prepared_hash AND t.sealed
               AND s.episode_id=s.content->>'episode_id'
               AND s.snapshot_id=s.content->>'snapshot_id'
               AND s.source_run_id=e.source_run_id
               AND to_jsonb(s.members)=s.content#>'{observation,members}'
               AND s.origin=s.content#>'{observation,origin}'
               AND s.content->>'rule_hash'=e.rule_hash
               AND e.rule_hash=$3
               AND s.content->'context'=jsonb_build_object(
                   'chain_id',e.chain_id,'previous_run_hash',p.content_hash,
                   'source_run_id',e.source_run_id,'source_hash',t.content_hash,
                   'input_manifest_id',e.input_manifest_id,'as_of',s.content#>'{context,as_of}',
                   'mode',t.mode,'session_date',e.session_date,'sequence',e.sequence,
                   'policy_hash',e.policy_hash,'build_fingerprint',e.build_fingerprint)
               AND (s.content#>>'{context,as_of}')::timestamptz=e.as_of
               AND e.as_of=t.as_of AND e.input_manifest_id=t.input_manifest_id
               AND (e.previous_run_id IS NULL OR p.sealed)
               AS matches_source,
               s.theme_id
        FROM unnest($1::uuid[],$2::text[]) WITH ORDINALITY k(run_id,snapshot_id,ordinal)
        JOIN episode_snapshot s USING(run_id,snapshot_id)
        JOIN episode_run e ON e.id=s.run_id
        JOIN theme_evidence_run t ON t.id=e.source_run_id
        LEFT JOIN episode_run p ON p.id=e.previous_run_id
        ORDER BY k.ordinal
    "#,
    )
    .bind(&runs)
    .bind(&ids)
    .bind(EpisodeRules::baseline().content_hash()?)
    .fetch_all(&mut **tx)
    .await?;
    if metadata.len() != keys.len() {
        return Err(conflict("research_lineage_missing_snapshot"));
    }
    for (key, row) in keys.iter().zip(&metadata) {
        if row.try_get::<Uuid, _>("run_id")? != key.run_id
            || row.try_get::<String, _>("snapshot_id")? != key.snapshot_id
            || row.try_get::<Option<bool>, _>("matches_source")? != Some(true)
            || !row
                .try_get::<Option<String>, _>("run_hash")?
                .as_ref()
                .is_some_and(|h| digest(h))
        {
            return Err(conflict("research_lineage_source_context"));
        }
        charge(
            remaining,
            row.try_get("bytes")?,
            rules.maximum_sample_bytes * 2,
        )?;
    }
    let rows=sqlx::query("SELECT s.run_id,s.snapshot_id,s.content FROM unnest($1::uuid[],$2::text[]) WITH ORDINALITY k(run_id,snapshot_id,ordinal) JOIN episode_snapshot s USING(run_id,snapshot_id) ORDER BY k.ordinal")
        .bind(&runs).bind(&ids).fetch_all(&mut **tx).await?;
    if rows.len() != keys.len() {
        return Err(conflict("research_lineage_missing_snapshot"));
    }
    let mut result = Vec::with_capacity(keys.len());
    for ((key, row), meta) in keys.iter().zip(rows).zip(metadata) {
        let snapshot: EpisodeSnapshot = typed(row.try_get("content")?)?;
        bounded_encoding(&snapshot, rules.maximum_sample_bytes)?;
        snapshot.validate(&EpisodeRules::baseline())?;
        let hash = content_hash(&snapshot)?;
        if snapshot.snapshot_id != key.snapshot_id
            || row.try_get::<Uuid, _>("run_id")? != key.run_id
            || row.try_get::<String, _>("snapshot_id")? != key.snapshot_id
            || hash != meta.try_get::<String, _>("content_hash")?
            || snapshot.observation.theme_id()? != meta.try_get::<String, _>("theme_id")?
        {
            return Err(conflict("research_lineage_snapshot_hash"));
        }
        result.push((
            ResearchLineageSource {
                reference: key.clone(),
                run_hash: meta.try_get("run_hash")?,
                snapshot_hash: hash,
                parents: vec![],
            },
            snapshot,
        ));
    }
    Ok(result)
}

async fn parents(
    tx: &mut Transaction<'_, Postgres>,
    nodes: &mut [(ResearchLineageSource, EpisodeSnapshot)],
    rules: &ResearchRules,
    remaining: &mut usize,
    parent_count: &mut usize,
) -> Result<()> {
    let expected = nodes.iter().try_fold(*parent_count, |n, (_, s)| {
        n.checked_add(s.parents.len())
            .ok_or_else(|| capacity("research_lineage_references"))
    })?;
    if expected > rules.maximum_lineage_parent_references {
        return Err(capacity("research_lineage_references"));
    }
    let runs: Vec<_> = nodes.iter().map(|(s, _)| s.reference.run_id).collect();
    let ids: Vec<_> = nodes
        .iter()
        .map(|(s, _)| s.reference.snapshot_id.clone())
        .collect();
    let mut cursor = (0_i64, Uuid::nil(), String::new());
    let mut seen = vec![BTreeSet::new(); nodes.len()];
    let parent_positions: Vec<BTreeMap<String, usize>> = nodes
        .iter()
        .map(|(_, snapshot)| {
            snapshot
                .parents
                .iter()
                .enumerate()
                .map(|(i, parent)| (parent.snapshot_id.clone(), i))
                .collect()
        })
        .collect();
    loop {
        // Evidence is already part of the verified child snapshot. Compare the SQL
        // body to that exact parent entry, without transferring a second full copy.
        let rows = sqlx::query(
            r#"
            SELECT k.ordinal,r.parent_run_id,r.parent_snapshot_id,r.content_hash,r.transition,
                   EXISTS(SELECT 1 FROM jsonb_array_elements(s.content->'parents') x(value)
                          WHERE x.value->>'snapshot_id'=r.parent_snapshot_id
                            AND x.value->'evidence'=r.evidence) AS matches_evidence
            FROM unnest($1::uuid[],$2::text[]) WITH ORDINALITY k(run_id,snapshot_id,ordinal)
            JOIN episode_relation r ON r.run_id=k.run_id AND r.child_snapshot_id=k.snapshot_id
            JOIN episode_snapshot s ON s.run_id=k.run_id AND s.snapshot_id=k.snapshot_id
            WHERE (k.ordinal,r.parent_run_id,r.parent_snapshot_id)>($3,$4,$5)
            ORDER BY k.ordinal,r.parent_run_id,r.parent_snapshot_id LIMIT 128
        "#,
        )
        .bind(&runs)
        .bind(&ids)
        .bind(cursor.0)
        .bind(cursor.1)
        .bind(&cursor.2)
        .fetch_all(&mut **tx)
        .await?;
        if rows.is_empty() {
            break;
        }
        charge(remaining, (rows.len() * 256) as i64, 128 * 256)?;
        for row in rows {
            let ordinal: i64 = row.try_get("ordinal")?;
            let index =
                usize::try_from(ordinal - 1).map_err(|_| conflict("research_lineage_parent"))?;
            let (source, snapshot) = nodes
                .get_mut(index)
                .ok_or_else(|| conflict("research_lineage_parent"))?;
            let id: String = row.try_get("parent_snapshot_id")?;
            let parent = &snapshot.parents[*parent_positions[index]
                .get(&id)
                .ok_or_else(|| conflict("research_lineage_extra_parent"))?];
            if !seen[index].insert(id.clone())
                || !row.try_get::<bool, _>("matches_evidence")?
                || row.try_get::<String, _>("content_hash")?
                    != content_hash(&(snapshot.snapshot_id.as_str(), parent))?
                || serde_json::to_value(snapshot.transition)
                    .map_err(|_| conflict("research_lineage_parent"))?
                    != serde_json::Value::String(row.try_get("transition")?)
            {
                return Err(conflict("research_lineage_parent"));
            }
            let run_id = row.try_get("parent_run_id")?;
            source.parents.push(ResearchSnapshotReference {
                run_id,
                snapshot_id: id.clone(),
            });
            cursor = (ordinal, run_id, id);
        }
    }
    if nodes
        .iter()
        .any(|(source, snapshot)| source.parents.len() != snapshot.parents.len())
    {
        return Err(conflict("research_lineage_missing_parent"));
    }
    *parent_count = expected;
    Ok(())
}

pub(super) async fn lineage(
    tx: &mut Transaction<'_, Postgres>,
    candidates: &ResearchCandidateDay,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchLineageInventory> {
    lineage_with_limit(tx, candidates, rules, remaining, rules.maximum_frozen_bytes).await
}

pub(super) async fn lineage_with_limit(
    tx: &mut Transaction<'_, Postgres>,
    candidates: &ResearchCandidateDay,
    rules: &ResearchRules,
    remaining: &mut usize,
    retained_limit: usize,
) -> Result<ResearchLineageInventory> {
    let mut pending: BTreeSet<_> = candidates
        .samples
        .iter()
        .map(|s| ResearchSnapshotReference {
            run_id: candidates.source.episode_run_id,
            snapshot_id: s.snapshot.snapshot_id.clone(),
        })
        .collect();
    let mut visited = BTreeSet::new();
    let mut canonical = BTreeMap::<String, EpisodeSnapshot>::new();
    let mut sources = BTreeMap::new();
    let mut retained = 0usize;
    let mut parent_count = 0usize;
    while !pending.is_empty() {
        if pending.len() + visited.len() > rules.maximum_lineage_snapshots {
            return Err(capacity("research_lineage_sources"));
        }
        let keys: Vec<_> = pending.iter().take(rules.batch_size).cloned().collect();
        for key in &keys {
            pending.remove(key);
            visited.insert(key.clone());
        }
        let mut nodes = snapshots(tx, &keys, rules, remaining).await?;
        parents(tx, &mut nodes, rules, remaining, &mut parent_count).await?;
        for (source, snapshot) in nodes {
            for parent in &source.parents {
                if !visited.contains(parent) {
                    pending.insert(parent.clone());
                }
                if pending.len() + visited.len() > rules.maximum_lineage_snapshots {
                    return Err(capacity("research_lineage_sources"));
                }
            }
            let mut bytes = serde_json::to_vec(&source)
                .map_err(|_| conflict("research_lineage_encoding"))?
                .len();
            if let Some(previous) = canonical.get(&snapshot.snapshot_id) {
                if content_hash(previous)? != source.snapshot_hash {
                    return Err(conflict("research_lineage_alias"));
                }
            } else {
                bytes = bytes
                    .checked_add(
                        serde_json::to_vec(&snapshot)
                            .map_err(|_| conflict("research_lineage_encoding"))?
                            .len(),
                    )
                    .ok_or_else(|| capacity("research_lineage_bytes"))?;
            }
            retained = retained
                .checked_add(bytes)
                .ok_or_else(|| capacity("research_lineage_bytes"))?;
            if retained > retained_limit {
                return Err(capacity("research_lineage_bytes"));
            }
            canonical
                .entry(snapshot.snapshot_id.clone())
                .or_insert(snapshot);
            sources.insert(source.reference.clone(), source);
        }
    }
    let mut result = ResearchLineageInventory {
        snapshots: canonical.into_values().collect(),
        sources: sources.into_values().collect(),
        content_hash: "0".repeat(64),
    };
    result.content_hash = result.fingerprint(rules)?;
    result.validate(candidates, rules)?;
    Ok(result)
}
