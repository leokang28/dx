//! Only the selected predecessor's ancestors can supply frontier or restart parents.
use super::{episode_inputs::decode, facts::PgStore};
use crate::{
    application::{
        episode_context::{EpisodePredecessor, source_context, source_coverage},
        episode_inputs::EpisodeSourceRepository,
        error::{AppError, Result},
    },
    domain::{
        episode_contract::*, episode_inputs::*, episode_request::EpisodeRunRequest,
        market_rules::CalendarSnapshot, news_result::EventRelationRequest, policy::content_hash,
        record::Provenance, theme_evidence::ThemeOrigin,
    },
};
use sqlx::{Postgres, Row, Transaction, postgres::PgRow};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

// An explicit traversal budget, independent of candidate/matching budgets.
pub const MAX_HISTORY_SESSIONS: usize = 10000;

pub(crate) fn validate_relation_selection(
    rules: &EpisodeRules,
    relation_hashes: Option<&[String]>,
) -> Result<()> {
    let Some(selected) = relation_hashes else {
        return Ok(());
    };
    if selected.len() > rules.max_event_relations {
        return Err(capacity("episode_event_relations").into());
    }
    if selected.iter().any(|hash| !digest(hash))
        || selected.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return Err(crate::domain::error::DomainError::invalid(
            "episode_relation_selection",
            "relation hashes must be valid, sorted, and unique",
        )
        .into());
    }
    Ok(())
}

// PostgreSQL jsonb text adds separator whitespace relative to compact JSON.
// A transfer batch may use at most twice the remaining compact-input budget;
// decode still charges the exact compact bytes. Split batches rather than reject
// inputs merely because their PostgreSQL representation contains extra spaces.
fn snapshot_batch_len(sizes: impl IntoIterator<Item = i64>, remaining: usize) -> Result<usize> {
    let transfer_limit = remaining.saturating_mul(2);
    let mut bytes = 0usize;
    let mut count = 0;
    for size in sizes {
        let size = usize::try_from(size).map_err(|_| conflict("episode_snapshot_bytes"))?;
        let Some(next) = bytes.checked_add(size).filter(|n| *n <= transfer_limit) else {
            break;
        };
        bytes = next;
        count += 1;
    }
    if count == 0 {
        return Err(capacity("episode_input_bytes").into());
    }
    Ok(count)
}

async fn load_snapshot_page(
    tx: &mut Transaction<'_, Postgres>,
    selected: &[PgRow],
    bytes: &mut usize,
) -> Result<Vec<EpisodeSnapshot>> {
    let mut snapshots = Vec::with_capacity(selected.len());
    while snapshots.len() < selected.len() {
        let start = snapshots.len();
        let remaining = EpisodeRules::baseline()
            .max_input_bytes
            .saturating_sub(*bytes);
        let count = snapshot_batch_len(
            selected[start..].iter().map(|r| r.get("snapshot_bytes")),
            remaining,
        )?;
        let page = &selected[start..start + count];
        let run_ids = page
            .iter()
            .map(|r| r.get::<Uuid, _>("snapshot_run_id"))
            .collect::<Vec<_>>();
        let snapshot_ids = page
            .iter()
            .map(|r| r.get::<String, _>("snapshot_id"))
            .collect::<Vec<_>>();
        let rows = sqlx::query("SELECT s.run_id,s.snapshot_id,s.content,s.content_hash FROM unnest($1::uuid[],$2::text[]) WITH ORDINALITY AS picked(run_id,snapshot_id,ordinal) JOIN episode_snapshot s USING(run_id,snapshot_id) ORDER BY picked.ordinal")
            .bind(&run_ids).bind(&snapshot_ids).fetch_all(&mut **tx).await?;
        if rows.len() != count {
            return Err(conflict("episode_snapshot_rows").into());
        }
        for (index, row) in rows.into_iter().enumerate() {
            let snapshot: EpisodeSnapshot = decode(row.try_get("content")?, bytes)?;
            if row.try_get::<Uuid, _>("run_id")? != run_ids[index]
                || row.try_get::<String, _>("snapshot_id")? != snapshot_ids[index]
                || snapshot.snapshot_id != snapshot_ids[index]
                || content_hash(&snapshot)? != row.try_get::<String, _>("content_hash")?
            {
                return Err(conflict("episode_snapshot_hash").into());
            }
            snapshots.push(snapshot);
        }
    }
    Ok(snapshots)
}

pub(crate) async fn ancestors(store: &PgStore, previous: Option<Uuid>) -> Result<Vec<Uuid>> {
    let Some(id) = previous else {
        return Ok(vec![]);
    };
    let rows = sqlx::query("WITH RECURSIVE chain AS (SELECT id,previous_run_id,0 AS depth FROM episode_run WHERE id=$1 AND sealed UNION ALL SELECT p.id,p.previous_run_id,c.depth+1 FROM episode_run p JOIN chain c ON p.id=c.previous_run_id WHERE p.sealed AND c.depth<$2) SELECT id,previous_run_id,depth FROM chain ORDER BY depth")
        .bind(id).bind(MAX_HISTORY_SESSIONS as i32).fetch_all(&store.pool).await?;
    if rows.is_empty() {
        return Err(AppError::NotFound);
    }
    if rows.len() > MAX_HISTORY_SESSIONS
        || rows
            .last()
            .is_some_and(|r| r.get::<Option<Uuid>, _>("previous_run_id").is_some())
    {
        return Err(capacity("episode_history_sessions").into());
    }
    Ok(rows.into_iter().map(|r| r.get("id")).collect())
}

pub(crate) async fn freeze_input(
    store: &PgStore,
    request: &EpisodeRunRequest,
    relation_hashes: Option<&[String]>,
) -> Result<EpisodeInputs> {
    request.validate()?;
    validate_relation_selection(&request.rules, relation_hashes)?;
    let source = store
        .episode_source(request.evidence_run_id, &request.context)
        .await?;
    let ids = ancestors(store, request.previous_run_id).await?;
    let mut bytes = 0;
    let previous = if let Some(id) = request.previous_run_id {
        let row = sqlx::query(
            "SELECT j.request_payload#>'{frozen_input,context}' AS context,
                    r.content_hash,
                    cj.request_payload->'calendar' AS calendar
             FROM episode_run r
             JOIN job j ON j.id=r.id
             JOIN theme_evidence_run t ON t.id=r.source_run_id
             JOIN job cj ON cj.id=t.report_id
             WHERE r.id=$1 AND r.sealed",
        )
        .bind(id)
        .fetch_optional(&store.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        Some((
            decode::<EpisodeContext>(row.try_get("context")?, &mut bytes)?,
            row.try_get::<String, _>("content_hash")?,
            decode::<CalendarSnapshot>(row.try_get("calendar")?, &mut bytes)?,
        ))
    } else {
        None
    };
    let context = source_context(
        &source,
        previous
            .as_ref()
            .map(|(context, hash, calendar)| EpisodePredecessor {
                context,
                content_hash: hash,
                calendar,
            }),
    )?;
    let observations = source.project(&context)?;
    let coverage = source_coverage(&source)?;
    drop(source);
    let rules = request.rules.clone();
    let mut input = EpisodeInputs {
        context,
        rules,
        provenance: Provenance::Source,
        observations,
        previous: vec![],
        restart_candidates: vec![],
        event_relations: vec![],
        coverage,
    };
    bytes += serde_json::to_vec(&input)
        .map_err(|_| conflict("episode_input"))?
        .len();
    let events = input
        .observations
        .iter()
        .filter_map(|o| o.event_id().map(str::to_string))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut *tx)
        .await?;
    let event_set: BTreeSet<&str> = events.iter().map(String::as_str).collect();
    let rel_values: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT relations FROM news_event WHERE jsonb_array_length(relations) > 0",
    )
    .fetch_all(&mut *tx)
    .await?;
    let mut candidate_rels = Vec::new();
    for val in rel_values {
        for rel in decode::<Vec<super::news_discovery::StoredRelation>>(val, &mut bytes)? {
            if (event_set.contains(rel.from_event.as_str())
                || event_set.contains(rel.to_event.as_str()))
                && rel.known_at <= input.context.as_of
                && rel.effective_at <= input.context.as_of
            {
                if let Some(selected) = relation_hashes
                    && !selected.binary_search(&rel.content_hash).is_ok()
                {
                    continue;
                }
                candidate_rels.push(rel);
            }
        }
    }
    candidate_rels.sort_by(|a, b| a.content_hash.cmp(&b.content_hash));
    candidate_rels.dedup_by(|a, b| a.content_hash == b.content_hash);
    if candidate_rels.len() > input.rules.max_event_relations {
        return Err(capacity("episode_event_relations").into());
    }
    let mut selected_count = 0;
    for rel in candidate_rels {
        let ev_row =
            sqlx::query("SELECT published_at,first_read_at FROM article_evidence WHERE id=$1")
                .bind(rel.evidence_id)
                .fetch_optional(&mut *tx)
                .await?;
        let Some(ev_row) = ev_row else {
            continue;
        };
        let pub_at: chrono::DateTime<chrono::Utc> = ev_row.try_get("published_at")?;
        let first_read: chrono::DateTime<chrono::Utc> = ev_row.try_get("first_read_at")?;
        if pub_at > input.context.as_of {
            continue;
        }
        let relation = EventRelationRequest {
            from_event: rel.from_event,
            to_event: rel.to_event,
            kind: rel.kind,
            evidence_id: rel.evidence_id,
            effective_at: rel.effective_at,
            known_at: rel.known_at,
            reason: rel.reason,
        };
        if let Some(selected) = relation_hashes {
            if selected.get(selected_count) != Some(&rel.content_hash) {
                return Err(conflict("episode_relation_selection").into());
            }
            selected_count += 1;
        }
        if content_hash(&relation)? != rel.content_hash || relation.known_at < first_read {
            return Err(conflict("episode_relation_hash_or_time").into());
        }
        input.event_relations.push(EpisodeEventRelation {
            relation,
            provenance: Provenance::Source,
        });
        bytes += serde_json::to_vec(input.event_relations.last().expect("appended relation"))
            .map_err(|_| conflict("episode_relation"))?
            .len();
        if bytes > input.rules.max_input_bytes {
            return Err(capacity("episode_input_bytes").into());
        }
    }
    if relation_hashes.is_some_and(|selected| selected_count != selected.len()) {
        return Err(conflict("episode_relation_selection").into());
    }
    if let Some(previous_id) = request.previous_run_id {
        let frontier_val: serde_json::Value =
            sqlx::query_scalar("SELECT frontier FROM episode_run WHERE id=$1")
                .bind(previous_id)
                .fetch_one(&mut *tx)
                .await?;
        let mut frontier_rows: Vec<super::episode_runs::StoredFrontierRow> =
            decode(frontier_val, &mut bytes)?;
        frontier_rows.sort_by(|a, b| a.episode_id.cmp(&b.episode_id));
        if frontier_rows.len() > input.rules.max_previous {
            return Err(capacity("episode_previous").into());
        }
        for page in frontier_rows.chunks(128) {
            let run_ids: Vec<Uuid> = page.iter().map(|f| f.snapshot_run_id).collect();
            let snap_ids: Vec<String> = page.iter().map(|f| f.snapshot_id.clone()).collect();
            let rows = sqlx::query(
                "SELECT s.run_id AS snapshot_run_id,s.snapshot_id,octet_length(s.content::text)::bigint AS snapshot_bytes
                 FROM unnest($1::uuid[],$2::text[]) WITH ORDINALITY AS p(run_id,snapshot_id,ord)
                 JOIN episode_snapshot s USING(run_id,snapshot_id) ORDER BY p.ord",
            )
            .bind(&run_ids)
            .bind(&snap_ids)
            .fetch_all(&mut *tx)
            .await?;
            if rows.len() != page.len() {
                return Err(conflict("episode_previous_hash").into());
            }
            let snapshots = load_snapshot_page(&mut tx, &rows, &mut bytes).await?;
            for (f, snapshot) in page.iter().zip(snapshots) {
                if snapshot.episode_id != f.episode_id {
                    return Err(conflict("episode_previous_hash").into());
                }
                input.previous.push(EpisodePrior {
                    snapshot,
                    missing_sessions: f.missing_sessions,
                    unknown_sessions: f.unknown_sessions,
                });
            }
        }
        let rows = sqlx::query(
            "SELECT r.sequence,r.expiries,j.request_payload#>'{frozen_input,coverage}' AS coverage
             FROM episode_run r JOIN job j ON j.id=r.id WHERE r.id=ANY($1) ORDER BY r.sequence",
        )
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await?;
        let mut totals = [0u32; 3];
        let mut prefixes = BTreeMap::new();
        let mut all_expiries: Vec<(u32, super::episode_runs::StoredFrontierRow)> = Vec::new();
        for row in rows {
            let seq = row.try_get::<i32, _>("sequence")? as u32;
            let c: EpisodeCoverage = decode(row.try_get("coverage")?, &mut bytes)?;
            for (i, status) in [c.news, c.market, c.business].iter().enumerate() {
                totals[i] += u32::from(*status == EpisodeCoverageStatus::Complete);
            }
            prefixes.insert(seq, totals);
            let exps: Vec<super::episode_runs::StoredFrontierRow> =
                decode(row.try_get("expiries")?, &mut bytes)?;
            for e in exps {
                all_expiries.push((seq, e));
            }
        }
        let themes: BTreeSet<String> = input
            .observations
            .iter()
            .map(|o| o.theme_id())
            .collect::<crate::domain::error::Result<_>>()?;
        let members: BTreeSet<String> = input
            .observations
            .iter()
            .flat_map(|o| o.members.iter().cloned())
            .collect();
        let related: BTreeSet<String> = input
            .event_relations
            .iter()
            .flat_map(|r| [&r.relation.from_event, &r.relation.to_event])
            .cloned()
            .collect();
        all_expiries.sort_by(|a, b| a.1.episode_id.cmp(&b.1.episode_id));
        for page in all_expiries.chunks(128) {
            let run_ids: Vec<Uuid> = page.iter().map(|(_, e)| e.snapshot_run_id).collect();
            let snap_ids: Vec<String> = page.iter().map(|(_, e)| e.snapshot_id.clone()).collect();
            let meta_rows = sqlx::query(
                "SELECT s.run_id AS snapshot_run_id,s.snapshot_id,s.theme_id,s.members,
                        s.origin->>'event_id' AS event_id,octet_length(s.content::text)::bigint AS snapshot_bytes
                 FROM unnest($1::uuid[],$2::text[]) WITH ORDINALITY AS p(run_id,snapshot_id,ord)
                 JOIN episode_snapshot s USING(run_id,snapshot_id) ORDER BY p.ord",
            )
            .bind(&run_ids)
            .bind(&snap_ids)
            .fetch_all(&mut *tx)
            .await?;
            let mut matching_indices = Vec::new();
            let mut matching_rows = Vec::new();
            for (idx, r) in meta_rows.into_iter().enumerate() {
                let theme_id: String = r.try_get("theme_id")?;
                let snap_members: Vec<String> = r.try_get("members")?;
                let ev_id: Option<String> = r.try_get("event_id")?;
                let hit = themes.contains(&theme_id)
                    || snap_members.iter().any(|m| members.contains(m))
                    || ev_id.as_deref().is_some_and(|e| related.contains(e));
                if hit {
                    matching_indices.push(idx);
                    matching_rows.push(r);
                }
            }
            if matching_rows.is_empty() {
                continue;
            }
            if input.restart_candidates.len() + matching_rows.len()
                > input.rules.max_restart_candidates
            {
                return Err(capacity("episode_restart_candidates").into());
            }
            let snapshots = load_snapshot_page(&mut tx, &matching_rows, &mut bytes).await?;
            for (idx, snapshot) in matching_indices.into_iter().zip(snapshots) {
                let (sequence, e) = &page[idx];
                if snapshot.episode_id != e.episode_id {
                    return Err(conflict("episode_restart_hash").into());
                }
                let kind = match snapshot.observation.origin {
                    ThemeOrigin::NewsEvent { .. } => 0,
                    ThemeOrigin::MarketGroup { .. } => 1,
                    ThemeOrigin::BusinessTarget { .. } => 2,
                };
                let complete = totals[kind]
                    - prefixes
                        .get(sequence)
                        .ok_or_else(|| conflict("episode_history_gap"))?[kind];
                let elapsed = input
                    .context
                    .sequence
                    .checked_sub(sequence + 1)
                    .ok_or_else(|| conflict("episode_history_gap"))?;
                input.restart_candidates.push(EpisodePrior {
                    snapshot,
                    missing_sessions: e.missing_sessions + complete,
                    unknown_sessions: e.unknown_sessions + elapsed - complete,
                });
            }
        }
    }
    tx.commit().await?;
    input.validate()?;
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::time::Mode;
    use chrono::{Duration, TimeZone, Utc};
    use sqlx::PgPool;

    #[test]
    fn snapshot_batch_respects_remaining_budget_and_rejects_negative_sizes() {
        assert_eq!(snapshot_batch_len([6, 4], 5).unwrap(), 2);
        assert_eq!(snapshot_batch_len([6, 5], 5).unwrap(), 1);
        assert_eq!(
            snapshot_batch_len([11], 5).unwrap_err().code(),
            "capacity_exceeded"
        );
        assert_eq!(
            snapshot_batch_len([1], 0).unwrap_err().code(),
            "capacity_exceeded"
        );
        for sizes in [vec![-1], vec![4, -1]] {
            assert_eq!(
                snapshot_batch_len(sizes, 5).unwrap_err().code(),
                "context_conflict"
            );
        }
    }

    #[sqlx::test(migrations = false)]
    async fn snapshot_page_enforces_compact_budget_and_stored_integrity(pool: PgPool) {
        // Synthetic query-only schema, not historical source evidence. Precharge
        // the byte counter so two small valid snapshots exercise the real 128 MiB
        // boundary without allocating a large input or disabling product triggers.
        sqlx::raw_sql(
            "CREATE SCHEMA synthetic_episode_history;
             CREATE TABLE synthetic_episode_history.episode_snapshot (
                 run_id uuid NOT NULL, snapshot_id text NOT NULL,
                 content jsonb NOT NULL, content_hash text NOT NULL,
                 PRIMARY KEY(run_id,snapshot_id)
             );",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL search_path=synthetic_episode_history")
            .execute(&mut *tx)
            .await
            .unwrap();
        let rules = EpisodeRules::baseline();
        let start = Utc.with_ymd_and_hms(2026, 11, 16, 7, 0, 0).unwrap();
        let mut snapshots = Vec::new();
        let mut compact_bytes = 0;
        for sequence in 0..2u32 {
            let as_of = start + Duration::days(i64::from(sequence));
            let snapshot = EpisodeSnapshot::new(
                EpisodeContext {
                    chain_id: "a".repeat(64),
                    previous_run_hash: (sequence > 0).then(|| "e".repeat(64)),
                    source_run_id: Uuid::from_u128(100 + u128::from(sequence)),
                    source_hash: "d".repeat(64),
                    input_manifest_id: Uuid::from_u128(200 + u128::from(sequence)),
                    as_of,
                    mode: Mode::Exploratory,
                    session_date: as_of.date_naive(),
                    sequence,
                    policy_hash: "b".repeat(64),
                    build_fingerprint: "c".repeat(64),
                },
                EpisodeObservation::new(
                    ThemeOrigin::NewsEvent {
                        event_id: "2".repeat(64),
                    },
                    vec!["1".repeat(64)],
                    vec![],
                    0,
                    Provenance::Synthetic,
                )
                .unwrap(),
                EpisodeTransition::Started,
                vec![],
                &rules,
            )
            .unwrap();
            let value = serde_json::to_value(&snapshot).unwrap();
            compact_bytes += value.to_string().len();
            sqlx::query("INSERT INTO episode_snapshot(run_id,snapshot_id,content,content_hash) VALUES($1,$2,$3,$4)")
                .bind(Uuid::from_u128(u128::from(sequence) + 1)).bind(&snapshot.snapshot_id)
                .bind(value).bind(content_hash(&snapshot).unwrap()).execute(&mut *tx).await.unwrap();
            snapshots.push(snapshot);
        }
        // Deliberately request reverse run order to check WITH ORDINALITY preserves
        // the metadata/snapshot pairing used by both frontier and expiry loading.
        let selected = sqlx::query("SELECT run_id AS snapshot_run_id,snapshot_id,octet_length(content::text)::bigint AS snapshot_bytes FROM episode_snapshot ORDER BY run_id DESC")
            .fetch_all(&mut *tx).await.unwrap();
        let transfer_bytes: i64 = selected
            .iter()
            .map(|r| r.get::<i64, _>("snapshot_bytes"))
            .sum();
        assert!(transfer_bytes > compact_bytes as i64);

        let mut bytes = rules.max_input_bytes - compact_bytes;
        let loaded = load_snapshot_page(&mut tx, &selected, &mut bytes)
            .await
            .unwrap();
        assert_eq!(bytes, rules.max_input_bytes);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].snapshot_id, snapshots[1].snapshot_id);
        assert_eq!(loaded[1].snapshot_id, snapshots[0].snapshot_id);

        let mut bytes = rules.max_input_bytes - compact_bytes + 1;
        assert_eq!(
            load_snapshot_page(&mut tx, &selected, &mut bytes)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );

        sqlx::query("UPDATE episode_snapshot SET content_hash=$2 WHERE snapshot_id=$1")
            .bind(&snapshots[1].snapshot_id)
            .bind("0".repeat(64))
            .execute(&mut *tx)
            .await
            .unwrap();
        let mut bytes = 0;
        assert_eq!(
            load_snapshot_page(&mut tx, &selected, &mut bytes)
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        sqlx::query("UPDATE episode_snapshot SET content_hash=$2 WHERE snapshot_id=$1")
            .bind(&snapshots[1].snapshot_id)
            .bind(content_hash(&snapshots[1]).unwrap())
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM episode_snapshot WHERE snapshot_id=$1")
            .bind(&snapshots[0].snapshot_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        let mut bytes = 0;
        assert_eq!(
            load_snapshot_page(&mut tx, &selected, &mut bytes)
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        tx.rollback().await.unwrap();
    }
}
