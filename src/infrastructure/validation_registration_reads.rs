//! One read-only snapshot; compare complete relational bodies in PostgreSQL, without
//! transferring a second copy of the already admitted original preparation document.
use super::{facts::PgStore, m1_jobs, research_batch_reads::limits};
use crate::{
    application::{
        comparison_summary_preparation::budget,
        error::{AppError, Result},
        history_inputs::capacity,
        validation_preparation_document::{
            ValidationPreparationDocument, ValidationPreparationDocumentIdentity,
        },
        validation_registered_sources::RegistrationSourceCheck,
        validation_registration::{
            ValidationRegistration, ValidationRegistrationQuery, ValidationRegistrationRepository,
            ValidationRegistrationRequest, ValidationReservedChild,
        },
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use sqlx::{Postgres, Row, Transaction};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[path = "validation_registration_inventory.rs"]
mod inventory;
const SCRATCH: usize = 64 * 1024;

impl ValidationRegistrationRepository for PgStore {
    async fn create_validation_job(
        &self,
        query: ValidationRegistrationRequest<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationRegistration> {
        super::validation_registration_writes::create(self, query, check).await
    }

    async fn validation_registration(
        &self,
        query: ValidationRegistrationQuery,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationRegistration> {
        if query.timeout_seconds == 0 || query.timeout_seconds > 300 {
            return Err(conflict("validation_registration_timeout").into());
        }
        let deadline = Instant::now() + Duration::from_secs(query.timeout_seconds.into());
        let bounded = || {
            check()?;
            if Instant::now() < deadline {
                Ok(())
            } else {
                Err(AppError::WorkTimeout)
            }
        };
        let read = read(self, query, &bounded);
        tokio::pin!(read);
        let mut cancellation = tokio::time::interval(Duration::from_millis(25));
        cancellation.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                result = &mut read => return result,
                _ = cancellation.tick() => bounded()?,
            }
        }
    }
}

fn count(value: i64) -> Result<usize> {
    usize::try_from(value).map_err(|_| capacity("validation_registration_bytes").into())
}
fn admit(query: &ValidationRegistrationQuery) -> Result<()> {
    let rules = ValidationRules::baseline();
    budget(rules.maximum_frozen_bytes, &[query.reserved_bytes, SCRATCH])?;
    budget(rules.maximum_source_bytes, &[query.previous_source_bytes])?;
    budget(rules.maximum_visits, &[query.previous_visits, 1])?;
    Ok(())
}
async fn read(
    store: &PgStore,
    query: ValidationRegistrationQuery,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationRegistration> {
    check()?;
    admit(&query)?;
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let original = read_in(&mut tx, query, check).await?;
    check()?;
    tx.commit().await?;
    check()?;
    Ok(original)
}

/// Reuse the complete original verification inside the caller's physical snapshot.
/// The caller owns the deadline and cumulative prefix; this function never commits it.
pub(super) async fn read_in(
    tx: &mut Transaction<'_, Postgres>,
    query: ValidationRegistrationQuery,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationRegistration> {
    check()?;
    admit(&query)?;
    let rules = ValidationRules::baseline();
    let id = query.job_id;
    let sizes = sqlx::query("SELECT octet_length((to_jsonb(j)-'owner_token')::text)::bigint AS job_bytes, octet_length(p.content::text)::bigint AS body_bytes, p.job_id AS preparation_id, jsonb_array_length(p.content->'sources') AS sources, jsonb_array_length(p.content#>'{request,manifest,scenarios}') AS scenarios, p.source_mode='registered_run' AS registered, (SELECT coalesce(sum(octet_length(to_jsonb(c)::text)),0)::bigint FROM (SELECT source_ordinal,kind,intent_key,build_fingerprint,reserved_at FROM validation_child_reservation WHERE job_id=j.id) c) AS child_bytes FROM m1_job j LEFT JOIN validation_preparation p ON p.job_id=j.id WHERE j.id=$1")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    if sizes
        .try_get::<Option<Uuid>, _>("preparation_id")?
        .is_none()
    {
        return Err(conflict("validation_registration_missing_preparation").into());
    }
    let job_bytes = count(sizes.try_get("job_bytes")?)?;
    let body_bytes = count(sizes.try_get("body_bytes")?)?;
    let child_bytes = count(sizes.try_get("child_bytes")?)?;
    let sources = count(i64::from(sizes.try_get::<i32, _>("sources")?))?;
    let scenarios = count(i64::from(sizes.try_get::<i32, _>("scenarios")?))?;
    if sources == 0 || sources > scenarios || scenarios > rules.maximum_scenarios {
        return Err(conflict("validation_registration_inventory").into());
    }
    let children = if sizes.try_get::<bool, _>("registered")? {
        sources * 2
    } else {
        0
    };
    let visits = budget(
        rules.maximum_visits,
        &[
            query.previous_visits,
            3,
            sources,
            sources + 1,
            children,
            scenarios,
        ],
    )?;
    drop(sizes);
    let reserved = budget(
        rules.maximum_frozen_bytes,
        &[
            query.reserved_bytes,
            job_bytes,
            job_bytes,
            job_bytes,
            job_bytes,
            job_bytes,
            job_bytes,
            SCRATCH,
            child_bytes,
            child_bytes,
            child_bytes,
            child_bytes,
            child_bytes,
            child_bytes,
        ],
    )?;
    ValidationPreparationDocument::admit_text(body_bytes, reserved)?;
    // The SQLx receive buffer can outlive the returned String while this snapshot owns
    // the connection. Keep its growth allowance live through complete verification.
    let decode_reserved = budget(
        rules.maximum_frozen_bytes,
        &[reserved, body_bytes, body_bytes],
    )?;
    let source_bytes = budget(
        rules.maximum_source_bytes,
        &[
            query.previous_source_bytes,
            body_bytes,
            job_bytes,
            child_bytes,
        ],
    )?;
    // Only bounded scalars and the separately admitted job data cross the driver here.
    let row = sqlx::query("SELECT j.id,j.kind,j.manifest_id,j.state,j.checkpoint,j.total_units,j.generation,j.attempt_count,j.retry,j.build_fingerprint,j.deadline_at,j.last_error,j.created_at,p.recorded_at,p.storage_version,p.source_mode,p.content_hash,p.canonical_bytes,i.protocol_hash,i.plan_hash FROM m1_job j JOIN validation_intent i ON i.job_id=j.id JOIN validation_preparation p ON p.job_id=j.id WHERE j.id=$1")
        .bind(id).fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("validation_registration_header"))?;
    let build: String = row.try_get("build_fingerprint")?;
    let protocol: String = row.try_get("protocol_hash")?;
    let plan: String = row.try_get("plan_hash")?;
    let root: String = row.try_get("content_hash")?;
    let version: String = row.try_get("storage_version")?;
    let mode: String = row.try_get("source_mode")?;
    let canonical = count(i64::from(row.try_get::<i32, _>("canonical_bytes")?))?;
    let at = row.try_get("created_at")?;
    let prepared_at = row.try_get("recorded_at")?;
    check()?;
    let content: String =
        sqlx::query_scalar("SELECT content::text FROM validation_preparation WHERE job_id=$1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
    if content.len() != body_bytes {
        return Err(conflict("validation_registration_bytes").into());
    }
    let document = ValidationPreparationDocument::decode(
        content,
        ValidationPreparationDocumentIdentity {
            storage_version: &version,
            source_mode: &mode,
            content_hash: &root,
            canonical_bytes: canonical,
            protocol_hash: &protocol,
            plan_hash: &plan,
            build_fingerprint: &build,
        },
        decode_reserved,
        check,
    )?;
    if document.parent().total_stages() != sources + 1
        || document.parent().scenarios().len() != scenarios
    {
        return Err(conflict("validation_registration_inventory").into());
    }
    for sql in inventory::CHECKS {
        check()?;
        require(tx, id, sql).await?;
    }
    let rows = sqlx::query("SELECT source_ordinal,kind,intent_key,build_fingerprint,reserved_at FROM validation_child_reservation WHERE job_id=$1 ORDER BY source_ordinal,kind LIMIT 33")
        .bind(id).fetch_all(&mut **tx).await?;
    if rows.len() != children {
        return Err(conflict("validation_registration_children").into());
    }
    let mut children = Vec::with_capacity(rows.len());
    for row in rows {
        check()?;
        children.push(ValidationReservedChild {
            source_ordinal: count(i64::from(row.try_get::<i32, _>("source_ordinal")?))?,
            kind: row.try_get("kind")?,
            intent_key: row.try_get("intent_key")?,
            build_fingerprint: row.try_get("build_fingerprint")?,
            reserved_at: row.try_get("reserved_at")?,
        });
    }
    let job = m1_jobs::decode(row)?;
    if job.kind != "research_validation"
        || job.build_fingerprint != document.parent().build_fingerprint()
        || job.total_units != document.parent().total_stages()
        || job.retry != document.request().retry
        || prepared_at < at
    {
        return Err(conflict("validation_registration_job").into());
    }
    let retained = budget(
        rules.maximum_frozen_bytes,
        &[
            document.retained_bytes(),
            job_bytes,
            job_bytes,
            child_bytes,
            child_bytes,
            SCRATCH,
        ],
    )?;
    budget(
        rules.maximum_frozen_bytes,
        &[query.reserved_bytes, retained],
    )?;
    check()?;
    Ok(ValidationRegistration {
        job,
        registered_at: at,
        prepared_at,
        document,
        children,
        retained,
        source_bytes,
        visits,
    })
}
async fn require(tx: &mut Transaction<'_, Postgres>, id: Uuid, sql: &'static str) -> Result<()> {
    let valid: bool = sqlx::query_scalar(sql)
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    if valid {
        Ok(())
    } else {
        Err(conflict("validation_registration_inventory").into())
    }
}
