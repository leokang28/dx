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
        let manifest = sqlx::query(
            "SELECT policies,capture_scope,content_hash,member_ids,batch_ids
             FROM dataset_manifest WHERE id=$1 AND sealed",
        )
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
        let member_ids: Vec<Uuid> = manifest.try_get("member_ids")?;
        let batch_ids: Vec<Uuid> = manifest.try_get("batch_ids")?;

        let mut revisions = Vec::with_capacity(member_ids.len());
        for chunk in member_ids.chunks(256) {
            let rows = sqlx::query(
                "SELECT id,content_hash,normalized_evidence
                 FROM fact_version WHERE id = ANY($1) ORDER BY id",
            )
            .bind(chunk)
            .fetch_all(&mut *tx)
            .await?;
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
            }
        }
        revisions.sort_by_key(|r| r.id);

        let rows = sqlx::query("SELECT * FROM ingestion_batch WHERE id = ANY($1) ORDER BY id")
            .bind(&batch_ids)
            .fetch_all(&mut *tx)
            .await?;
        let mut batches = Vec::with_capacity(rows.len());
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
