//! Synthetic actual M0-M4 publications, isolated sqlx-owned PostgreSQL only.
use super::{
    comparison_samples::{finish, request},
    research_registration::{old_products, registered},
    *,
};
use dx::application::{
    comparison_frozen_inputs::ComparisonFrozenProgress,
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    research_runs::ResearchRepository,
};

pub(super) async fn ready(
    pool: &PgPool,
) -> (
    PgStore,
    dx::application::comparison_request::ComparisonRequest,
) {
    let p = pool.clone();
    let (store, _, id) = tokio::spawn(async move { registered(&p).await })
        .await
        .unwrap();
    let view = finish(&store, id).await;
    (store, request(&view))
}

pub(super) async fn restored(
    store: &PgStore,
    registration: &ComparisonRegistration,
) -> Vec<Vec<u8>> {
    let header = registration.header();
    let checked = header
        .validate(
            registration.request(),
            header.original(),
            header.content_hash(),
            dx::BUILD_FINGERPRINT,
            &|| Ok(()),
        )
        .unwrap();
    let mut progress = ComparisonFrozenProgress::new(&checked).unwrap();
    let mut result = vec![];
    for p in header.plan().input_pages() {
        let input = store
            .comparison_input_page(registration, p.ordinal)
            .await
            .unwrap();
        progress
            .accept(input.frozen(), input.original(), &|| Ok(()))
            .unwrap();
        result.push(serde_json::to_vec(&input).unwrap());
    }
    progress.finish().unwrap();
    result
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_registration_concurrent_retry_keeps_first_complete_input_and_clock(
    pool: PgPool,
) {
    let (store, request) = ready(&pool).await;
    let before = old_products(&pool).await;
    let original = store
        .research_registration(request.original.job_id)
        .await
        .unwrap();
    let original = serde_json::to_vec(&original).unwrap();
    let start: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let spawn = || {
        let (store, request, barrier) = (store.clone(), request.clone(), barrier.clone());
        tokio::spawn(async move {
            barrier.wait().await;
            store.create_comparison_job(&request).await
        })
    };
    let (a, b) = (spawn(), spawn());
    let a = a.await.unwrap().unwrap();
    let b = b.await.unwrap().unwrap();
    assert_eq!(a.id, b.id);
    assert_eq!(a.checkpoint, 0);
    assert_eq!(a.state, "queued");
    let registration = store.comparison_registration(a.id).await.unwrap();
    assert!(registration.registered_at() >= start);
    assert_eq!(a.total_units, registration.header().plan().units().len());
    let baseline = serde_json::to_vec(&registration).unwrap();
    let inputs = restored(&store, &registration).await;
    assert!(!inputs.is_empty());
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(one.clone());
    let again = reader.comparison_registration(a.id).await.unwrap();
    assert_eq!(baseline, serde_json::to_vec(&again).unwrap());
    assert_eq!(inputs, restored(&reader, &again).await);
    one.close().await;
    assert_eq!(
        store.create_comparison_job(&request).await.unwrap().id,
        a.id
    );
    let mut equal = request.clone();
    equal.score_threshold.threshold = "0.5000".into();
    assert_eq!(store.create_comparison_job(&equal).await.unwrap().id, a.id);
    for kind in 0..3 {
        let mut different = request.clone();
        match kind {
            0 => different.score_threshold.threshold = "0.6".into(),
            1 => different.retry.total_timeout_seconds -= 1,
            _ => different.original.view_hash = "0".repeat(64),
        }
        assert_eq!(
            store
                .create_comparison_job(&different)
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM comparison_intent")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(old_products(&pool).await, before);
    assert_eq!(
        serde_json::to_vec(
            &store
                .research_registration(request.original.job_id)
                .await
                .unwrap()
        )
        .unwrap(),
        original
    );
    assert_eq!(store.cancel_m1(a.id).await.unwrap().state, "cancelled");
    assert_eq!(
        store.create_comparison_job(&request).await.unwrap().state,
        "cancelled"
    );
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(a.id).await.unwrap()).unwrap(),
        baseline
    );
}

async fn copy_job(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, original: Uuid, id: Uuid) {
    sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) SELECT $2,kind,$2::text,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at FROM m1_job WHERE id=$1")
        .bind(original).bind(id).execute(&mut **tx).await.unwrap();
}
async fn copy_intent(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, original: Uuid, id: Uuid) {
    sqlx::query("INSERT INTO comparison_intent SELECT $2,original_job_id,original_result_hash,business_hash,jsonb_set(payload,'{intent_key}',to_jsonb($2::text)),header,header_hash,header_bytes,frozen_bytes,expected_samples,expected_pages FROM comparison_intent WHERE job_id=$1")
        .bind(original).bind(id).execute(&mut **tx).await.unwrap();
}
fn code(error: sqlx::Error, expected: &str) {
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some(expected)
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_registration_database_atomicity_foreign_keys_and_immutability(pool: PgPool) {
    let (store, request) = ready(&pool).await;
    let job = store.create_comparison_job(&request).await.unwrap();
    for with_intent in [false, true] {
        let id = Uuid::new_v4();
        let mut tx = pool.begin().await.unwrap();
        copy_job(&mut tx, job.id, id).await;
        if with_intent {
            copy_intent(&mut tx, job.id, id).await;
        }
        code(tx.commit().await.unwrap_err(), "23514");
        assert!(
            !sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM m1_job WHERE id=$1)")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap()
        );
    }
    // A complete duplicate storage set is legal under a distinct intent.
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    copy_job(&mut tx, job.id, id).await;
    copy_intent(&mut tx, job.id, id).await;
    sqlx::query("INSERT INTO comparison_input SELECT $2,ordinal,original_job_id,first_sample,sample_count,original_page_hash,content_hash,canonical_bytes,content FROM comparison_input WHERE job_id=$1")
        .bind(job.id).bind(id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let registration = store.comparison_registration(id).await.unwrap();
    restored(&store, &registration).await;
    for statement in [
        "UPDATE comparison_intent SET job_id=job_id WHERE job_id=$1",
        "UPDATE comparison_input SET job_id=job_id WHERE job_id=$1",
        "DELETE FROM comparison_intent WHERE job_id=$1",
        "DELETE FROM comparison_input WHERE job_id=$1",
    ] {
        code(
            sqlx::query(statement)
                .bind(job.id)
                .execute(&pool)
                .await
                .unwrap_err(),
            "55000",
        );
    }
    let id = Uuid::new_v4();
    let missing = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    copy_job(&mut tx, job.id, id).await;
    let error=sqlx::query("INSERT INTO comparison_intent SELECT $2,$3,original_result_hash,business_hash,jsonb_set(jsonb_set(payload,'{intent_key}',to_jsonb($2::text)),'{original,job_id}',to_jsonb($3::text)),jsonb_set(header,'{original,context,job_id}',to_jsonb($3::text)),header_hash,header_bytes,frozen_bytes,expected_samples,expected_pages FROM comparison_intent WHERE job_id=$1")
        .bind(job.id).bind(id).bind(missing).execute(&mut *tx).await.unwrap_err();
    code(error, "23503");
    tx.rollback().await.unwrap();
    let constraints:Vec<String>=sqlx::query_scalar("SELECT pg_get_constraintdef(oid) FROM pg_constraint WHERE conrelid IN ('comparison_intent'::regclass,'comparison_input'::regclass) AND contype='f'").fetch_all(&pool).await.unwrap();
    assert!(
        constraints
            .iter()
            .any(|s| s.contains("REFERENCES research_result(job_id)"))
    );
    assert!(
        constraints
            .iter()
            .any(|s| s.contains("REFERENCES research_batch(job_id, ordinal)"))
    );
    // JSON and its indexed original row cannot disagree, even on a complete clone.
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    copy_job(&mut tx, job.id, id).await;
    copy_intent(&mut tx, job.id, id).await;
    let error=sqlx::query("INSERT INTO comparison_input SELECT $2,ordinal,original_job_id,first_sample,sample_count,original_page_hash,content_hash,canonical_bytes,jsonb_set(content,'{features,0,original,original_sample_hash}',to_jsonb(repeat('0',64))) FROM comparison_input WHERE job_id=$1")
        .bind(job.id).bind(id).execute(&mut *tx).await.unwrap_err();
    code(error, "23514");
    tx.rollback().await.unwrap();
}

pub(super) async fn assert_empty(
    store: &PgStore,
    view: &dx::application::research_queries::ResearchView,
) {
    let mut request = request(view);
    request.intent_key = "synthetic-empty-comparison".into();
    let job = store.create_comparison_job(&request).await.unwrap();
    assert_eq!(job.total_units, 8);
    let registration = store.comparison_registration(job.id).await.unwrap();
    assert_eq!(registration.header().plan().registered_samples(), 0);
    assert!(restored(store, &registration).await.is_empty());
    super::comparison_training::assert_empty(store, &registration).await;
    super::comparison_b0_preparation::assert_empty(store, &registration).await;
    super::comparison_linear_preparation::assert_empty(store, &registration).await;
    use dx::application::comparison_statistics_persistence::ComparisonStatisticsRepository;
    assert!(
        store
            .claim_comparison_statistics(job.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(store.m1_job(job.id).await.unwrap().generation, 0);
    assert_eq!(
        dx::application::comparison_statistics_restoration::restore_comparison_training(
            store,
            &registration,
            0,
            &|| Ok(())
        )
        .await
        .unwrap_err()
        .code(),
        "not_found"
    );
    assert_eq!(
        store
            .comparison_input_page(&registration, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        store.create_comparison_job(&request).await.unwrap().id,
        job.id
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_registration_restore_rejects_rehashed_numeric_body_missing_pages_and_header_damage(
    pool: PgPool,
) {
    use dx::{
        application::{
            comparison_cohorts::ComparisonCohortRow,
            comparison_frozen_inputs::ComparisonFrozenPage,
            comparison_samples::ComparisonSampleFeatures,
        },
        domain::{
            comparison_cohorts::{ComparisonCohortInput, select_comparison_sample},
            comparison_features::ComparisonFeatureValue,
        },
    };
    let (store, request) = ready(&pool).await;
    let job = store.create_comparison_job(&request).await.unwrap();
    let registration = store.comparison_registration(job.id).await.unwrap();
    let input = store.comparison_input_page(&registration, 0).await.unwrap();
    let mut value = serde_json::to_value(input.frozen()).unwrap();
    let mut feature: ComparisonSampleFeatures =
        serde_json::from_value(value["features"][0].clone()).unwrap();
    let mut cohort: ComparisonCohortRow =
        serde_json::from_value(value["cohorts"][0].clone()).unwrap();
    feature.cells[0].value = ComparisonFeatureValue::Missing {
        reason: "synthetic_changed_stored_numeric_input".into(),
    };
    feature.feature_hash = feature.feature_fingerprint().unwrap();
    feature.content_hash = feature.fingerprint().unwrap();
    cohort.feature_row_hash = feature.content_hash.clone();
    let header = registration.header();
    let checked = header
        .validate(
            &request,
            header.original(),
            header.content_hash(),
            dx::BUILD_FINGERPRINT,
            &|| Ok(()),
        )
        .unwrap();
    let sources =
        serde_json::from_value(serde_json::to_value(header).unwrap()["sources"].clone()).unwrap();
    let b = &feature.original;
    cohort.selection = select_comparison_sample(
        checked.schema(),
        header.original().configuration.track,
        ComparisonCohortInput {
            context: &b.context,
            cells: &feature.cells,
            isolation: &b.isolation,
            label: b.outcome.label.as_ref(),
        },
        &sources,
        &request.rules,
    )
    .unwrap();
    value["features"][0] = serde_json::to_value(feature).unwrap();
    value["cohorts"][0] = serde_json::to_value(cohort).unwrap();
    let changed: ComparisonFrozenPage = serde_json::from_value(value.clone()).unwrap();
    value["content_hash"] = changed.fingerprint(&request.rules).unwrap().into();
    let changed: ComparisonFrozenPage = serde_json::from_value(value).unwrap();
    sqlx::query("ALTER TABLE comparison_input DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_input SET content=$2,content_hash=$3,canonical_bytes=$4 WHERE job_id=$1 AND ordinal=0")
        .bind(job.id).bind(serde_json::to_value(&changed).unwrap()).bind(changed.content_hash()).bind(serde_json::to_vec(&changed).unwrap().len() as i32)
        .execute(&pool).await.unwrap();
    let error = store
        .comparison_input_page(&registration, 0)
        .await
        .unwrap_err();
    assert!(
        matches!(error,dx::application::error::AppError::Domain(e) if e.field=="comparison_frozen_input_root")
    );
    assert!(matches!(
        dx::application::comparison_training::prepare_comparison_training(&store, &registration, &|| Ok(())).await.unwrap_err(),
        dx::application::error::AppError::Domain(e) if e.field=="comparison_frozen_input_root"
    ));
    sqlx::query("UPDATE comparison_input SET content=$2,content_hash=$3,canonical_bytes=$4 WHERE job_id=$1 AND ordinal=0")
        .bind(job.id).bind(serde_json::to_value(input.frozen()).unwrap()).bind(input.frozen().content_hash()).bind(serde_json::to_vec(input.frozen()).unwrap().len() as i32)
        .execute(&pool).await.unwrap();
    assert_eq!(
        serde_json::to_vec(&store.comparison_input_page(&registration, 0).await.unwrap()).unwrap(),
        serde_json::to_vec(&input).unwrap()
    );
    sqlx::query("ALTER TABLE comparison_intent DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_intent SET header=jsonb_set(header,'{days,0,content_hash}',to_jsonb(repeat('0',64))) WHERE job_id=$1").bind(job.id).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .comparison_registration(job.id)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE comparison_intent SET header=$2 WHERE job_id=$1")
        .bind(job.id)
        .bind(serde_json::to_value(header).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    store.comparison_registration(job.id).await.unwrap();
    sqlx::query("DELETE FROM comparison_input WHERE job_id=$1 AND ordinal=0")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .comparison_registration(job.id)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        store
            .comparison_input_page(&registration, 0)
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
}

#[sqlx::test(migrations = false)]
async fn comparison_registration_additive_upgrade_keeps_original_results_and_migration_retry(
    pool: PgPool,
) {
    let dir = std::env::temp_dir().join(format!("dx-comparison-schema29-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    for entry in std::fs::read_dir("migrations").unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name.to_str().unwrap()[..4].parse::<usize>().unwrap() <= 29 {
            std::fs::copy(entry.path(), dir.join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let (store, request) = ready(&pool).await;
    let before = old_products(&pool).await;
    let original = serde_json::to_vec(
        &store
            .research_registration(request.original.job_id)
            .await
            .unwrap(),
    )
    .unwrap();
    for _ in 0..2 {
        dx::infrastructure::database::MIGRATOR
            .run(&pool)
            .await
            .unwrap();
    }
    store.ready().await.unwrap();
    let job = store.create_comparison_job(&request).await.unwrap();
    let registration = store.comparison_registration(job.id).await.unwrap();
    restored(&store, &registration).await;
    assert_eq!(old_products(&pool).await, before);
    assert_eq!(
        serde_json::to_vec(
            &store
                .research_registration(request.original.job_id)
                .await
                .unwrap()
        )
        .unwrap(),
        original
    );
}
