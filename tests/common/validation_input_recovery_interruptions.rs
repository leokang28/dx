//! Actual SQL waits, cancellation and the original opening deadline, using the small saved fixture.
use dx::{
    application::{
        error::AppError,
        validation_input_restoration::{
            ValidationSavedInputReader, ValidationSavedInputRepository,
        },
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use uuid::Uuid;

fn cancelled() -> AppError {
    dx::domain::error::DomainError::new("cancelled", "synthetic_saved_recovery", "cancelled").into()
}
pub(super) async fn assert_interruptions(
    pool: &PgPool,
    one: &PgPool,
    store: &PgStore,
    id: Uuid,
    reserved: usize,
) {
    for timed in [false, true] {
        let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(one)
            .await
            .unwrap();
        let mut lock = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE validation_evaluation_source IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *lock)
            .await
            .unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let (child_flag, owned_store) = (flag.clone(), store.clone());
        let child = tokio::spawn(async move {
            let check = || {
                if child_flag.load(Ordering::SeqCst) {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            };
            let mut request = super::validation_input_restoration::query(id);
            request.reserved_bytes = reserved;
            request.timeout_seconds = if timed { 1 } else { 30 };
            owned_store
                .saved_validation_inputs(request, &check)
                .await
                .err()
                .expect("blocked recovery unexpectedly opened")
        });
        tokio::time::timeout(Duration::from_secs(3),async {
            loop {
                let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND pid=$1 AND wait_event_type='Lock')").bind(backend).fetch_one(pool).await.unwrap();
                if waiting {break;}
                assert!(!child.is_finished(),"recovery ended before reaching SQL lock");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.expect("recovery never waited on the physical source table");
        if !timed {
            flag.store(true, Ordering::SeqCst);
        }
        let result = tokio::time::timeout(Duration::from_secs(3), child)
            .await
            .unwrap()
            .unwrap();
        lock.rollback().await.unwrap();
        assert_eq!(
            result.code(),
            if timed { "work_timeout" } else { "cancelled" }
        );
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT 1")
                .fetch_one(one)
                .await
                .unwrap(),
            1
        );
    }
    let stop = AtomicBool::new(false);
    let check = || {
        if stop.load(Ordering::SeqCst) {
            Err(cancelled())
        } else {
            Ok(())
        }
    };
    let mut request = super::validation_input_restoration::query(id);
    request.reserved_bytes = reserved;
    request.timeout_seconds = 3;
    let start = Instant::now();
    let reader = store
        .saved_validation_inputs(request, &check)
        .await
        .unwrap();
    drop(reader.scan(0).await.unwrap().unwrap());
    let before = reader.usage().unwrap();
    stop.store(true, Ordering::SeqCst);
    assert_eq!(reader.scan(0).await.unwrap_err().code(), "cancelled");
    assert_eq!(reader.usage().unwrap(), before);
    stop.store(false, Ordering::SeqCst);
    drop(reader.scan(0).await.unwrap().unwrap());
    assert!(reader.usage().unwrap().source_bytes > before.source_bytes);
    tokio::time::sleep_until((start + Duration::from_millis(3025)).into()).await;
    assert_eq!(reader.scan(0).await.unwrap_err().code(), "work_timeout");
    assert_eq!(reader.close().await.unwrap_err().code(), "work_timeout");
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(one)
            .await
            .unwrap(),
        1
    );
    for timeout_seconds in [0, 301] {
        let mut request = super::validation_input_restoration::query(id);
        request.timeout_seconds = timeout_seconds;
        assert_eq!(
            store
                .saved_validation_inputs(request, &|| Ok(()))
                .await
                .err()
                .unwrap()
                .code(),
            "context_conflict"
        );
    }
    eprintln!(
        "saved recovery interruption: real SQL lock observed separately for cancel/timeout; post-open cancel keeps budget, retry and inherited deadline checked; one connection released"
    );
}
