//! Extend existing complete-body fixtures; no second upstream scenario is constructed.
use super::*;
use dx::application::{
    comparison_body_queries::ComparisonSummaryView,
    comparison_queries::{ComparisonQueryRepository, ComparisonReadContext, ComparisonViewRequest},
    validation_comparison_original::{
        ValidationComparisonOriginalQuery, ValidationComparisonOriginalRepository,
    },
};
use dx::domain::validation_rules::ValidationRules;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

fn query(context: &ComparisonReadContext) -> ValidationComparisonOriginalQuery<'_> {
    ValidationComparisonOriginalQuery {
        context,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
        timeout_seconds: 300,
    }
}
pub(super) async fn assert_complete(pool: &PgPool, expected: &ComparisonSummaryView) {
    let read_pool = super::comparison_body_queries::readonly(pool).await;
    let reader = PgStore::new(read_pool.clone());
    let context = &expected.context;
    let before = super::research_registration::old_products(pool).await;
    let result = reader
        .validation_comparison_original(query(context), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(result.summary()).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
    assert_eq!(&result.origin().view().context, context);
    let frozen: serde_json::Value =
        sqlx::query_scalar("SELECT frozen_input FROM research_intent WHERE job_id=$1")
            .bind(result.research().job_id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::to_value(&result.research().prepared).unwrap(),
        frozen
    );
    assert_eq!(
        result.origin().view().original.capabilities,
        result.research().prepared.source.capabilities.matrix
    );
    assert!(
        result.source_bytes_used() > 0
            && result.reference_visits() > 0
            && result.retained_bytes() > 0
    );
    let rules = ValidationRules::baseline();
    let mut exact = query(context);
    exact.previous_source_bytes = rules.maximum_source_bytes - result.source_bytes_used();
    exact.previous_visits = rules.maximum_visits - result.reference_visits();
    let repeat = reader
        .validation_comparison_original(exact, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(repeat.source_bytes_used(), rules.maximum_source_bytes);
    assert_eq!(repeat.reference_visits(), rules.maximum_visits);
    assert_eq!(
        serde_json::to_value(repeat.summary()).unwrap(),
        serde_json::to_value(result.summary()).unwrap()
    );
    assert_eq!(
        serde_json::to_value(repeat.research()).unwrap(),
        serde_json::to_value(result.research()).unwrap()
    );
    drop(repeat);
    for bytes in [true, false] {
        let mut short = query(context);
        if bytes {
            short.previous_source_bytes =
                rules.maximum_source_bytes - result.source_bytes_used() + 1;
        } else {
            short.previous_visits = rules.maximum_visits - result.reference_visits() + 1;
        }
        assert_eq!(
            reader
                .validation_comparison_original(short, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let mut full = query(context);
    full.reserved_bytes = rules.maximum_frozen_bytes;
    assert_eq!(
        reader
            .validation_comparison_original(full, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let early = reader
        .comparison_view(&ComparisonViewRequest {
            job_id: context.job_id,
            read_as_of: context.read_as_of,
            through_units: Some(context.through_units - 1),
        })
        .await
        .unwrap();
    assert_eq!(
        reader
            .validation_comparison_original(query(&early.context), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    for limit in [0, 301] {
        let mut invalid = query(context);
        invalid.timeout_seconds = limit;
        assert_eq!(
            reader
                .validation_comparison_original(invalid, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    // One fixture proves interruption while the original SQL is actually blocked, not just a pre-call callback.
    if result.origin().view().original.counts.registered > 0 {
        assert_interrupted(pool, &reader, &read_pool, context).await;
        Box::pin(assert_same_snapshot(pool, &reader, &read_pool, expected)).await;
    }
    assert_eq!(
        super::research_registration::old_products(pool).await,
        before
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM validation_intent")
            .fetch_one(pool)
            .await
            .unwrap(),
        0
    );
    eprintln!(
        "complete comparison original: samples={}, pages={}, charged_bytes={}, visits={}, retained={}; exact/short cumulative budgets and readonly single connection verified",
        result.origin().view().original.counts.registered,
        result.origin().view().plan.input_pages().len(),
        result.source_bytes_used(),
        result.reference_visits(),
        result.retained_bytes()
    );
    read_pool.close().await;
}

async fn assert_same_snapshot(
    pool: &PgPool,
    reader: &PgStore,
    read_pool: &PgPool,
    expected: &ComparisonSummaryView,
) {
    let context = &expected.context;
    let saved: serde_json::Value =
        sqlx::query_scalar("SELECT content FROM comparison_input WHERE job_id=$1 AND ordinal=0")
            .bind(context.job_id)
            .fetch_one(pool)
            .await
            .unwrap();
    let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(read_pool)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    // Request/original/header reads establish the snapshot before the publication gate waits here.
    sqlx::query("LOCK TABLE comparison_model IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (store, ctx) = (reader.clone(), context.clone());
    let child = tokio::spawn(async move {
        store
            .validation_comparison_original(query(&ctx), &|| Ok(()))
            .await
    });
    tokio::time::timeout(Duration::from_secs(5),async {loop {
        let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND wait_event_type='Lock' AND cardinality(pg_blocking_pids(pid))>0)")
            .bind(backend).fetch_one(pool).await.unwrap();
        if waiting {break;}tokio::time::sleep(Duration::from_millis(10)).await;
    }}).await.expect("complete comparison reader never reached the publication lock");
    // Deliberate damage in the isolated fixture. Normal writers cannot mutate these bodies.
    let mut damage = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *damage)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_input SET content=jsonb_set(content,'{header_hash}',to_jsonb(repeat('0',64))) WHERE job_id=$1 AND ordinal=0")
        .bind(context.job_id).execute(&mut *damage).await.unwrap();
    damage.commit().await.unwrap();
    lock.commit().await.unwrap();
    let scanned = child.await.unwrap();
    let later = reader
        .validation_comparison_original(query(context), &|| Ok(()))
        .await;
    let mut restore = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *restore)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_input SET content=$2 WHERE job_id=$1 AND ordinal=0")
        .bind(context.job_id)
        .bind(&saved)
        .execute(&mut *restore)
        .await
        .unwrap();
    restore.commit().await.unwrap();
    assert_eq!(later.unwrap_err().code(), "context_conflict");
    let scanned =
        scanned.expect("one complete read crossed snapshots and consumed a later damaged page");
    assert_eq!(
        serde_json::to_value(scanned.summary()).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
    assert_eq!(
        sqlx::query_scalar::<_, serde_json::Value>(
            "SELECT content FROM comparison_input WHERE job_id=$1 AND ordinal=0"
        )
        .bind(context.job_id)
        .fetch_one(pool)
        .await
        .unwrap(),
        saved
    );
    reader
        .validation_comparison_original(query(context), &|| Ok(()))
        .await
        .unwrap();
    eprintln!(
        "complete comparison snapshot: original request/result, all input pages and actual statistics/models/predictions/summary keep one RR; later same-root damage is visible only to a new read and rejected"
    );
}
pub(super) async fn assert_corrupt(store: &PgStore, context: &ComparisonReadContext) {
    assert_eq!(
        store
            .validation_comparison_original(query(context), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}
async fn assert_interrupted(
    pool: &PgPool,
    reader: &PgStore,
    read_pool: &PgPool,
    context: &ComparisonReadContext,
) {
    let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(read_pool)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE comparison_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let (store, ctx, stop) = (reader.clone(), context.clone(), flag.clone());
    let child = tokio::spawn(async move {
        store
            .validation_comparison_original(query(&ctx), &|| {
                if stop.load(Ordering::SeqCst) {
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
    tokio::time::timeout(Duration::from_secs(2),async {loop {
        let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND datname=current_database() AND wait_event_type='Lock')")
            .bind(backend).fetch_one(pool).await.unwrap();
        if waiting {break;} tokio::time::sleep(Duration::from_millis(10)).await;
    }}).await.expect("original reader never reached SQL lock");
    flag.store(true, Ordering::SeqCst);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), child)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err()
            .code(),
        "cancelled"
    );
    let mut timed = query(context);
    timed.timeout_seconds = 1;
    assert_eq!(
        reader
            .validation_comparison_original(timed, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    lock.rollback().await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(read_pool)
            .await
            .unwrap(),
        1
    );
}
