use crate::{
    application::{
        error::{AppError, Result},
        queries::*,
    },
    domain::error::DomainError,
    infrastructure::{facts::PgStore, jobs::decode_job},
};
use sqlx::Row;
use uuid::Uuid;

fn snapshot_view(row: sqlx::postgres::PgRow) -> Result<SnapshotView> {
    let input = serde_json::from_value(row.try_get("content")?).map_err(|_| {
        DomainError::new("invariant_violation", "snapshot", "invalid stored snapshot")
    })?;
    let snapshot = crate::domain::snapshot::Snapshot {
        content_hash: row.try_get("content_hash")?,
        content: input,
    };
    snapshot.validate()?;
    let at = row.try_get("as_of")?;
    if snapshot.content.read_context.as_of != at {
        return Err(DomainError::new(
            "invariant_violation",
            "as_of",
            "stored snapshot time mismatch",
        )
        .into());
    }
    Ok(SnapshotView {
        as_of: at,
        content_hash: snapshot.content_hash,
        input: snapshot.content,
    })
}

impl QueryRepository for PgStore {
    async fn quality(&self, query: QualityQuery) -> Result<QualityView> {
        crate::domain::time::validate_timestamp(query.as_of, "as_of")?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let version: Uuid =
            sqlx::query_scalar("SELECT manifest_id FROM job WHERE id=$1 AND kind='replay'")
                .bind(query.run_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AppError::NotFound)?;
        if query.data_version != version {
            return Err(DomainError::new(
                "context_conflict",
                "data_version",
                "version differs from frozen run",
            )
            .into());
        }
        let row = sqlx::query(
            "SELECT as_of,content_hash,content FROM job_unit_receipt
             WHERE job_id=$1 AND unit_kind='input_snapshot' AND as_of=$2",
        )
        .bind(query.run_id)
        .bind(query.as_of)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
        let snapshot = snapshot_view(row)?;
        tx.commit().await?;
        Ok(QualityView {
            run_id: query.run_id,
            content_hash: snapshot.content_hash,
            context: snapshot.input.read_context,
            report: snapshot.input.quality,
        })
    }
    async fn snapshots(&self, id: Uuid, query: SnapshotsQuery) -> Result<SnapshotPage> {
        crate::domain::time::validate_timestamp(query.as_of, "as_of")?;
        if !(1..=100).contains(&query.limit) {
            return Err(DomainError::invalid("limit", "expected 1..100").into());
        }
        let cursor = query
            .cursor
            .as_deref()
            .map(SnapshotCursor::decode)
            .transpose()?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let data_version: Uuid =
            sqlx::query_scalar("SELECT manifest_id FROM job WHERE id=$1 AND kind='replay'")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AppError::NotFound)?;
        if query.data_version.is_some_and(|v| v != data_version) {
            return Err(DomainError::new(
                "context_conflict",
                "data_version",
                "version differs from frozen run",
            )
            .into());
        }
        let (visible_through, after) = if let Some(cursor) = cursor {
            if cursor.run_id != id
                || cursor.data_version != data_version
                || cursor.as_of != query.as_of
                || cursor.after > cursor.visible_through
                || cursor.visible_through > query.as_of
            {
                return Err(DomainError::new(
                    "context_conflict",
                    "cursor",
                    "cursor belongs to a different historical query",
                )
                .into());
            }
            (Some(cursor.visible_through), Some(cursor.after))
        } else {
            let upper: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
                "SELECT max(as_of) FROM job_unit_receipt
                 WHERE job_id=$1 AND unit_kind='input_snapshot' AND as_of<=$2",
            )
            .bind(id)
            .bind(query.as_of)
            .fetch_one(&mut *tx)
            .await?;
            (upper, None)
        };
        let rows = sqlx::query(
            "SELECT as_of,content_hash,content FROM job_unit_receipt
             WHERE job_id=$1 AND unit_kind='input_snapshot' AND as_of<=$2
               AND ($3::timestamptz IS NULL OR as_of>$3)
             ORDER BY as_of LIMIT $4",
        )
        .bind(id)
        .bind(visible_through)
        .bind(after)
        .bind(i32::from(query.limit) + 1)
        .fetch_all(&mut *tx)
        .await?;
        let mut items = rows
            .into_iter()
            .map(snapshot_view)
            .collect::<Result<Vec<_>>>()?;
        let next_cursor = if items.len() > usize::from(query.limit) {
            items.truncate(usize::from(query.limit));
            Some(
                SnapshotCursor {
                    run_id: id,
                    as_of: query.as_of,
                    data_version,
                    visible_through: visible_through.expect("nonempty set"),
                    after: items.last().expect("nonempty page").as_of,
                }
                .encode(),
            )
        } else {
            None
        };
        tx.commit().await?;
        Ok(SnapshotPage {
            run_id: id,
            as_of: query.as_of,
            data_version,
            visible_through,
            items,
            next_cursor,
        })
    }
    async fn job_status(&self, id: Uuid) -> Result<JobStatus> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query("SELECT * FROM job WHERE id=$1 AND kind='replay'")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AppError::NotFound)?;
        let created_at = row.try_get("created_at")?;
        let job = decode_job(row)?;
        let rows = sqlx::query(
            "SELECT started_at,ended_at,outcome,error_code FROM job_attempt
             WHERE job_id=$1 ORDER BY generation LIMIT 10",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        let mut attempts = Vec::new();
        for (index, row) in rows.into_iter().enumerate() {
            attempts.push(AttemptView {
                attempt: index as u32 + 1,
                started_at: row.try_get("started_at")?,
                ended_at: row.try_get("ended_at")?,
                outcome: row.try_get("outcome")?,
                error_code: row.try_get("error_code")?,
            });
        }
        let quality_summary = job
            .quality_summary
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| {
                DomainError::new(
                    "invariant_violation",
                    "quality_summary",
                    "invalid stored summary",
                )
            })?;
        tx.commit().await?;
        Ok(JobStatus {
            run_id: id,
            state: job.state,
            checkpoint: job.checkpoint,
            tick_count: job.tick_count,
            attempt_count: job.attempt_count,
            created_at,
            deadline_at: job.deadline_at,
            last_error: job.last_error,
            empty_result: job.empty_result,
            quality_summary,
            context: job.frozen.request.context,
            range_start: job.frozen.request.range_start,
            range_end: job.frozen.request.range_end,
            build_fingerprint: job.frozen.build_fingerprint,
            attempts,
        })
    }
}
