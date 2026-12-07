use crate::{
    application::{
        error::{AppError, Result},
        ingestion::{BatchRepository, ImportPage, IngestError, IngestResult},
    },
    domain::error::DomainError,
    infrastructure::facts::{PgStore, persist_common},
};
use sqlx::Acquire;
use uuid::Uuid;

impl BatchRepository for PgStore {
    async fn ingest_page(&self, page: ImportPage) -> Result<IngestResult> {
        page.validate_bounds()?;
        if page.records.is_empty() && page.source.starts_with("TEST.") != self.allow_synthetic {
            return Err(DomainError::invalid(
                "source",
                "source namespace must match explicit fixture mode",
            )
            .into());
        }
        if self.allow_synthetic && page.observed_at.is_none() {
            return Err(DomainError::invalid(
                "observed_at",
                "fixture batch requires an explicit clock",
            )
            .into());
        }
        if page.collection_error.as_ref().is_some_and(|e| {
            !matches!(
                e.as_str(),
                "transport"
                    | "rate_limited"
                    | "capability_missing"
                    | "capacity_exceeded"
                    | "invalid_schema"
            )
        }) {
            return Err(DomainError::invalid("collection_error", "unsupported error code").into());
        }
        let batch_id = Uuid::new_v4();
        let mut result = IngestResult {
            batch_id,
            exhausted: page.exhausted,
            coverage_limitation: page.coverage_limitation.clone(),
            revision_ids: vec![],
            accepted: 0,
            duplicate: 0,
            quarantined: 0,
            status: "complete".into(),
            errors: vec![],
            checkpoint: page.next_cursor.clone(),
        };
        let mut quarantine_items = Vec::new();
        let mut tx = self.pool.begin().await?;
        let validation = page
            .validate_cursor()
            .and_then(|()| match &page.collection_error {
                Some(code) => Err(DomainError::new(code, "source", "source collection failed")),
                None => Ok(()),
            });
        if let Err(e) = validation {
            result.exhausted = false;
            result.status = "failed".into();
            result.checkpoint = page.cursor.clone();
            result.errors.push(IngestError {
                retryable: matches!(e.code.as_str(), "transport" | "rate_limited"),
                code: e.code,
                source: page.source.clone(),
                batch_id,
                record_key: None,
                field: e.field,
                reason: e.reason,
            });
        } else {
            for (ordinal, raw) in page.records.iter().enumerate() {
                let parsed = crate::application::decoding::decode_record(raw);
                let record_key = parsed.as_ref().ok().map(|v| v.logical_fact_id.clone());
                let mut unit = tx.begin().await?;
                let stored = match parsed {
                    Ok(record) => {
                        if record.source != page.source {
                            Err(
                                DomainError::invalid("source", "record source differs from page")
                                    .into(),
                            )
                        } else if let Err(e) = self.validate_provenance(&record) {
                            Err(e)
                        } else {
                            persist_common(&mut unit, record).await
                        }
                    }
                    Err(error) => Err(error.into()),
                };
                match stored {
                    Ok(stored) => {
                        unit.commit().await?;
                        result.revision_ids.push(stored.revision_id);
                        if stored.duplicate {
                            result.duplicate += 1;
                        } else {
                            result.accepted += 1;
                        }
                    }
                    Err(AppError::Domain(error)) => {
                        unit.rollback().await?;
                        quarantine_items.push(serde_json::json!({
                            "ordinal": ordinal,
                            "code": error.code,
                            "field": error.field,
                            "reason": error.reason,
                            "raw_record": raw.to_string(),
                        }));
                        result.quarantined += 1;
                        result.errors.push(IngestError {
                            code: error.code,
                            retryable: false,
                            source: page.source.clone(),
                            batch_id,
                            record_key,
                            field: error.field,
                            reason: error.reason,
                        });
                    }
                    Err(error) => return Err(error),
                }
            }
            if result.quarantined > 0 || !page.exhausted || page.coverage_limitation.is_some() {
                result.status = "partial".into();
            }
        }
        let captured_at = if self.allow_synthetic {
            page.observed_at.expect("checked fixture clock")
        } else {
            sqlx::query_scalar("SELECT clock_timestamp()")
                .fetch_one(&mut *tx)
                .await?
        };
        sqlx::query(
            "INSERT INTO ingestion_batch(
                id,source,cursor_before,cursor_after,exhausted,coverage_start,coverage_end,
                status,accepted,duplicate,quarantined,error_code,captured_at,coverage_limitation,
                revision_ids,quarantine_items
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)",
        )
        .bind(batch_id)
        .bind(&page.source)
        .bind(serde_json::to_value(&page.cursor).unwrap())
        .bind(serde_json::to_value(&result.checkpoint).unwrap())
        .bind(result.exhausted)
        .bind(page.coverage_start)
        .bind(page.coverage_end)
        .bind(&result.status)
        .bind(result.accepted as i32)
        .bind(result.duplicate as i32)
        .bind(result.quarantined as i32)
        .bind(result.errors.first().map(|e| e.code.as_str()))
        .bind(captured_at)
        .bind(&page.coverage_limitation)
        .bind(&result.revision_ids)
        .bind(serde_json::Value::Array(quarantine_items))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(result)
    }
}
