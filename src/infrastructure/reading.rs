use crate::{
    application::{
        error::{AppError, Result},
        reading::*,
    },
    domain::{
        error::DomainError,
        policy::{Policies, ReadContext, content_hash},
        record::NormalizedRecord,
        selection::{Revision, select},
    },
    infrastructure::facts::PgStore,
};
use sqlx::Row;
use uuid::Uuid;

impl InputRepository for PgStore {
    async fn load(&self, context: ReadContext) -> Result<CapturedInput> {
        context.validate()?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await?;
        let manifest =
            sqlx::query("SELECT policies,capture_scope,content_hash FROM dataset_manifest WHERE id=$1 AND sealed")
                .bind(context.data_version)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AppError::NotFound)?;
        let scope: serde_json::Value = manifest.try_get("capture_scope")?;
        let provenance = serde_json::from_value(scope["provenance"].clone()).map_err(|_| {
            DomainError::new(
                "invariant_violation",
                "provenance",
                "invalid dataset provenance",
            )
        })?;
        let dataset_hash = manifest.try_get("content_hash")?;
        let policies: Policies =
            serde_json::from_value(manifest.try_get("policies")?).map_err(|_| {
                DomainError::new(
                    "invariant_violation",
                    "policies",
                    "invalid persisted policies",
                )
            })?;
        policies.validate_context(&context)?;
        let mut revisions = Vec::new();
        let mut cursor = Uuid::nil();
        loop {
            let rows=sqlx::query("SELECT r.id,r.content_hash,r.normalized_evidence FROM dataset_member m JOIN fact_revision r ON r.id=m.revision_id WHERE m.dataset_id=$1 AND r.id>$2 ORDER BY r.id LIMIT 256")
                .bind(context.data_version).bind(cursor).fetch_all(&mut *tx).await?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                let id: Uuid = row.try_get("id")?;
                let record: NormalizedRecord =
                    serde_json::from_value(row.try_get("normalized_evidence")?).map_err(|_| {
                        DomainError::new(
                            "invariant_violation",
                            "record",
                            "invalid persisted record",
                        )
                    })?;
                record.validate()?;
                if content_hash(&record)? != row.try_get::<String, _>("content_hash")? {
                    return Err(DomainError::new(
                        "invariant_violation",
                        "content_hash",
                        "stored evidence hash mismatch",
                    )
                    .into());
                }
                revisions.push(Revision { id, record });
                cursor = id;
            }
        }
        let rows=sqlx::query("SELECT b.* FROM dataset_batch d JOIN ingestion_batch b ON b.id=d.batch_id WHERE d.dataset_id=$1 ORDER BY b.id").bind(context.data_version).fetch_all(&mut *tx).await?;
        let mut batches = Vec::new();
        for row in rows {
            batches.push(BatchEvidence {
                coverage_limitation: row.try_get("coverage_limitation")?,
                starts_traversal: row
                    .try_get::<serde_json::Value, _>("cursor_before")?
                    .is_null(),
                id: row.try_get("id")?,
                source: row.try_get("source")?,
                status: row.try_get("status")?,
                coverage_start: row.try_get("coverage_start")?,
                coverage_end: row.try_get("coverage_end")?,
                accepted: row.try_get("accepted")?,
                duplicate: row.try_get("duplicate")?,
                quarantined: row.try_get("quarantined")?,
                captured_at: row.try_get("captured_at")?,
                exhausted: row.try_get("exhausted")?,
            });
        }
        tx.commit().await?;
        let selection = select(revisions, &context, &policies)?;
        Ok(CapturedInput {
            provenance,
            dataset_hash,
            context,
            policies,
            selection,
            batches,
        })
    }
}
