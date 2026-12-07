//! Bounded ordinal pages transfer payloads only after checking their stored size.
use super::{facts::PgStore, state_runs::StoredStateSource};
use crate::{
    application::{error::Result, state_queries::*, state_runs::StateRepository},
    domain::{
        error::DomainError,
        state_inputs::{bounded_encoding, conflict},
        state_rules::{StateRules, ThemeState},
        state_tracking::{StateSnapshot, StateStatus},
        time::validate_timestamp,
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::de::DeserializeOwned;
use sqlx::Row;
use uuid::Uuid;

fn typed<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| conflict("state_page_content").into())
}

fn page_bytes(sizes: impl IntoIterator<Item = i64>) -> Result<()> {
    let capacity = || {
        DomainError::new(
            "capacity_exceeded",
            "state_page_bytes",
            "state page exceeds byte budget",
        )
    };
    let mut total = 0usize;
    for bytes in sizes {
        let bytes = usize::try_from(bytes).map_err(|_| capacity())?;
        total = total.checked_add(bytes).ok_or_else(capacity)?;
        if total > STATE_PAGE_BYTES {
            return Err(capacity().into());
        }
    }
    Ok(())
}

impl StateQueryRepository for PgStore {
    async fn state_page(&self, request: &StatePageRequest) -> Result<StatePage> {
        request.validate()?;
        let run = self.state_run(request.run_id).await?;
        let after = request.after_ordinal(&run)?;
        let start = after.map_or(0, |ordinal| ordinal + 1);
        let remaining = run.snapshots - start;
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        let run_meta = sqlx::query(
            "SELECT r.sources, j.request_payload#>>'{frozen_input,previous,content_hash}' AS prev_hash
             FROM theme_state_run r JOIN job j ON j.id=r.id WHERE r.id=$1",
        )
        .bind(run.id)
        .fetch_one(&mut *tx)
        .await?;
        let sources: Vec<StoredStateSource> = typed(run_meta.try_get("sources")?)?;
        let prev_window_hash: Option<String> = run_meta.try_get("prev_hash")?;

        let mut selected = sqlx::query(
            "SELECT s.ordinal,s.as_of,s.source_episode_run_id,s.episode_id,s.state,s.state_status,
                    s.changed_at,s.content_hash,octet_length(s.content::text)::bigint AS bytes,
                    e.session_date,e.as_of AS episode_as_of,e.content_hash AS episode_hash,
                    e.policy_hash AS episode_policy_hash,e.sealed AS episode_sealed,
                    (SELECT p.content_hash FROM theme_state_snapshot p
                     WHERE p.run_id=s.run_id AND p.ordinal=s.ordinal-1) AS prev_local_hash
             FROM theme_state_snapshot s
             JOIN episode_run e ON e.id=s.source_episode_run_id
             WHERE s.run_id=$1 AND s.ordinal>$2
             ORDER BY s.ordinal LIMIT $3",
        )
        .bind(run.id)
        .bind(after.map_or(-1, |ordinal| ordinal as i32))
        .bind((request.limit + 1) as i64)
        .fetch_all(&mut *tx)
        .await?;
        if selected.len() != remaining.min(request.limit + 1) {
            return Err(conflict("state_page_rows").into());
        }
        let has_more = selected.len() > request.limit;
        selected.truncate(request.limit);
        page_bytes(selected.iter().map(|row| row.get("bytes")))?;
        let ordinals = selected
            .iter()
            .map(|row| row.get::<i32, _>("ordinal"))
            .collect::<Vec<_>>();
        let rows = sqlx::query(
            "SELECT ordinal,content FROM theme_state_snapshot WHERE run_id=$1 AND ordinal=ANY($2) ORDER BY ordinal",
        )
        .bind(run.id)
        .bind(&ordinals)
        .fetch_all(&mut *tx)
        .await?;
        if rows.len() != selected.len() {
            return Err(conflict("state_page_rows").into());
        }
        let rules = StateRules::registered(&run.rule_version)?;
        let mut items = Vec::with_capacity(rows.len());
        for (index, (row, metadata)) in rows.into_iter().zip(selected).enumerate() {
            let ordinal = row.try_get::<i32, _>("ordinal")?;
            let src = sources
                .get(ordinal as usize)
                .ok_or_else(|| conflict("state_page_rows"))?;
            let snapshot: StateSnapshot = typed(row.try_get("content")?)?;
            snapshot.validate(&rules)?;
            validate_timestamp(snapshot.frame.as_of, "snapshot_as_of")?;
            validate_timestamp(snapshot.changed_at, "changed_at")?;
            let state: ThemeState = typed(serde_json::Value::String(metadata.try_get("state")?))?;
            let status: StateStatus =
                typed(serde_json::Value::String(metadata.try_get("state_status")?))?;
            let expected_prev_hash = if ordinal == 0 {
                prev_window_hash.clone()
            } else {
                metadata.try_get::<Option<String>, _>("prev_local_hash")?
            };
            if usize::try_from(ordinal).ok() != Some(start + index)
                || ordinal != metadata.try_get::<i32, _>("ordinal")?
                || snapshot.episode_id != run.episode_id
                || snapshot.episode_id != metadata.try_get::<String, _>("episode_id")?
                || snapshot.mode != run.mode
                || snapshot.provenance != run.provenance
                || snapshot.policy_hash != run.policy_hash
                || snapshot.rule_hash != run.rule_hash
                || snapshot.content_hash != metadata.try_get::<String, _>("content_hash")?
                || snapshot.previous_hash != expected_prev_hash
                || snapshot.state != state
                || snapshot.state_status != status
                || snapshot.changed_at != metadata.try_get::<DateTime<Utc>, _>("changed_at")?
                || snapshot.frame.as_of != metadata.try_get::<DateTime<Utc>, _>("as_of")?
                || snapshot.frame.as_of != src.as_of
                || snapshot.frame.as_of != metadata.try_get::<DateTime<Utc>, _>("episode_as_of")?
                || snapshot.frame.session_date
                    != metadata.try_get::<NaiveDate, _>("session_date")?
                || snapshot.frame.as_of < run.first_as_of
                || snapshot.frame.as_of > run.last_as_of
                || (ordinal == 0 && snapshot.frame.as_of != run.first_as_of)
                || (start + index + 1 == run.snapshots && snapshot.frame.as_of != run.last_as_of)
                || metadata.try_get::<Uuid, _>("source_episode_run_id")? != src.episode_run_id
                || metadata.try_get::<String, _>("episode_hash")? != src.episode_hash
                || metadata.try_get::<String, _>("episode_policy_hash")? != run.policy_hash
                || !metadata.try_get::<bool, _>("episode_sealed")?
            {
                return Err(conflict("state_page_snapshot").into());
            }
            items.push((start + index, snapshot));
        }
        let page = StatePage::new(request, run, items, has_more)?;
        bounded_encoding(&page, STATE_PAGE_BYTES)?;
        tx.commit().await?;
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_payload_budget_accepts_exact_boundary_and_rejects_overflow() {
        page_bytes([STATE_PAGE_BYTES as i64]).unwrap();
        page_bytes([64 * 1024 * 1024, 64 * 1024 * 1024]).unwrap();
        for sizes in [
            vec![-1],
            vec![STATE_PAGE_BYTES as i64, 1],
            vec![i64::MAX, i64::MAX],
        ] {
            assert_eq!(page_bytes(sizes).unwrap_err().code(), "capacity_exceeded");
        }
    }
}
