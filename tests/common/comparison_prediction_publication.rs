//! Complete physical prediction evidence; corruption stays in SQLx-owned databases.
use super::comparison_prediction_persistence::{facts, ready};
use super::*;
use dx::application::{
    comparison_model_restoration::RestoredComparisonModels,
    comparison_prediction_persistence::ComparisonPredictionRepository,
    comparison_prediction_preparation::PreparedComparisonPrediction,
    comparison_prediction_publication::ComparisonPredictionReadRepository,
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
};
use serde_json::Value;

fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
pub(super) async fn published(
    pool: &PgPool,
) -> (
    PgStore,
    ComparisonRegistration,
    RestoredComparisonModels,
    PreparedComparisonPrediction,
) {
    let (store, reg, models, page) = ready(pool).await;
    let lease = store
        .claim_comparison_prediction(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lease.job.generation, 4);
    store
        .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
    (store, reg, models, page)
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_publication_readonly_full_body_original_generation_after_cancel(
    pool: PgPool,
) {
    let (store, reg, models, page) = published(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let connection = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(2))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(connection.clone());
    let before = facts(&pool, reg.job_id()).await;
    let actual = reader
        .comparison_prediction_publication(&reg, &models, &page, 4096)
        .await
        .unwrap();
    let physical: Value = sqlx::query_scalar("SELECT jsonb_build_object('job_id',p.job_id,'ordinal',p.ordinal,'header_hash',p.header_hash,'content_hash',p.content_hash,'build_fingerprint',j.build_fingerprint,'generation',p.generation,'owner_token',p.owner_token,'committed_at',p.committed_at,'receipt_committed_at',u.committed_at) FROM comparison_prediction_batch p JOIN m1_job j ON j.id=p.job_id JOIN m1_committed_unit u ON u.job_id=p.job_id AND u.ordinal=p.ordinal WHERE p.job_id=$1").bind(reg.job_id()).fetch_one(&pool).await.unwrap();
    let mut expected = value(&actual);
    for field in ["committed_at", "receipt_committed_at"] {
        assert_eq!(
            chrono::DateTime::parse_from_rfc3339(expected[field].as_str().unwrap()).unwrap(),
            chrono::DateTime::parse_from_rfc3339(physical[field].as_str().unwrap()).unwrap()
        );
        expected[field] = physical[field].clone();
    }
    assert_eq!(expected, physical);
    assert_eq!(actual.generation(), 4);
    actual
        .validate_binding(&reg, page.unit().ordinal, page.content_hash())
        .unwrap();
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let cancelled = facts(&pool, reg.job_id()).await;
    assert_eq!(
        actual,
        reader
            .comparison_prediction_publication(&reg, &models, &page, 0)
            .await
            .unwrap()
    );
    assert_eq!(facts(&pool, reg.job_id()).await, cancelled);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    connection.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_publication_unpublished_foreign_context_and_shared_budget(
    pool: PgPool,
) {
    let (store, reg, models, page) = ready(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .comparison_prediction_publication(&reg, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    let lease = store
        .claim_comparison_prediction(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
        .await
        .unwrap();
    let saved = facts(&pool, reg.job_id()).await;
    for reserve in [reg.request().rules.maximum_frozen_bytes, usize::MAX] {
        assert_eq!(
            store
                .comparison_prediction_publication(&reg, &models, &page, reserve)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(facts(&pool, reg.job_id()).await, saved);
    }
    let mut request = reg.request().clone();
    request.intent_key = "synthetic-other-publication-context".into();
    let other = store.create_comparison_job(&request).await.unwrap();
    let foreign = store.comparison_registration(other.id).await.unwrap();
    assert_eq!(
        store
            .comparison_prediction_publication(&foreign, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, saved);
    assert_ne!(before, saved);
}

// Temporarily commit a fault so the real port sees it, then restore the exact original row.
// All identifiers and expressions are fixed test literals, never external input.
async fn fault(
    pool: &PgPool,
    store: &PgStore,
    reg: &ComparisonRegistration,
    models: &RestoredComparisonModels,
    page: &PreparedComparisonPrediction,
    mutation: (&str, &str, Option<&str>),
) {
    let (table, condition, change) = mutation;
    let snapshot: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT to_jsonb(t) FROM {table} t WHERE {condition}"
    )))
    .bind(reg.job_id())
    .fetch_one(pool)
    .await
    .unwrap();
    let before = facts(pool, reg.job_id()).await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    let sql = match change {
        Some(set) => format!("UPDATE {table} SET {set} WHERE {condition}"),
        None => format!("DELETE FROM {table} WHERE {condition}"),
    };
    let changed = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(reg.job_id())
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(changed.rows_affected(), 1);
    tx.commit().await.unwrap();
    let damaged = facts(pool, reg.job_id()).await;
    let error = store
        .comparison_prediction_publication(reg, models, page, 0)
        .await
        .unwrap_err();
    assert!(
        matches!(error.code(), "context_conflict" | "not_found"),
        "{table}/{change:?}: {error:?}"
    );
    assert_eq!(facts(pool, reg.job_id()).await, damaged);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM {table} WHERE {condition}"
    )))
    .bind(reg.job_id())
    .execute(&mut *tx)
    .await
    .unwrap();
    // Generated coordinates are recomputed by PostgreSQL during restoration.
    let columns: String = sqlx::query_scalar("SELECT string_agg(quote_ident(attname),',' ORDER BY attnum) FROM pg_attribute WHERE attrelid=$1::text::regclass AND attnum>0 AND NOT attisdropped AND attgenerated=''")
        .bind(table).fetch_one(&mut *tx).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {table}({columns}) SELECT {columns} FROM jsonb_populate_record(NULL::{table},$1)"
    )))
    .bind(snapshot)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(facts(pool, reg.job_id()).await, before);
    store
        .comparison_prediction_publication(reg, models, page, 0)
        .await
        .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_publication_same_root_body_and_canonical_bytes(pool: PgPool) {
    let (store, reg, models, page) = published(&pool).await;
    for change in [
        "content=content||'{\"synthetic_changed_body\":true}'::jsonb",
        "canonical_bytes=canonical_bytes+1",
    ] {
        fault(
            &pool,
            &store,
            &reg,
            &models,
            &page,
            ("comparison_prediction_batch", "job_id=$1", Some(change)),
        )
        .await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_publication_rechecks_original_input_training_models_and_registration(
    pool: PgPool,
) {
    let (store, reg, models, page) = published(&pool).await;
    for (table, condition, change) in [
        (
            "comparison_input",
            "job_id=$1 AND ordinal=0",
            "content=content||'{\"synthetic_changed_body\":true}'::jsonb",
        ),
        (
            "comparison_training",
            "job_id=$1",
            "content=content||'{\"synthetic_changed_body\":true}'::jsonb",
        ),
        (
            "comparison_model",
            "job_id=$1 AND baseline='B1'",
            "content=content||'{\"synthetic_changed_body\":true}'::jsonb",
        ),
        (
            "comparison_training",
            "job_id=$1",
            "committed_at=committed_at+interval '1 microsecond'",
        ),
        (
            "comparison_model",
            "job_id=$1 AND baseline='B0'",
            "committed_at=committed_at+interval '1 microsecond'",
        ),
        (
            "comparison_intent",
            "job_id=$1",
            "header=header||'{\"synthetic_changed_body\":true}'::jsonb",
        ),
        (
            "m1_job",
            "id=$1",
            "created_at=created_at+interval '1 microsecond'",
        ),
    ] {
        fault(
            &pool,
            &store,
            &reg,
            &models,
            &page,
            (table, condition, Some(change)),
        )
        .await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_publication_rejects_missing_page_model_reference_receipt_and_attempt(
    pool: PgPool,
) {
    let (store, reg, models, page) = published(&pool).await;
    for (table, condition) in [
        ("comparison_prediction_batch", "job_id=$1"),
        ("comparison_prediction_model", "job_id=$1 AND baseline='B6'"),
        ("comparison_model", "job_id=$1 AND baseline='B6'"),
        ("m1_committed_unit", "job_id=$1 AND ordinal=8"),
        ("m1_attempt", "job_id=$1 AND generation=4"),
        ("comparison_input", "job_id=$1 AND ordinal=0"),
        ("comparison_statistics_batch", "job_id=$1 AND ordinal=0"),
    ] {
        fault(
            &pool,
            &store,
            &reg,
            &models,
            &page,
            (table, condition, None),
        )
        .await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_publication_rejects_changed_reference_owner_and_clock(pool: PgPool) {
    let (store, reg, models, page) = published(&pool).await;
    for (table, condition, change) in [
        (
            "comparison_prediction_model",
            "job_id=$1 AND baseline='B6'",
            "model_hash=repeat('f',64)",
        ),
        (
            "comparison_prediction_model",
            "job_id=$1 AND baseline='B6'",
            "model_ordinal=1",
        ),
        (
            "m1_attempt",
            "job_id=$1 AND generation=4",
            "owner_token=gen_random_uuid()",
        ),
        (
            "m1_attempt",
            "job_id=$1 AND generation=4",
            "started_at=ended_at",
        ),
        (
            "m1_attempt",
            "job_id=$1 AND generation=4",
            "ended_at=started_at",
        ),
        (
            "m1_committed_unit",
            "job_id=$1 AND ordinal=8",
            "generation=3",
        ),
        (
            "m1_committed_unit",
            "job_id=$1 AND ordinal=8",
            "committed_at=clock_timestamp()+interval '1 day'",
        ),
        (
            "comparison_prediction_batch",
            "job_id=$1",
            "committed_at=clock_timestamp()+interval '1 day'",
        ),
    ] {
        fault(
            &pool,
            &store,
            &reg,
            &models,
            &page,
            (table, condition, Some(change)),
        )
        .await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_publication_future_ordered_publication_cannot_pass_read_clock(
    pool: PgPool,
) {
    let (store, reg, models, page) = published(&pool).await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_attempt SET started_at=transaction_timestamp()+interval '1 day',ended_at=NULL,outcome=NULL WHERE job_id=$1 AND generation=4").bind(reg.job_id()).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE comparison_prediction_batch SET committed_at=transaction_timestamp()+interval '1 day 1 minute' WHERE job_id=$1").bind(reg.job_id()).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE m1_committed_unit SET committed_at=transaction_timestamp()+interval '1 day 2 minutes' WHERE job_id=$1 AND ordinal=8").bind(reg.job_id()).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let ordered: bool = sqlx::query_scalar("SELECT a.started_at<=p.committed_at AND p.committed_at<=u.committed_at AND a.ended_at IS NULL FROM comparison_prediction_batch p JOIN m1_attempt a ON a.job_id=p.job_id AND a.generation=p.generation JOIN m1_committed_unit u ON u.job_id=p.job_id AND u.ordinal=p.ordinal WHERE p.job_id=$1").bind(reg.job_id()).fetch_one(&pool).await.unwrap();
    assert!(ordered);
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .comparison_prediction_publication(&reg, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_prediction_publication_cannot_precede_actual_model_receipts(pool: PgPool) {
    let (store, reg, models, page) = published(&pool).await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_attempt SET started_at=(SELECT created_at FROM m1_job WHERE id=$1) WHERE job_id=$1 AND generation=4").bind(reg.job_id()).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE comparison_prediction_batch SET committed_at=(SELECT created_at FROM m1_job WHERE id=$1)+interval '1 microsecond' WHERE job_id=$1").bind(reg.job_id()).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let own_times_valid: bool = sqlx::query_scalar("SELECT a.started_at<=p.committed_at AND p.committed_at<=u.committed_at AND u.committed_at<=a.ended_at FROM comparison_prediction_batch p JOIN m1_attempt a ON a.job_id=p.job_id AND a.generation=p.generation JOIN m1_committed_unit u ON u.job_id=p.job_id AND u.ordinal=p.ordinal WHERE p.job_id=$1").bind(reg.job_id()).fetch_one(&pool).await.unwrap();
    assert!(own_times_valid);
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .comparison_prediction_publication(&reg, &models, &page, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}
