//! Keyset pages read immutable sealed rows; timeline follows the selected branch only.
use super::{episode_history::ancestors, facts::PgStore};
use crate::{
    application::{
        episode_queries::*,
        episode_runs::{EpisodeRepository, EpisodeRun},
        error::Result,
    },
    domain::{
        episode_contract::{
            EpisodeParent, EpisodeRules, EpisodeSnapshot, EpisodeTransition, capacity, conflict,
        },
        episode_tracking::EpisodeAbsence,
        policy::content_hash,
        theme_evidence::ThemeOrigin,
    },
};
use serde::de::DeserializeOwned;
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

fn decode<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| conflict("episode_page_content").into())
}

fn page_bytes(sizes: impl IntoIterator<Item = i64>) -> Result<()> {
    let mut total = 0usize;
    for bytes in sizes {
        let bytes = usize::try_from(bytes).map_err(|_| capacity("episode_page_bytes"))?;
        total = total
            .checked_add(bytes)
            .ok_or_else(|| capacity("episode_page_bytes"))?;
        if total > EPISODE_PAGE_BYTES {
            return Err(capacity("episode_page_bytes").into());
        }
    }
    Ok(())
}

fn unsigned(value: i32) -> Result<u32> {
    u32::try_from(value).map_err(|_| conflict("episode_page_counter").into())
}

type Items = Vec<(EpisodePageKey, EpisodeItem)>;

async fn snapshots(
    tx: &mut Transaction<'_, Postgres>,
    request: &EpisodePageRequest,
    run: &EpisodeRun,
    ids: &[Uuid],
    after: Option<&EpisodePageKey>,
) -> Result<(Items, bool)> {
    let (sequence, snapshot_id) = match after {
        Some(EpisodePageKey::Snapshot { snapshot_id }) => {
            (i64::from(run.context.sequence), snapshot_id.as_str())
        }
        Some(EpisodePageKey::Timeline {
            sequence,
            snapshot_id,
        }) => (i64::from(*sequence), snapshot_id.as_str()),
        None => (-1, ""),
        _ => return Err(conflict("episode_cursor_key").into()),
    };
    // Check the selected payload sizes before transferring JSON from PostgreSQL.
    let mut selected = sqlx::query("SELECT s.run_id,s.snapshot_id,r.sequence,octet_length(s.content::text)::bigint AS bytes FROM episode_snapshot s JOIN episode_run r ON r.id=s.run_id WHERE r.id=ANY($1) AND r.sealed AND r.chain_id=$2 AND r.as_of<=$3 AND (r.sequence::bigint,s.snapshot_id COLLATE \"C\")>($4,$5 COLLATE \"C\") ORDER BY r.sequence,s.snapshot_id COLLATE \"C\" LIMIT $6")
        .bind(ids).bind(&run.context.chain_id).bind(request.as_of).bind(sequence).bind(snapshot_id)
        .bind((request.limit + 1) as i64).fetch_all(&mut **tx).await?;
    let more = selected.len() > request.limit;
    selected.truncate(request.limit);
    page_bytes(selected.iter().map(|r| r.get("bytes")))?;
    if selected.is_empty() {
        return Ok((vec![], more));
    }
    let run_ids = selected
        .iter()
        .map(|r| r.get::<Uuid, _>("run_id"))
        .collect::<Vec<_>>();
    let snapshot_ids = selected
        .iter()
        .map(|r| r.get::<String, _>("snapshot_id"))
        .collect::<Vec<_>>();
    let rows = sqlx::query("SELECT s.snapshot_id,s.episode_id,s.content,s.content_hash,r.sequence,r.as_of,r.source_run_id FROM unnest($1::uuid[],$2::text[]) AS picked(run_id,snapshot_id) JOIN episode_snapshot s USING(run_id,snapshot_id) JOIN episode_run r ON r.id=s.run_id WHERE r.sealed ORDER BY r.sequence,s.snapshot_id COLLATE \"C\"")
        .bind(run_ids).bind(snapshot_ids).fetch_all(&mut **tx).await?;
    if rows.len() != selected.len() {
        return Err(conflict("episode_page_rows").into());
    }
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let snapshot: EpisodeSnapshot = decode(row.try_get("content")?)?;
        snapshot.validate(&EpisodeRules::baseline())?;
        let sequence = unsigned(row.try_get("sequence")?)?;
        if content_hash(&snapshot)? != row.try_get::<String, _>("content_hash")?
            || snapshot.snapshot_id != row.try_get::<String, _>("snapshot_id")?
            || snapshot.episode_id != row.try_get::<String, _>("episode_id")?
            || snapshot.context.sequence != sequence
            || snapshot.context.as_of != row.try_get::<chrono::DateTime<chrono::Utc>, _>("as_of")?
            || snapshot.context.source_run_id != row.try_get::<Uuid, _>("source_run_id")?
            || snapshot.context.chain_id != run.context.chain_id
            || snapshot.context.policy_hash != run.context.policy_hash
            || snapshot.context.as_of > request.as_of
        {
            return Err(conflict("episode_page_snapshot").into());
        }
        let key = if request.collection == EpisodeCollection::Timeline {
            EpisodePageKey::Timeline {
                sequence,
                snapshot_id: snapshot.snapshot_id.clone(),
            }
        } else {
            EpisodePageKey::Snapshot {
                snapshot_id: snapshot.snapshot_id.clone(),
            }
        };
        items.push((key, EpisodeItem::Snapshot(Box::new(snapshot))));
    }
    Ok((items, more))
}

async fn relations(
    tx: &mut Transaction<'_, Postgres>,
    request: &EpisodePageRequest,
    run: &EpisodeRun,
    ancestors: &[Uuid],
    after: Option<&EpisodePageKey>,
) -> Result<(Items, bool)> {
    let outside: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM episode_relation WHERE run_id=$1 AND NOT(parent_run_id=ANY($2)))")
        .bind(run.id).bind(ancestors).fetch_one(&mut **tx).await?;
    if outside {
        return Err(conflict("episode_page_parent_branch").into());
    }
    let (child, parent_run, parent_snapshot) = match after {
        Some(EpisodePageKey::Relation {
            child_snapshot_id,
            parent_run_id,
            parent_snapshot_id,
        }) => (
            child_snapshot_id.as_str(),
            *parent_run_id,
            parent_snapshot_id.as_str(),
        ),
        None => ("", Uuid::nil(), ""),
        _ => return Err(conflict("episode_cursor_key").into()),
    };
    let mut selected = sqlx::query("SELECT e.child_snapshot_id,e.parent_run_id,e.parent_snapshot_id,octet_length(e.evidence::text)::bigint+512 AS bytes FROM episode_relation e JOIN episode_run r ON r.id=e.run_id JOIN episode_run p ON p.id=e.parent_run_id WHERE e.run_id=$1 AND r.sealed AND p.sealed AND p.id=ANY($2) AND p.chain_id=r.chain_id AND p.sequence<r.sequence AND (e.child_snapshot_id COLLATE \"C\",e.parent_run_id,e.parent_snapshot_id COLLATE \"C\")>($3 COLLATE \"C\",$4,$5 COLLATE \"C\") ORDER BY e.child_snapshot_id COLLATE \"C\",e.parent_run_id,e.parent_snapshot_id COLLATE \"C\" LIMIT $6")
        .bind(run.id).bind(ancestors).bind(child).bind(parent_run).bind(parent_snapshot)
        .bind((request.limit + 1) as i64).fetch_all(&mut **tx).await?;
    let more = selected.len() > request.limit;
    selected.truncate(request.limit);
    page_bytes(selected.iter().map(|r| r.get("bytes")))?;
    if selected.is_empty() {
        return Ok((vec![], more));
    }
    let children = selected
        .iter()
        .map(|r| r.get::<String, _>("child_snapshot_id"))
        .collect::<Vec<_>>();
    let parent_runs = selected
        .iter()
        .map(|r| r.get::<Uuid, _>("parent_run_id"))
        .collect::<Vec<_>>();
    let parents = selected
        .iter()
        .map(|r| r.get::<String, _>("parent_snapshot_id"))
        .collect::<Vec<_>>();
    let rows = sqlx::query("SELECT e.*,s.episode_id AS parent_episode_id FROM unnest($2::text[],$3::uuid[],$4::text[]) AS picked(child_snapshot_id,parent_run_id,parent_snapshot_id) JOIN episode_relation e USING(child_snapshot_id,parent_run_id,parent_snapshot_id) JOIN episode_snapshot s ON s.run_id=e.parent_run_id AND s.snapshot_id=e.parent_snapshot_id WHERE e.run_id=$1 ORDER BY e.child_snapshot_id COLLATE \"C\",e.parent_run_id,e.parent_snapshot_id COLLATE \"C\"")
        .bind(run.id).bind(children).bind(parent_runs).bind(parents).fetch_all(&mut **tx).await?;
    if rows.len() != selected.len() {
        return Err(conflict("episode_page_rows").into());
    }
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let relation = EpisodeRelationView {
            child_snapshot_id: row.try_get("child_snapshot_id")?,
            parent_run_id: row.try_get("parent_run_id")?,
            parent_snapshot_id: row.try_get("parent_snapshot_id")?,
            parent_episode_id: row.try_get("parent_episode_id")?,
            transition: decode(serde_json::Value::String(row.try_get("transition")?))?,
            evidence: decode(row.try_get("evidence")?)?,
        };
        relation.evidence.validate(&EpisodeRules::baseline())?;
        let parent = EpisodeParent {
            episode_id: relation.parent_episode_id.clone(),
            snapshot_id: relation.parent_snapshot_id.clone(),
            evidence: relation.evidence.clone(),
        };
        if relation.transition == EpisodeTransition::Started
            || content_hash(&(relation.child_snapshot_id.as_str(), &parent))?
                != row.try_get::<String, _>("content_hash")?
        {
            return Err(conflict("episode_page_relation").into());
        }
        let key = EpisodePageKey::Relation {
            child_snapshot_id: relation.child_snapshot_id.clone(),
            parent_run_id: relation.parent_run_id,
            parent_snapshot_id: relation.parent_snapshot_id.clone(),
        };
        items.push((key, EpisodeItem::Relation(Box::new(relation))));
    }
    Ok((items, more))
}

async fn absences(
    tx: &mut Transaction<'_, Postgres>,
    request: &EpisodePageRequest,
    run: &EpisodeRun,
    after: Option<&EpisodePageKey>,
) -> Result<(Items, bool)> {
    let after = match after {
        Some(EpisodePageKey::Absence { episode_id }) => episode_id.as_str(),
        None => "",
        _ => return Err(conflict("episode_cursor_key").into()),
    };
    let row = sqlx::query("SELECT frontier,expiries FROM episode_run WHERE id=$1 AND sealed")
        .bind(run.id)
        .fetch_one(&mut **tx)
        .await?;
    let frontier_rows: Vec<super::episode_runs::StoredFrontierRow> =
        decode(row.try_get("frontier")?)?;
    let expiry_rows: Vec<super::episode_runs::StoredFrontierRow> =
        decode(row.try_get("expiries")?)?;
    let mut combined: Vec<(super::episode_runs::StoredFrontierRow, bool)> = frontier_rows
        .into_iter()
        .filter(|f| f.snapshot_run_id != run.id)
        .map(|f| (f, false))
        .chain(expiry_rows.into_iter().map(|e| (e, true)))
        .filter(|(f, _)| f.episode_id.as_str() > after)
        .collect();
    combined.sort_by(|a, b| a.0.episode_id.cmp(&b.0.episode_id));
    let more = combined.len() > request.limit;
    combined.truncate(request.limit);
    let mut items = Vec::with_capacity(combined.len());
    for (entry, expired) in combined {
        let snap_row = sqlx::query(
            "SELECT s.episode_id AS snapshot_episode_id,s.origin,p.sequence
             FROM episode_snapshot s
             JOIN episode_run p ON p.id=s.run_id
             WHERE s.run_id=$1 AND s.snapshot_id=$2 AND p.sealed
               AND p.chain_id=$3 AND p.sequence<$4",
        )
        .bind(entry.snapshot_run_id)
        .bind(&entry.snapshot_id)
        .bind(&run.context.chain_id)
        .bind(run.context.sequence as i32)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| conflict("episode_page_absence"))?;
        let origin: ThemeOrigin = decode(snap_row.try_get("origin")?)?;
        origin.validate()?;
        let absence = EpisodeAbsence {
            episode_id: entry.episode_id,
            last_snapshot_id: entry.snapshot_id,
            missing_sessions: entry.missing_sessions,
            unknown_sessions: entry.unknown_sessions,
            coverage: run.coverage.for_origin(&origin),
            continuation_expired: expired,
        };
        let snapshot_sequence = unsigned(snap_row.try_get("sequence")?)?;
        if absence.episode_id != snap_row.try_get::<String, _>("snapshot_episode_id")?
            || run
                .context
                .sequence
                .checked_sub(snapshot_sequence)
                .map(u64::from)
                != Some(u64::from(absence.missing_sessions) + u64::from(absence.unknown_sessions))
            || absence.continuation_expired
                != (absence.missing_sessions > EpisodeRules::baseline().max_inactive_sessions)
            || content_hash(&(
                &absence.episode_id,
                &absence.last_snapshot_id,
                absence.missing_sessions,
                absence.unknown_sessions,
            ))? != entry.content_hash
        {
            return Err(conflict("episode_page_absence").into());
        }
        items.push((
            EpisodePageKey::Absence {
                episode_id: absence.episode_id.clone(),
            },
            EpisodeItem::Absence(absence),
        ));
    }
    Ok((items, more))
}

impl EpisodeQueryRepository for PgStore {
    async fn episode_page(&self, request: &EpisodePageRequest) -> Result<EpisodePage> {
        request.validate()?;
        let run = self.episode_run(request.run_id).await?;
        let after = request.after_key(&run)?;
        let ids = if matches!(
            request.collection,
            EpisodeCollection::Timeline | EpisodeCollection::Relations
        ) {
            // The history budget counts predecessors, as it does when freezing input.
            let mut ids = ancestors(self, run.previous_run_id).await?;
            ids.insert(0, run.id);
            ids
        } else {
            vec![run.id]
        };
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        let (items, more) = match request.collection {
            EpisodeCollection::Snapshots | EpisodeCollection::Timeline => {
                snapshots(&mut tx, request, &run, &ids, after.as_ref()).await?
            }
            EpisodeCollection::Relations => {
                relations(&mut tx, request, &run, &ids, after.as_ref()).await?
            }
            EpisodeCollection::Absences => absences(&mut tx, request, &run, after.as_ref()).await?,
        };
        let page = EpisodePage::new(request, run, items, more)?;
        if serde_json::to_vec(&page)
            .map_err(|_| conflict("episode_page_content"))?
            .len()
            > EPISODE_PAGE_BYTES
        {
            return Err(capacity("episode_page_bytes").into());
        }
        tx.commit().await?;
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::{
            episode_contract::{EpisodeContext, EpisodeMatchEvidence, EpisodeObservation},
            record::Provenance,
            time::Mode,
        },
        infrastructure::episode_history::MAX_HISTORY_SESSIONS,
    };
    use chrono::{Duration, TimeZone, Utc};
    use sqlx::{PgPool, postgres::PgPoolOptions};

    #[sqlx::test(migrations = false)]
    async fn history_budget_counts_predecessors_without_current_run(pool: PgPool) {
        // Synthetic query-only schema: these minimal rows are not sealed business
        // products or source evidence. The real repository SQL and keyset path run
        // against PostgreSQL without building 10000 complete M0--M3 daily products.
        sqlx::raw_sql(
            "CREATE SCHEMA synthetic_episode_query;
             CREATE TABLE synthetic_episode_query.episode_run (
                 id uuid PRIMARY KEY, previous_run_id uuid, sequence integer NOT NULL,
                 sealed boolean NOT NULL, chain_id text NOT NULL, as_of timestamptz NOT NULL,
                 source_run_id uuid NOT NULL, input_hash text NOT NULL,
                 prepared_hash text NOT NULL, content_hash text NOT NULL,
                 expected_snapshots integer NOT NULL DEFAULT 0,
                 expected_relations integer NOT NULL DEFAULT 0,
                 expected_frontier integer NOT NULL DEFAULT 0,
                 expected_expiries integer NOT NULL DEFAULT 0
             );
             CREATE TABLE synthetic_episode_query.job (
                 id uuid PRIMARY KEY, request_payload jsonb NOT NULL
             );
             CREATE TABLE synthetic_episode_query.episode_snapshot (
                 run_id uuid NOT NULL, snapshot_id text NOT NULL, episode_id text NOT NULL,
                 content jsonb NOT NULL, content_hash text NOT NULL,
                 PRIMARY KEY(run_id,snapshot_id)
             );
             CREATE TABLE synthetic_episode_query.episode_relation (
                 run_id uuid NOT NULL, child_snapshot_id text NOT NULL,
                 parent_run_id uuid NOT NULL, parent_snapshot_id text NOT NULL,
                 transition text NOT NULL, evidence jsonb NOT NULL, content_hash text NOT NULL,
                 PRIMARY KEY(run_id,child_snapshot_id,parent_run_id,parent_snapshot_id)
             );",
        )
        .execute(&pool)
        .await
        .unwrap();
        let query_pool = PgPoolOptions::new()
            .max_connections(2)
            .connect_with(
                (*pool.connect_options())
                    .clone()
                    .options([("search_path", "synthetic_episode_query")]),
            )
            .await
            .unwrap();
        let store = PgStore::for_fixtures(query_pool.clone());
        let last = MAX_HISTORY_SESSIONS as u32;
        let id = |sequence: u32| Uuid::from_u128(u128::from(sequence) + 1);
        let start = Utc.with_ymd_and_hms(1990, 1, 1, 7, 0, 0).unwrap();
        let context = |sequence: u32| {
            let as_of = start + Duration::days(i64::from(sequence));
            EpisodeContext {
                chain_id: "a".repeat(64),
                previous_run_hash: (sequence > 0).then(|| "e".repeat(64)),
                source_run_id: Uuid::from_u128(100_000),
                source_hash: "d".repeat(64),
                input_manifest_id: Uuid::from_u128(100_001),
                as_of,
                mode: Mode::Exploratory,
                session_date: as_of.date_naive(),
                sequence,
                policy_hash: "b".repeat(64),
                build_fingerprint: "c".repeat(64),
            }
        };
        sqlx::query(
            "INSERT INTO episode_run(id,previous_run_id,sequence,sealed,chain_id,as_of,source_run_id,input_hash,prepared_hash,content_hash)
             SELECT lpad(to_hex(n+1),32,'0')::uuid,
                    CASE WHEN n=0 THEN NULL ELSE lpad(to_hex(n),32,'0')::uuid END,
                    n,true,repeat('a',64),$2::timestamptz+n*interval '1 day',$3,
                    repeat('f',64),repeat('e',64),repeat('e',64)
             FROM generate_series(0,$1::integer) n",
        )
        .bind((last + 1) as i32)
        .bind(start)
        .bind(context(last).source_run_id)
        .execute(&query_pool)
        .await
        .unwrap();
        for sequence in [last, last + 1] {
            sqlx::query("INSERT INTO job(id,request_payload) VALUES($1,$2)")
                .bind(id(sequence))
                .bind(serde_json::json!({
                    "frozen_input": {
                        "context": context(sequence),
                        "coverage": {"news":"complete","market":"complete","business":"unavailable"}
                    }
                }))
                .execute(&query_pool)
                .await
                .unwrap();
        }
        let observation = EpisodeObservation::new(
            ThemeOrigin::NewsEvent {
                event_id: "2".repeat(64),
            },
            vec!["1".repeat(64)],
            vec![],
            0,
            Provenance::Synthetic,
        )
        .unwrap();
        let previous = EpisodeSnapshot::new(
            context(last - 1),
            observation.clone(),
            EpisodeTransition::Started,
            vec![],
            &EpisodeRules::baseline(),
        )
        .unwrap();
        let parent = EpisodeParent {
            episode_id: previous.episode_id.clone(),
            snapshot_id: previous.snapshot_id.clone(),
            evidence: EpisodeMatchEvidence {
                common_members: 0,
                union_members: 0,
                same_origin: true,
                event_relation_ids: vec![],
            },
        };
        let current = EpisodeSnapshot::new(
            context(last),
            observation,
            EpisodeTransition::Continued,
            vec![parent.clone()],
            &EpisodeRules::baseline(),
        )
        .unwrap();
        for snapshot in [&previous, &current] {
            sqlx::query("INSERT INTO episode_snapshot(run_id,snapshot_id,episode_id,content,content_hash) VALUES($1,$2,$3,$4,$5)")
                .bind(id(snapshot.context.sequence)).bind(&snapshot.snapshot_id)
                .bind(&snapshot.episode_id).bind(serde_json::to_value(snapshot).unwrap())
                .bind(content_hash(snapshot).unwrap()).execute(&query_pool).await.unwrap();
        }
        sqlx::query("INSERT INTO episode_relation(run_id,child_snapshot_id,parent_run_id,parent_snapshot_id,transition,evidence,content_hash) VALUES($1,$2,$3,$4,'continued',$5,$6)")
            .bind(id(last)).bind(&current.snapshot_id).bind(id(last - 1)).bind(&parent.snapshot_id)
            .bind(serde_json::to_value(&parent.evidence).unwrap())
            .bind(content_hash(&(current.snapshot_id.as_str(), &parent)).unwrap())
            .execute(&query_pool).await.unwrap();
        let mut request = EpisodePageRequest {
            run_id: id(last),
            as_of: current.context.as_of,
            collection: EpisodeCollection::Timeline,
            limit: 1,
            after: None,
        };
        // State source assembly shares the same 10000-predecessor contract.
        let state_ids = store.state_ancestry(id(last)).await.unwrap();
        assert_eq!(state_ids.len(), MAX_HISTORY_SESSIONS + 1);
        assert_eq!(state_ids[0], id(last));
        assert_eq!(
            store
                .state_ancestry(id(last + 1))
                .await
                .err()
                .unwrap()
                .code(),
            "capacity_exceeded"
        );
        for snapshot in [&previous, &current] {
            let page = store.episode_page(&request).await.unwrap();
            assert_eq!(page.items.len(), 1);
            let EpisodeItem::Snapshot(actual) = &page.items[0] else {
                panic!("timeline snapshot expected");
            };
            assert_eq!(actual.snapshot_id, snapshot.snapshot_id);
            request.after = page.next_cursor;
            assert_eq!(request.after.is_some(), snapshot.context.sequence < last);
        }
        request.collection = EpisodeCollection::Relations;
        let page = store.episode_page(&request).await.unwrap();
        assert_eq!(page.items.len(), 1);
        let EpisodeItem::Relation(relation) = &page.items[0] else {
            panic!("parent relation expected");
        };
        assert_eq!(relation.parent_run_id, id(last - 1));
        assert_eq!(relation.parent_snapshot_id, previous.snapshot_id);
        assert!(page.next_cursor.is_none());

        request.run_id = id(last + 1);
        request.as_of = context(last + 1).as_of;
        for collection in [EpisodeCollection::Timeline, EpisodeCollection::Relations] {
            request.collection = collection;
            assert_eq!(
                store.episode_page(&request).await.unwrap_err().code(),
                "capacity_exceeded",
                "10001 predecessors must still exceed the history budget"
            );
        }
        query_pool.close().await;
    }
}
