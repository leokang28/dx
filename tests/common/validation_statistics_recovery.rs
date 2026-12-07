//! Complete physical recovery and a real late receipt commit share the existing upstream fixtures.
use dx::{
    application::{
        m1_worker::M1JobRepository,
        validation_protocol::ValidationProtocolRequest,
        validation_registration::{
            ValidationRegistrationRepository, ValidationRegistrationRequest,
        },
        validation_statistics_encoding::ValidationStatisticsEncoding,
        validation_statistics_registration::{
            ValidationStatisticsQuery, ValidationStatisticsRegistration,
            ValidationStatisticsRepository, ValidationStatisticsUsage,
            ValidationStatisticsWriteRequest,
        },
    },
    domain::m1_job::M1Lease,
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::PgPool;
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

#[path = "validation_statistics_preparation.rs"]
mod preparation;
#[path = "validation_input_publication.rs"]
mod publication;
#[path = "validation_input_publication_storage.rs"]
mod publication_storage;

/// Focused threshold preparation reuses real source publications, without the unrelated recovery matrix.
pub(super) async fn verify_threshold_units(pool: &PgPool, request: &ValidationProtocolRequest) {
    let store = PgStore::for_fixtures(pool.clone());
    let registration = Box::pin(store.create_validation_job(
        ValidationRegistrationRequest {
            request,
            reserved_bytes: 0,
            previous_source_bytes: 0,
            previous_visits: 0,
        },
        &|| Ok(()),
    ))
    .await
    .unwrap();
    let (encoding, bytes, plan) = Box::pin(preparation::prepare(&store, &store, &registration))
        .await
        .unwrap();
    let prepared = Box::pin(publication::capture(
        &store,
        &registration,
        &encoding,
        &plan,
        bytes,
        0,
    ))
    .await;
    drop(registration);
    Box::pin(publication_storage::verify_threshold_units(
        pool, &encoding, &prepared, &plan,
    ))
    .await;
}

pub(super) async fn verify_source_completion(
    pool: &PgPool,
    id: Uuid,
    encoding: Arc<ValidationStatisticsEncoding>,
    plan: Arc<dx::application::validation_work_plan::ValidationStatisticsPlan>,
    reserved: usize,
) {
    use dx::application::validation_registration::ValidationRegistrationQuery;
    let pool = pool.clone();
    tokio::spawn(async move {
        let store = PgStore::for_fixtures(pool.clone());
        let registration = store
            .validation_registration(
                ValidationRegistrationQuery {
                    job_id: id,
                    reserved_bytes: reserved + encoding.retained_bytes() + plan.retained_bytes(),
                    previous_source_bytes: 0,
                    previous_visits: encoding.reference_visits(),
                    timeout_seconds: 300,
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
        // Reuse the original registration/plan and source; never rebuild its research workflow.
        let inputs = Box::pin(publication::capture(
            &store,
            &registration,
            &encoding,
            &plan,
            registration.source_bytes_used(),
            reserved,
        ))
        .await;
        drop(registration);
        Box::pin(publication_storage::verify_source_completion(
            &pool, &encoding, &inputs, &plan, reserved,
        ))
        .await;
    })
    .await
    .unwrap();
}

pub(super) async fn prepare_only(pool: &PgPool, id: Uuid) {
    use dx::application::validation_registration::ValidationRegistrationQuery;
    let pool = pool.clone();
    tokio::spawn(async move {
        let one = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect_with(
                pool.connect_options()
                    .as_ref()
                    .clone()
                    .options([("default_transaction_read_only", "on")]),
            )
            .await
            .unwrap();
        let reader = PgStore::for_fixtures(one.clone());
        let days = PgStore::for_fixtures(pool.clone());
        let r = reader
            .validation_registration(
                ValidationRegistrationQuery {
                    job_id: id,
                    reserved_bytes: 0,
                    previous_source_bytes: 0,
                    previous_visits: 0,
                    timeout_seconds: 300,
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
        let (encoding, bytes, plan) = Box::pin(preparation::prepare(&reader, &days, &r))
            .await
            .unwrap();
        let writes = Box::pin(publication::capture(
            &reader, &r, &encoding, &plan, bytes, 0,
        ))
        .await;
        drop(r);
        Box::pin(publication_storage::verify_calibration(
            &pool, &encoding, &writes, &plan, None,
        ))
        .await;
        drop(plan);
        Box::pin(publication_storage::verify(
            &pool, &encoding, &writes, false,
        ))
        .await;
        Box::pin(publication_storage::verify_usage(&pool, encoding, writes)).await;
        one.close().await;
    })
    .await
    .unwrap();
}

pub(super) async fn verify(pool: &PgPool, request: &ValidationProtocolRequest) {
    let (pool, mut request) = (pool.clone(), request.clone());
    request.intent_key.push_str("-statistics-complete-recovery");
    request.retry.unit_timeout_seconds = 300;
    request.retry.progress_timeout_seconds = 360;
    tokio::spawn(async move { verify_inner(&pool, &request).await })
        .await
        .unwrap();
}
fn read_query(id: Uuid, expected: &ValidationStatisticsEncoding) -> ValidationStatisticsQuery<'_> {
    ValidationStatisticsQuery {
        protocol_id: id,
        expected,
        reserved_bytes: 0,
        previous_source_bytes: 17,
        previous_visits: expected.reference_visits(),
        timeout_seconds: 300,
    }
}
fn original(actual: &ValidationStatisticsRegistration, expected: &ValidationStatisticsEncoding) {
    assert_eq!(actual.content_hash(), expected.content_hash());
    assert_eq!(actual.plan_hash(), expected.plan_hash());
    assert_eq!(
        serde_json::from_str::<Value>(actual.content()).unwrap(),
        serde_json::from_str::<Value>(expected.content()).unwrap()
    );
}
async fn verify_inner(pool: &PgPool, request: &ValidationProtocolRequest) {
    let store = PgStore::for_fixtures(pool.clone());
    let registration = store
        .create_validation_job(
            ValidationRegistrationRequest {
                request,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let id = registration.job().id;
    assert!(
        registration.children().is_empty(),
        "no synthetic child declarations substitute for the actual sources"
    );
    let read_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name("dx-statistics-complete-recovery")
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::for_fixtures(read_pool.clone());
    let (encoding, source_bytes, plan) =
        Box::pin(preparation::prepare(&reader, &store, &registration))
            .await
            .unwrap();
    if registration.document().parent().total_stages() > 2 {
        use dx::application::validation_parent_plan::{
            ValidationParentStageKind, ValidationSourceCoordination,
        };
        let original = request
            .intent_key
            .strip_suffix("-statistics-complete-recovery")
            .unwrap();
        let id = sqlx::query_scalar("SELECT id FROM m1_job WHERE intent_key=$1")
            .bind(original)
            .fetch_one(pool)
            .await
            .unwrap();
        let ValidationParentStageKind::Source {
            scenario_id,
            coordination,
            ..
        } = &registration.document().parent().stages()[0].work
        else {
            panic!("source first")
        };
        let ValidationSourceCoordination::RetrospectiveReview { comparison } =
            coordination.as_ref()
        else {
            panic!("review")
        };
        Box::pin(publication::reject_other_parent(
            &reader,
            id,
            scenario_id,
            comparison,
            &encoding,
            &plan,
        ))
        .await;
    }
    let writes = Box::pin(publication::capture(
        &reader,
        &registration,
        &encoding,
        &plan,
        source_bytes,
        0,
    ))
    .await;
    let sources = registration.document().parent().total_stages() - 1;
    let registered_at = registration.registered_at();
    drop(registration);
    Box::pin(publication_storage::verify_calibration(
        pool, &encoding, &writes, &plan, None,
    ))
    .await;
    drop(plan);
    Box::pin(publication_storage::verify(pool, &encoding, &writes, false)).await;
    Box::pin(publication_storage::verify_writes(pool, &encoding, &writes)).await;
    drop(writes);
    let expected = Arc::new(encoding);
    let owner = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE m1_job SET state='running',generation=1,attempt_count=1,owner_token=$2,lease_until=clock_timestamp()+interval '1 hour',checkpoint=$3 WHERE id=$1")
        .bind(id).bind(owner).bind(sources as i32).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO m1_attempt(job_id,generation,owner_token) VALUES($1,1,$2)")
        .bind(id)
        .bind(owner)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let lease = M1Lease {
        job: store.m1_job(id).await.unwrap(),
        owner_token: owner,
    };
    let parent: Value = sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    // The fixture starts with an already reached valid space bound; registration cannot reset it.
    let usage = ValidationStatisticsUsage {
        source_bytes,
        reference_visits: expected.reference_visits(),
        workspace_peak_bytes: request.rules.maximum_frozen_bytes,
    };
    let first = store
        .save_validation_statistics_plan(
            ValidationStatisticsWriteRequest {
                lease: &lease,
                expected: &expected,
                previous_usage: usage,
                reserved_bytes: 0,
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    original(&first, &expected);
    assert_eq!(first.source_count(), sources);
    assert!(first.receipts().is_empty());
    assert_eq!(first.registered_at(), registered_at);
    assert_eq!(
        first.initial_usage().workspace_peak_bytes,
        usage.workspace_peak_bytes
    );
    let saved_at = first.recorded_at();
    let unit_count = first.unit_count();
    let prefix = first.durable_usage();
    drop(first);

    // The recovery has read the saved plan before it blocks on the original raw input table.
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE comparison_input IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let (task_pool, task_expected) = (read_pool.clone(), expected.clone());
    let pending = tokio::spawn(async move {
        PgStore::for_fixtures(task_pool)
            .validation_statistics_registration(read_query(id, &task_expected), &|| Ok(()))
            .await
    });
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name='dx-statistics-complete-recovery' AND wait_event_type='Lock')")
                .fetch_one(pool).await.unwrap();
            if waiting { break; }
            assert!(!pending.is_finished(), "recovery finished without reaching the physical source lock");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    sqlx::query("INSERT INTO validation_statistics_receipt(job_id,ordinal,unit_hash,result_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) SELECT job_id,ordinal,content_hash,content_hash,1,$2,$3,$4,$5 FROM validation_statistics_unit WHERE job_id=$1 AND ordinal=0")
        .bind(id).bind(owner).bind(prefix.source_bytes as i64).bind(prefix.reference_visits as i64)
        .bind(prefix.workspace_peak_bytes as i32).execute(pool).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM validation_statistics_receipt WHERE job_id=$1"
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap(),
        1
    );
    blocker.rollback().await.unwrap();
    let before_commit = pending.await.unwrap().unwrap();
    original(&before_commit, &expected);
    assert!(
        before_commit.receipts().is_empty(),
        "later receipt leaked into the already open snapshot"
    );
    assert_eq!(before_commit.recorded_at(), saved_at);
    assert_eq!(before_commit.unit_count(), unit_count);
    drop(before_commit);
    let after = reader
        .validation_statistics_registration(read_query(id, &expected), &|| Ok(()))
        .await
        .unwrap();
    original(&after, &expected);
    assert_eq!(after.receipts().len(), 1);
    assert_eq!(after.receipts()[0].usage(), prefix);
    assert_eq!(after.recorded_at(), saved_at);
    assert_eq!(after.registered_at(), registered_at);
    let parent_after: Value = sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(parent, parent_after);
    eprintln!(
        "statistics complete recovery: {sources} original sources/{unit_count} units; real late receipt commit isolated, original body/clock/generation/budget and fixed parent unchanged"
    );
    read_pool.close().await;
}
