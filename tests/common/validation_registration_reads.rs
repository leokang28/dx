//! Reuse each original schema fixture for the real readonly restoration boundary.
use super::*;
use dx::application::error::AppError;
use dx::application::validation_registration::{
    ValidationRegistration, ValidationRegistrationQuery, ValidationRegistrationRepository,
};
use dx::domain::validation_rules::ValidationRules;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

fn query(id: Uuid) -> ValidationRegistrationQuery {
    ValidationRegistrationQuery {
        job_id: id,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
        timeout_seconds: 300,
    }
}
pub(super) async fn read(
    store: &PgStore,
    id: Uuid,
) -> dx::application::error::Result<ValidationRegistration> {
    store.validation_registration(query(id), &|| Ok(())).await
}

pub(super) async fn exercise(
    pool: &PgPool,
    store: &PgStore,
    one: &PgPool,
    original: &ValidationRegistration,
    input: &ValidationPreparationEncoding,
) {
    let id = original.job().id;
    let rules = ValidationRules::baseline();
    let plain = read(store, id).await.unwrap();
    for case in 0..3 {
        let mut q = query(id);
        match case {
            0 => q.reserved_bytes = rules.maximum_frozen_bytes,
            1 => {
                q.previous_source_bytes = rules.maximum_source_bytes - plain.source_bytes_used() + 1
            }
            2 => q.previous_visits = rules.maximum_visits - plain.reference_visits() + 1,
            _ => unreachable!(),
        }
        assert_eq!(
            store
                .validation_registration(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let mut exact = query(id);
    exact.previous_source_bytes = rules.maximum_source_bytes - plain.source_bytes_used();
    exact.previous_visits = rules.maximum_visits - plain.reference_visits();
    let exact = store
        .validation_registration(exact, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(exact.source_bytes_used(), rules.maximum_source_bytes);
    assert_eq!(exact.reference_visits(), rules.maximum_visits);
    drop((plain, exact));
    assert_eq!(
        read(store, Uuid::new_v4()).await.unwrap_err().code(),
        "not_found"
    );

    // These corruptions keep published roots unchanged. The actual reader must compare
    // complete physical bodies and independent relational columns, not trust their hashes.
    for (table, column, suffix, changed) in [
        (
            "validation_intent",
            "payload",
            "",
            "jsonb_set(payload,'{random_seed}','\"ffffffffffffffff\"')",
        ),
        (
            "validation_scenario",
            "declaration",
            "AND ordinal=0",
            "declaration-'fold_id'",
        ),
        (
            "validation_stage",
            "content",
            "AND ordinal=0",
            "content-'content_hash'",
        ),
        (
            "validation_stage",
            "content_hash",
            "AND ordinal=0",
            "repeat('f',64)",
        ),
        (
            "validation_preparation_source",
            "source_index_hash",
            "AND ordinal=0",
            "repeat('f',64)",
        ),
        (
            "validation_preparation",
            "content",
            "",
            "jsonb_set(content,'{sources,0,source_index_hash}',to_jsonb(repeat('f',64)))",
        ),
        (
            "validation_preparation",
            "recorded_at",
            "",
            "'1970-01-01T00:00:00Z'::timestamptz",
        ),
    ] {
        corrupt_cell(pool, store, id, table, column, suffix, changed).await;
    }
    if input.mode() == "registered_run" {
        corrupt_cell(
            pool,
            store,
            id,
            "validation_child_reservation",
            "declaration",
            "AND source_ordinal=0 AND kind='research_experiment'",
            "declaration-'intent_key'",
        )
        .await;
        corrupt_cell(
            pool,
            store,
            id,
            "validation_child_reservation",
            "reserved_at",
            "AND source_ordinal=0 AND kind='research_experiment'",
            "'1970-01-01T00:00:00Z'::timestamptz",
        )
        .await;
    }
    blocked(pool, store, one, id).await;
    // A valid terminal parent is readable without resetting its state, clock, reason or document.
    sqlx::query("UPDATE m1_job SET state='cancelled',last_error='synthetic complete original reason' WHERE id=$1")
        .bind(id).execute(pool).await.unwrap();
    let terminal = read(store, id).await.unwrap();
    assert_eq!(terminal.job().state, "cancelled");
    assert_eq!(
        terminal.job().last_error.as_deref(),
        Some("synthetic complete original reason")
    );
    assert_eq!(terminal.registered_at(), original.registered_at());
    assert_eq!(terminal.prepared_at(), original.prepared_at());
    assert_eq!(terminal.document().content(), original.document().content());
}

async fn corrupt_cell(
    pool: &PgPool,
    store: &PgStore,
    id: Uuid,
    table: &str,
    column: &str,
    suffix: &str,
    changed: &str,
) {
    let request: Value =
        sqlx::query_scalar("SELECT content->'request' FROM validation_preparation WHERE job_id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    let request = serde_json::from_value(request).unwrap();
    let original: Value = sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT to_jsonb(t)->'{column}' FROM {table} t WHERE job_id=$1 {suffix}"
    )))
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role='replica'")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query(AssertSqlSafe(format!(
            "UPDATE {table} SET {column}={changed} WHERE job_id=$1 {suffix}"
        )))
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected(),
        1
    );
    tx.commit().await.unwrap();
    let error = read(store, id).await.unwrap_err();
    assert_eq!(
        error.code(),
        "context_conflict",
        "{table}.{column}: {error}"
    );
    let retry_error = store
        .create_validation_job(
            dx::application::validation_registration::ValidationRegistrationRequest {
                request: &request,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap_err();
    assert_eq!(
        retry_error.code(),
        "context_conflict",
        "retry skipped complete original verification"
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role='replica'")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(AssertSqlSafe(format!("UPDATE {table} SET {column}=(jsonb_populate_record(NULL::{table},jsonb_build_object('{column}',$2::jsonb))).{column} WHERE job_id=$1 {suffix}")))
        .bind(id).bind(original).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    read(store, id).await.unwrap();
}

async fn blocked(pool: &PgPool, store: &PgStore, one: &PgPool, id: Uuid) {
    let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_preparation IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let (reader, flag) = (store.clone(), stop.clone());
    let child = tokio::spawn(async move {
        reader
            .validation_registration(query(id), &|| {
                if flag.load(Ordering::SeqCst) {
                    Err(dx::domain::error::DomainError::new(
                        "cancelled",
                        "synthetic_check",
                        "cancelled",
                    )
                    .into())
                } else {
                    Ok(())
                }
            })
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND datname=current_database() AND wait_event_type='Lock')")
                .bind(backend).fetch_one(pool).await.unwrap();
            if waiting { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("reader never reached actual PostgreSQL lock wait");
    stop.store(true, Ordering::SeqCst);
    let error = tokio::time::timeout(Duration::from_secs(2), child)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(error.code(), "cancelled");
    let mut timed = query(id);
    timed.timeout_seconds = 1;
    assert!(matches!(
        store.validation_registration(timed, &|| Ok(())).await,
        Err(AppError::WorkTimeout)
    ));
    lock.rollback().await.unwrap();
    read(store, id).await.unwrap();
}
