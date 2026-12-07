//! Synthetic complete M0-M4 publications; corruption is confined to sqlx test databases.
use super::*;
use dx::application::{
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_statistics_persistence::ComparisonStatisticsRepository,
    comparison_statistics_preparation::PreparedComparisonStatistics,
    comparison_statistics_restoration::{
        ComparisonStatisticsReadRepository, RestoredComparisonTraining,
        restore_comparison_statistics, restore_comparison_training,
    },
    comparison_training::ComparisonTraining,
    error::AppError,
};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};

async fn published(
    pool: &PgPool,
) -> (
    PgStore,
    ComparisonRegistration,
    ComparisonTraining,
    PreparedComparisonStatistics,
) {
    let (store, reg, training, statistics) =
        super::comparison_statistics_persistence::ready(pool).await;
    let lease = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_statistics(&lease, &reg, &training, &statistics)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
    (store, reg, training, statistics)
}
fn bytes(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}
async fn facts(pool: &PgPool, id: Uuid) -> Vec<String> {
    sqlx::query_scalar("SELECT v FROM (SELECT 'job|'||to_jsonb(j)::text AS v FROM m1_job j WHERE id=$1 UNION ALL SELECT 'attempt|'||to_jsonb(a)::text FROM m1_attempt a WHERE job_id=$1 UNION ALL SELECT 'input|'||to_jsonb(i)::text FROM comparison_input i WHERE job_id=$1 UNION ALL SELECT 'train|'||to_jsonb(t)::text FROM comparison_training t WHERE job_id=$1 UNION ALL SELECT 'batch|'||to_jsonb(b)::text FROM comparison_statistics_batch b WHERE job_id=$1 UNION ALL SELECT 'receipt|'||to_jsonb(u)::text FROM m1_committed_unit u WHERE job_id=$1) x ORDER BY v")
        .bind(id).fetch_all(pool).await.unwrap()
}
async fn restored(store: &PgStore, reg: &ComparisonRegistration) -> RestoredComparisonTraining {
    restore_comparison_training(store, reg, 0, &|| Ok(()))
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_restoration_readonly_repeat_and_cancel_preserve_complete_facts(
    pool: PgPool,
) {
    let (store, reg, training, statistics) = published(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    let connection = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(connection.clone());
    let actual = reader.comparison_registration(reg.job_id()).await.unwrap();
    let train = restored(&reader, &actual).await;
    let batch = restore_comparison_statistics(&reader, &actual, &train, 0, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(bytes(train.training()), bytes(&training));
    assert_eq!(bytes(batch.statistics()), bytes(&statistics));
    assert_eq!(train.publication().generation(), 1);
    assert_eq!(batch.publication().generation(), 1);
    assert_eq!(bytes(&train), bytes(&restored(&reader, &actual).await));
    assert_eq!(
        bytes(&batch),
        bytes(
            &restore_comparison_statistics(&reader, &actual, &train, 0, 0, &|| Ok(()))
                .await
                .unwrap()
        )
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let after_cancel = facts(&pool, reg.job_id()).await;
    assert_eq!(bytes(&train), bytes(&restored(&reader, &actual).await));
    assert_eq!(
        bytes(&batch),
        bytes(
            &restore_comparison_statistics(&reader, &actual, &train, 0, 0, &|| Ok(()))
                .await
                .unwrap()
        )
    );
    assert_eq!(facts(&pool, reg.job_id()).await, after_cancel);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    connection.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_restoration_rejects_same_root_and_rehashed_statistics(pool: PgPool) {
    let (store, reg, _, statistics) = published(&pool).await;
    let train = restored(&store, &reg).await;
    let original = serde_json::to_value(&statistics).unwrap();
    sqlx::query("ALTER TABLE comparison_statistics_batch DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    for variant in 0..3 {
        let mut bad = original.clone();
        bad["models"]["B1"]["statistics"]["training"]["sum_y"] = "9".into();
        if variant > 0 {
            let inner = &mut bad["models"]["B1"]["statistics"];
            inner["content_hash"] = dx::domain::policy::content_hash(&serde_json::json!([
                dx::domain::comparison_statistics::COMPARISON_STATISTICS_VERSION,
                inner["context_hash"],
                inner["batch"],
                inner["sample_ids"],
                inner["input_hash"],
                inner["training"],
                inner["tuning"]
            ]))
            .unwrap()
            .into();
            if variant == 2 {
                bad["models"].as_object_mut().unwrap().remove("B6");
            }
            bad["content_hash"] = "".into();
            bad["content_hash"] = dx::domain::policy::content_hash(&bad).unwrap().into();
        } else {
            assert_eq!(bytes(&bad).len(), bytes(&original).len());
        }
        sqlx::query("UPDATE comparison_statistics_batch SET content=$2,content_hash=$3,canonical_bytes=$4 WHERE job_id=$1")
            .bind(reg.job_id()).bind(&bad).bind(bad["content_hash"].as_str().unwrap()).bind(bytes(&bad).len() as i32).execute(&pool).await.unwrap();
        let damaged = facts(&pool, reg.job_id()).await;
        assert_eq!(
            store
                .comparison_statistics_publication(&reg, &train, &statistics, 0)
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(facts(&pool, reg.job_id()).await, damaged);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_restoration_rejects_train_same_root_and_changed_origin(
    pool: PgPool,
) {
    let (store, reg, training, statistics) = published(&pool).await;
    let train = restored(&store, &reg).await;
    let original = serde_json::to_value(&training).unwrap();
    let mut bad = original.clone();
    bad["scales"]["B1"]["scaler"]["parameter_hash"] = "f".repeat(64).into();
    assert_ne!(bad, original);
    assert_eq!(bytes(&bad).len(), bytes(&original).len());
    sqlx::query("ALTER TABLE comparison_training DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_training SET content=$2 WHERE job_id=$1")
        .bind(reg.job_id())
        .bind(&bad)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        restore_comparison_training(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        store
            .comparison_statistics_publication(&reg, &train, &statistics, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE comparison_training SET content=$2,committed_at=committed_at+interval '1 microsecond' WHERE job_id=$1").bind(reg.job_id()).bind(&original).execute(&pool).await.unwrap();
    let changed = facts(&pool, reg.job_id()).await;
    let refreshed = restored(&store, &reg).await;
    assert_eq!(bytes(refreshed.training()), bytes(train.training()));
    assert_ne!(refreshed.publication(), train.publication());
    store
        .comparison_statistics_publication(&reg, &refreshed, &statistics, 0)
        .await
        .unwrap();
    // Even when a newly restored clock is individually valid, the previously
    // bound first publication must not silently change under its consumer.
    assert_eq!(
        store
            .comparison_statistics_publication(&reg, &train, &statistics, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, changed);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_restoration_rejects_attempt_progress_and_missing_receipt(
    pool: PgPool,
) {
    let (store, reg, _, statistics) = published(&pool).await;
    let train = restored(&store, &reg).await;
    let owner: Uuid =
        sqlx::query_scalar("SELECT owner_token FROM m1_attempt WHERE job_id=$1 AND generation=1")
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("ALTER TABLE m1_attempt DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_attempt SET owner_token=$2 WHERE job_id=$1 AND generation=1")
        .bind(reg.job_id())
        .bind(Uuid::new_v4())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .comparison_statistics_publication(&reg, &train, &statistics, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE m1_attempt SET owner_token=$2 WHERE job_id=$1 AND generation=1")
        .bind(reg.job_id())
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE m1_job DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET checkpoint=0 WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .comparison_statistics_publication(&reg, &train, &statistics, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE m1_job SET checkpoint=1 WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    // Deliberately bypass FK delete protection only in this test database to
    // represent a damaged restore; normal SQL cannot remove this receipt.
    sqlx::query("ALTER TABLE m1_committed_unit DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM m1_committed_unit WHERE job_id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    let damaged = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .comparison_statistics_publication(&reg, &train, &statistics, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, damaged);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_restoration_rejects_missing_batch_and_changed_registration(
    pool: PgPool,
) {
    let (store, reg, _, statistics) = published(&pool).await;
    let train = restored(&store, &reg).await;
    let header: Value = sqlx::query_scalar("SELECT header FROM comparison_intent WHERE job_id=$1")
        .bind(reg.job_id())
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE comparison_intent DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_intent SET header=jsonb_set(header,'{plan,model_schema_hash}',to_jsonb(repeat('f',64))) WHERE job_id=$1").bind(reg.job_id()).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .comparison_statistics_publication(&reg, &train, &statistics, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE comparison_intent SET header=$2 WHERE job_id=$1")
        .bind(reg.job_id())
        .bind(&header)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE comparison_statistics_batch DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM comparison_statistics_batch WHERE job_id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .comparison_statistics_publication(&reg, &train, &statistics, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_restoration_shared_budget_cancel_and_frozen_input_damage(
    pool: PgPool,
) {
    let (store, reg, training, statistics) = published(&pool).await;
    let train = restored(&store, &reg).await;
    let saved = facts(&pool, reg.job_id()).await;
    let maximum = reg.request().rules.maximum_frozen_bytes;
    for reserved in [maximum, usize::MAX] {
        assert_eq!(
            restore_comparison_training(&store, &reg, reserved, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(
            restore_comparison_statistics(&store, &reg, &train, 0, reserved, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(
            store
                .comparison_training_publication(&reg, &training, reserved)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(
            store
                .comparison_statistics_publication(&reg, &train, &statistics, reserved)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    assert_eq!(
        bytes(&train),
        bytes(
            &restore_comparison_training(&store, &reg, 1024, &|| Ok(()))
                .await
                .unwrap()
        )
    );
    assert_eq!(
        bytes(
            restore_comparison_statistics(&store, &reg, &train, 0, 1024, &|| Ok(()))
                .await
                .unwrap()
                .statistics()
        ),
        bytes(&statistics)
    );
    let calls = AtomicUsize::new(0);
    assert_eq!(
        restore_comparison_statistics(&store, &reg, &train, 0, 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) >= 4 {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .await
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert!(calls.load(Ordering::SeqCst) >= 5);
    assert_eq!(facts(&pool, reg.job_id()).await, saved);
    sqlx::query("ALTER TABLE comparison_input DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_input SET content=jsonb_set(content,'{features,0,original,sample_id}',to_jsonb(repeat('f',64))) WHERE job_id=$1 AND ordinal=0").bind(reg.job_id()).execute(&pool).await.unwrap();
    assert_eq!(
        restore_comparison_training(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        restore_comparison_statistics(&store, &reg, &train, 0, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_restoration_unpublished_foreign_and_non_statistics_unit(
    pool: PgPool,
) {
    let (store, reg, training, statistics) =
        super::comparison_statistics_persistence::ready(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        restore_comparison_training(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    let lease = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_statistics(&lease, &reg, &training, &statistics)
        .await
        .unwrap();
    let train = restored(&store, &reg).await;
    assert_eq!(
        restore_comparison_statistics(&store, &reg, &train, 1, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let mut request = reg.request().clone();
    request.intent_key = "synthetic-foreign-restoration".into();
    let job = store.create_comparison_job(&request).await.unwrap();
    let foreign = store.comparison_registration(job.id).await.unwrap();
    assert_eq!(
        restore_comparison_statistics(&store, &foreign, &train, 0, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}
