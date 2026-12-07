//! Complete source preparation outside locks; one atomic immutable registration transaction.
use super::{facts::PgStore, research_batch_reads::limits};
use crate::{
    application::{
        comparison_samples::size,
        comparison_summary_preparation::budget,
        error::{AppError, Result},
        validation_manifest::ValidationScenarioKind,
        validation_preparation_encoding::{
            VALIDATION_PREPARATION_STORAGE_VERSION, ValidationPreparationEncoding,
            ValidationPreparedSources,
        },
        validation_registered_sources::{
            RegistrationSourceCheck, ValidationRegisteredSourceQuery,
            ValidationRegisteredSourceRepository,
        },
        validation_registration::{
            ValidationRegistration, ValidationRegistrationQuery, ValidationRegistrationRepository,
            ValidationRegistrationRequest,
        },
        validation_retrospective_sources::{
            ValidationRetrospectiveSourceQuery, prepare_validation_retrospective_sources,
        },
        validation_sources::ValidationSourceSelection,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use sqlx::Row;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[path = "validation_registration_inserts.rs"]
mod inserts;
const SCRATCH: usize = 64 * 1024;

pub(super) async fn create(
    store: &PgStore,
    query: ValidationRegistrationRequest<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationRegistration> {
    check()?;
    query.request.retry.validate()?;
    let deadline =
        Instant::now() + Duration::from_secs(query.request.retry.unit_timeout_seconds.into());
    let bounded = || {
        check()?;
        if Instant::now() < deadline {
            Ok(())
        } else {
            Err(AppError::WorkTimeout)
        }
    };
    let work = create_bounded(store, query, &bounded);
    tokio::pin!(work);
    let mut cancellation = tokio::time::interval(Duration::from_millis(25));
    cancellation.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            result = &mut work => return result,
            _ = cancellation.tick() => bounded()?,
        }
    }
}

async fn create_bounded(
    store: &PgStore,
    query: ValidationRegistrationRequest<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationRegistration> {
    check()?;
    let rules = ValidationRules::baseline();
    let input_bytes = size(query.request, rules.maximum_request_bytes)?;
    let reserved = budget(
        rules.maximum_frozen_bytes,
        &[
            query.reserved_bytes,
            input_bytes,
            input_bytes,
            input_bytes,
            input_bytes,
            input_bytes,
            input_bytes,
            SCRATCH,
        ],
    )?;
    budget(rules.maximum_source_bytes, &[query.previous_source_bytes])?;
    let visits = budget(rules.maximum_visits, &[query.previous_visits, 1])?;
    let hash = query.request.content_hash(crate::BUILD_FINGERPRINT)?;
    check()?;
    if let Some(row) = sqlx::query("SELECT id,kind,request_hash FROM m1_job WHERE intent_key=$1")
        .bind(&query.request.intent_key)
        .fetch_optional(&store.pool)
        .await?
    {
        if row.try_get::<String, _>("kind")? != "research_validation"
            || row.try_get::<String, _>("request_hash")? != hash
        {
            return Err(conflict("validation_protocol_identity").into());
        }
        return restore(
            store,
            &query,
            row.try_get("id")?,
            reserved,
            query.previous_source_bytes,
            visits,
            check,
        )
        .await;
    }

    // Source readers also count the borrowed request. Reserve all remaining normalization
    // workspace here; completed preparations are released as soon as encoding finishes.
    let (input, source_bytes, visits) = if query.request.manifest.scenarios.iter().any(|s| matches!(&s.evaluation,
        ValidationScenarioKind::Main { source } if matches!(source.as_ref(), ValidationSourceSelection::RegisteredRun { .. }))) {
        let prepared = store.validation_registered_sources(ValidationRegisteredSourceQuery {
            request: query.request, reserved_bytes: reserved - input_bytes,
            previous_source_bytes: query.previous_source_bytes, previous_visits: visits,
        }, check).await?;
        (ValidationPreparationEncoding::new(ValidationPreparedSources::Registered(&prepared), reserved, check)?,
            prepared.source_bytes_used(), prepared.reference_visits())
    } else {
        let prepared = prepare_validation_retrospective_sources(store, ValidationRetrospectiveSourceQuery {
            request: query.request, reserved_bytes: reserved - input_bytes,
            previous_source_bytes: query.previous_source_bytes, previous_visits: visits,
        }, check).await?;
        (ValidationPreparationEncoding::new(ValidationPreparedSources::Retrospective(&prepared), reserved, check)?,
            prepared.source_bytes_used(), prepared.reference_visits())
    };
    if input.protocol_hash() != hash {
        return Err(conflict("validation_registration_preparation").into());
    }
    // SQLx encodes arguments into a Vec, then copies them into the connection Vec.
    // Both can retain growth capacity: original + two independent double-size buffers.
    budget(
        rules.maximum_frozen_bytes,
        &[
            reserved,
            input.retained_bytes(),
            input.retained_bytes(),
            input.retained_bytes(),
            input.retained_bytes(),
            input.retained_bytes(),
        ],
    )?;
    check()?;
    let mut tx = store.pool.begin().await?;
    limits(&mut tx).await?;
    let inserted: Option<Uuid> = sqlx::query_scalar("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) VALUES($1,'research_validation',$2,$3,$4,($5::text::jsonb)->'retry',$6,$7,clock_timestamp()+$8::int*interval '1 second') ON CONFLICT(intent_key) DO NOTHING RETURNING id")
        .bind(Uuid::new_v4()).bind(&query.request.intent_key).bind(&hash).bind(input.anchors()[0].first_manifest_id())
        .bind(input.payload()).bind(crate::BUILD_FINGERPRINT).bind(input.anchors().len() as i32 + 1)
        .bind(query.request.retry.total_timeout_seconds as i32).fetch_optional(&mut *tx).await?;
    let row = sqlx::query("SELECT id,kind,request_hash FROM m1_job WHERE intent_key=$1 FOR UPDATE")
        .bind(&query.request.intent_key)
        .fetch_one(&mut *tx)
        .await?;
    if row.try_get::<String, _>("kind")? != "research_validation"
        || row.try_get::<String, _>("request_hash")? != hash
    {
        return Err(conflict("validation_protocol_identity").into());
    }
    let id: Uuid = row.try_get("id")?;
    if inserted == Some(id) {
        check()?;
        sqlx::query(inserts::INTENT)
            .bind(id)
            .bind(input.payload())
            .bind(input.parent_plan())
            .execute(&mut *tx)
            .await?;
        for statement in inserts::DECLARATIONS {
            check()?;
            sqlx::query(*statement).bind(id).execute(&mut *tx).await?;
        }
        check()?;
        sqlx::query("INSERT INTO validation_preparation(job_id,storage_version,source_mode,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6::text::jsonb)")
            .bind(id).bind(VALIDATION_PREPARATION_STORAGE_VERSION).bind(input.mode()).bind(input.content_hash())
            .bind(input.content().len() as i32).bind(input.content()).execute(&mut *tx).await?;
        check()?;
        sqlx::query(inserts::ANCHORS)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    } else {
        let root: Option<String> =
            sqlx::query_scalar("SELECT content_hash FROM validation_preparation WHERE job_id=$1")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        if root.as_deref() != Some(input.content_hash()) {
            return Err(conflict("validation_registration_original_preparation").into());
        }
    }
    check()?;
    tx.commit().await?;
    drop(input);
    // Release the write connection before the single-connection original reader.
    // Any failure from this point is a response/recovery failure, not evidence of rollback.
    restore(store, &query, id, reserved, source_bytes, visits, check).await
}

async fn restore(
    store: &PgStore,
    query: &ValidationRegistrationRequest<'_>,
    id: Uuid,
    reserved: usize,
    source_bytes: usize,
    visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationRegistration> {
    check()?;
    let original = store
        .validation_registration(
            ValidationRegistrationQuery {
                job_id: id,
                reserved_bytes: reserved,
                previous_source_bytes: source_bytes,
                previous_visits: visits,
                timeout_seconds: query.request.retry.unit_timeout_seconds,
            },
            check,
        )
        .await?;
    budget(
        ValidationRules::baseline().maximum_frozen_bytes,
        &[reserved, original.retained_bytes()],
    )?;
    query.request.validate_same_intent(
        crate::BUILD_FINGERPRINT,
        original.document().request(),
        original.document().parent().build_fingerprint(),
    )?;
    check()?;
    Ok(original)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn invalid_retry_is_rejected_before_deadline_or_database_access() {
        let pool = sqlx::postgres::PgPoolOptions::new().connect_lazy_with(
            sqlx::postgres::PgConnectOptions::new()
                .host("127.0.0.1")
                .port(1)
                .username("synthetic")
                .database("synthetic_never_connected"),
        );
        let store = PgStore::for_fixtures(pool.clone());
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/validation-preparation-registered_run-v1.json"
        ))
        .unwrap();
        let mut request: crate::application::validation_protocol::ValidationProtocolRequest =
            serde_json::from_value(fixture["request"].clone()).unwrap();
        for seconds in [0, 301] {
            request.retry.unit_timeout_seconds = seconds;
            let error = store
                .create_validation_job(
                    ValidationRegistrationRequest {
                        request: &request,
                        reserved_bytes: 0,
                        previous_source_bytes: 0,
                        previous_visits: 0,
                    },
                    &|| Ok(()),
                )
                .await
                .unwrap_err();
            assert!(
                matches!(error,AppError::Domain(e) if e.code=="invalid_schema" && e.field=="retry")
            );
            assert_eq!(pool.size(), 0);
        }
    }
}
