//! Verify bounded window storage before reading the immutable, bounded result.
use super::facts::PgStore;
use crate::{
    application::{
        error::Result,
        outcome_queries::{
            OUTCOME_PAGE_BYTES, OutcomePage, OutcomePageRequest, OutcomeQueryRepository,
        },
        outcome_runs::{OutcomeRepository, OutcomeRun, read_outcome},
    },
    domain::{
        episode_contract::digest, error::DomainError, outcome_plan::conflict,
        outcome_result::OutcomeResult, outcome_rules::OutcomeRules, policy::content_hash,
        state_inputs::bounded_encoding,
    },
};
use sqlx::Row;

const WINDOW_BYTES: i64 = 16 * 1024 * 1024;

fn page_bytes(sizes: impl IntoIterator<Item = i64>) -> Result<()> {
    let capacity = || {
        DomainError::new(
            "capacity_exceeded",
            "outcome_page_bytes",
            "outcome page exceeds byte budget",
        )
    };
    let mut total = 0usize;
    for bytes in sizes {
        let bytes = usize::try_from(bytes).map_err(|_| capacity())?;
        total = total.checked_add(bytes).ok_or_else(capacity)?;
        if total > OUTCOME_PAGE_BYTES {
            return Err(capacity().into());
        }
    }
    Ok(())
}

fn inventory(count: i64, first: Option<i32>, last: Option<i32>) -> Result<()> {
    if count != 4 || first != Some(0) || last != Some(3) {
        return Err(conflict("outcome_page_inventory").into());
    }
    Ok(())
}

struct WindowMetadata {
    ordinal: usize,
    horizon: usize,
    hash: String,
    bytes: i64,
    matches_result: bool,
}

fn selected_rows(rows: &[WindowMetadata], start: usize, limit: usize) -> Result<bool> {
    let horizons = OutcomeRules::baseline().horizons;
    let remaining = horizons
        .len()
        .checked_sub(start)
        .ok_or_else(|| conflict("outcome_page_rows"))?;
    if rows.len() != remaining.min(limit + 1)
        || rows.iter().enumerate().any(|(index, row)| {
            row.ordinal != start + index
                || horizons.get(row.ordinal) != Some(&row.horizon)
                || !digest(&row.hash)
                || !row.matches_result
        })
    {
        return Err(conflict("outcome_page_rows").into());
    }
    if rows
        .iter()
        .any(|row| !(0..=WINDOW_BYTES).contains(&row.bytes))
    {
        return Err(DomainError::new(
            "capacity_exceeded",
            "outcome_window_bytes",
            "stored outcome window exceeds byte budget",
        )
        .into());
    }
    page_bytes(rows.iter().map(|row| row.bytes))?;
    Ok(remaining > limit)
}

fn result_context(run: &OutcomeRun, result: &OutcomeResult) -> Result<()> {
    let rules = OutcomeRules::baseline();
    bounded_encoding(result, rules.maximum_output_bytes)?;
    result.plan.validate(&rules)?;
    if Some(result.content_hash.as_str()) != run.content_hash.as_deref()
        || result.plan.content_hash != run.plan_hash
        || result.plan.candidate.episode_id != run.episode_id
        || result.plan.candidate.mode != run.mode
        || result.plan.candidate.provenance != run.provenance
        || result.input_hash != run.input_hash
        || result.rule_hash != run.rule_hash
        || result.rule_version != run.rule_version
        || result.evaluation_as_of != run.evaluation_as_of
        || result.version.visible_from != run.visible_from
        || result.version.knowledge_floor() != run.correction_floor
        || result.version.kind != run.revision_kind
        || result.version.previous.as_ref().map(|p| p.run_id) != run.previous_run_id
        || result.returns.windows.len() != rules.horizons.len()
        || result
            .returns
            .windows
            .iter()
            .zip(&rules.horizons)
            .enumerate()
            .any(|(ordinal, (window, horizon))| {
                window.clock.horizon != *horizon
                    || window.clock.evaluation_as_of != run.evaluation_as_of
                    || window.clock.planned_anchor_at != result.plan.anchor.planned_close_at
                    || window.clock.window_end != result.plan.windows[ordinal].window_end
            })
    {
        return Err(conflict("outcome_page_result").into());
    }
    Ok(())
}

impl OutcomeQueryRepository for PgStore {
    async fn outcome_page(&self, request: &OutcomePageRequest) -> Result<OutcomePage> {
        request.validate()?;
        let run = read_outcome(self, request.run_id, request.as_of).await?;
        let after = request.after_ordinal(&run)?;
        let start = after.map_or(0, |ordinal| ordinal + 1);
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        // PK(run_id, ordinal) plus these global bounds proves the complete four
        // rows even when a cursor skips the damaged position or reaches the end.
        let counts = sqlx::query(
            "SELECT count(*) AS rows,min(ordinal) AS first,max(ordinal) AS last FROM outcome_window WHERE run_id=$1",
        )
        .bind(run.id)
        .fetch_one(&mut *tx)
        .await?;
        inventory(
            counts.try_get("rows")?,
            counts.try_get("first")?,
            counts.try_get("last")?,
        )?;
        // Compare in PostgreSQL, without transferring a second copy of window
        // JSON alongside the full result. Lookahead is bounded and verified too.
        let metadata = sqlx::query(
            "SELECT w.ordinal,w.horizon,w.content_hash,octet_length(w.content::text)::bigint AS bytes,
                    w.content IS NOT DISTINCT FROM (r.result#>'{returns,windows}'->w.ordinal) AS matches_result
             FROM outcome_window w JOIN outcome_run r ON r.id=w.run_id
             WHERE w.run_id=$1 AND r.sealed AND w.ordinal>$2 ORDER BY w.ordinal LIMIT $3",
        )
        .bind(run.id)
        .bind(after.map_or(-1, |ordinal| ordinal as i32))
        .bind((request.limit + 1) as i64)
        .fetch_all(&mut *tx)
        .await?;
        let rows = metadata
            .into_iter()
            .map(|row| {
                Ok(WindowMetadata {
                    ordinal: usize::try_from(row.try_get::<i32, _>("ordinal")?)
                        .map_err(|_| conflict("outcome_page_ordinal"))?,
                    horizon: usize::try_from(row.try_get::<i32, _>("horizon")?)
                        .map_err(|_| conflict("outcome_page_horizon"))?,
                    hash: row.try_get("content_hash")?,
                    bytes: row.try_get("bytes")?,
                    matches_result: row.try_get("matches_result")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let has_more = selected_rows(&rows, start, request.limit)?;
        tx.commit().await?;
        // Sealed runs and children are immutable. Release the transaction before
        // using the existing repository so a one-connection pool also works.
        let result = self.outcome_result(run.id).await?;
        result_context(&run, &result)?;
        for row in &rows {
            if content_hash(&result.returns.windows[row.ordinal])? != row.hash {
                return Err(conflict("outcome_page_window_hash").into());
            }
        }
        let items = rows
            .into_iter()
            .take(request.limit)
            .map(|row| Ok((row.ordinal, result.window_at(row.horizon, request.as_of)?)))
            .collect::<Result<Vec<_>>>()?;
        let page = OutcomePage::new(request, run, items, has_more)?;
        bounded_encoding(&page, OUTCOME_PAGE_BYTES)?;
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(ordinal: usize) -> WindowMetadata {
        WindowMetadata {
            ordinal,
            horizon: [1, 3, 5, 10][ordinal],
            hash: "a".repeat(64),
            bytes: 100,
            matches_result: true,
        }
    }

    #[test]
    fn missing_windows_and_lookahead_gaps_cannot_become_successful_short_pages() {
        inventory(4, Some(0), Some(3)).unwrap();
        for (count, first, last) in [
            (3, Some(0), Some(3)),
            (4, Some(0), Some(4)),
            (0, None, None),
        ] {
            assert!(inventory(count, first, last).is_err());
        }
        assert!(selected_rows(&[row(0), row(1)], 0, 1).unwrap());
        assert!(selected_rows(&[row(0)], 0, 1).is_err());
        assert!(selected_rows(&[row(0), row(2)], 0, 1).is_err());
        assert!(!selected_rows(&[row(3)], 3, 1).unwrap());
        assert!(!selected_rows(&[], 4, 1).unwrap());
        let mut mismatched = row(0);
        mismatched.matches_result = false;
        assert!(selected_rows(&[mismatched, row(1)], 0, 1).is_err());
    }

    #[test]
    fn payload_budgets_reject_negative_sizes_overflow_and_oversized_windows() {
        page_bytes([OUTCOME_PAGE_BYTES as i64]).unwrap();
        for sizes in [
            vec![-1],
            vec![OUTCOME_PAGE_BYTES as i64, 1],
            vec![i64::MAX, i64::MAX],
        ] {
            assert_eq!(page_bytes(sizes).unwrap_err().code(), "capacity_exceeded");
        }
        let mut oversized = row(3);
        oversized.bytes = WINDOW_BYTES + 1;
        assert_eq!(
            selected_rows(&[oversized], 3, 1).unwrap_err().code(),
            "capacity_exceeded"
        );
    }
}
