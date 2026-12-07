//! Actual write boundaries, using the same complete immutable source data.
use super::competition::{PreparedGate, query, revision, state};
use dx::{
    application::{
        error::AppError,
        validation_first_evaluation::ValidationFirstEvaluationRepository,
        validation_history_children::prepare_validation_history_children,
        validation_history_complete::{ValidationHistoryQuery, ValidationHistoryRepository},
        validation_holdout_encoding::prepare_validation_holdout_encoding,
        validation_observation_scope::ValidationObservationKey,
        validation_protocol::ValidationProtocolRequest,
        validation_registration::{
            ValidationRegistrationQuery, ValidationRegistrationRepository,
            ValidationRegistrationRequest,
        },
        validation_registration_scope::{
            ValidationRegistrationScopeQuery, ValidationRegistrationScopeRepository,
        },
        validation_source_history::ValidationSourceHistoryQuery,
    },
    domain::{error::DomainError, validation_rules::ValidationRules},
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

// Prepare through the actual public readers/encoder to position each exhausted
// resource at the write boundary. The three completed read commits and a real
// writer ROLLBACK are separately required, so an earlier rejection cannot pass.
pub(super) async fn preparation_totals(store: &PgStore, id: Uuid) -> (usize, usize) {
    let clock = Instant::now();
    println!("preparation measurement pid={} start", std::process::id());
    let reserved = 65536;
    let original = store
        .validation_registration(
            ValidationRegistrationQuery {
                job_id: id,
                reserved_bytes: reserved,
                previous_source_bytes: 8,
                previous_visits: 1,
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    println!(
        "preparation registration finished {:.3}s",
        clock.elapsed().as_secs_f64()
    );
    let scopes = store
        .validation_registration_scopes(
            ValidationRegistrationScopeQuery {
                registration: &original,
                reserved_bytes: reserved,
                previous_source_bytes: original.source_bytes_used(),
                previous_visits: original.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    println!(
        "preparation scopes finished {:.3}s",
        clock.elapsed().as_secs_f64()
    );
    let children = prepare_validation_history_children(
        &original,
        &scopes,
        reserved,
        scopes.reference_visits(),
        &|| Ok(()),
    )
    .unwrap();
    let visits = children.reference_visits();
    drop(original);
    println!(
        "preparation complete history starts {:.3}s",
        clock.elapsed().as_secs_f64()
    );
    let history = store
        .validation_history(
            ValidationHistoryQuery {
                sources: ValidationSourceHistoryQuery {
                    scopes: &scopes,
                    reserved_bytes: reserved,
                    previous_source_bytes: scopes.source_bytes_used(),
                    previous_visits: visits,
                    timeout_seconds: 300,
                },
                children,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    println!(
        "preparation complete history finished {:.3}s",
        clock.elapsed().as_secs_f64()
    );
    let visits = history.reference_visits() + history.original().catalog().len();
    let encoding =
        prepare_validation_holdout_encoding(&history, &scopes, reserved, visits, &|| Ok(()))
            .unwrap();
    println!(
        "preparation encoding finished {:.3}s",
        clock.elapsed().as_secs_f64()
    );
    (history.source_bytes_used(), encoding.reference_visits())
}

async fn backend(pool: &PgPool, pid: i32, locked: bool) {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let ready: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND CASE WHEN $2 THEN wait_event_type='Lock' AND cardinality(pg_blocking_pids(pid))>0 ELSE state='idle' AND query='ROLLBACK' END)")
            .bind(pid).bind(locked).fetch_one(pool).await.unwrap();
        if ready {
            return;
        }
        assert!(
            Instant::now() < end,
            "backend did not reach {}",
            if locked {
                "actual write lock"
            } else {
                "completed writer rollback"
            }
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub(super) async fn exercise(
    pool: &PgPool,
    request: ValidationProtocolRequest,
    protected: &[ValidationObservationKey],
) {
    let store = PgStore::for_fixtures(pool.clone());
    let id = store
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
        .unwrap()
        .job()
        .id;
    let untouched = state(pool, id).await;
    assert!(
        untouched
            .iter()
            .all(|rows| rows.as_array().unwrap().is_empty())
    );
    let before = revision(pool).await;
    let (bytes, visits) = preparation_totals(&store, id).await;
    assert!(bytes > 8 && visits > 1);
    println!(
        "actual preparation totals: {bytes} bytes/{visits} visits; testing short-write resource exhaustion"
    );
    let rules = ValidationRules::baseline();
    for resource in ["bytes", "visits"] {
        let gate = PreparedGate::new(pool).await;
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&gate.pool)
            .await
            .unwrap();
        let reader = PgStore::for_fixtures(gate.pool.clone());
        let mut q = query(id);
        let expected = if resource == "bytes" {
            q.previous_source_bytes = rules.maximum_source_bytes - bytes;
            "validation_original_source_bytes"
        } else {
            q.previous_visits = rules.maximum_visits - visits;
            "validation_original_visits"
        };
        let mut pending =
            tokio::spawn(async move { reader.validation_first_evaluation(q, &|| Ok(())).await });
        tokio::select! {
            _ = gate.reached.notified() => {},
            result = &mut pending => panic!("budget rejected before complete preparation: {}", result.unwrap().map(|_| "unexpected success".to_owned()).unwrap_or_else(|e| e.code().to_owned())),
            _ = tokio::time::sleep(Duration::from_secs(300)) => panic!("budget preparation gate not reached"),
        }
        assert_eq!(gate.commits.load(Ordering::SeqCst), 3);
        gate.release.notify_one();
        let failure = pending.await.unwrap().unwrap_err();
        assert!(
            matches!(&failure, AppError::Domain(e) if e.code == "capacity_exceeded" && e.field == expected),
            "{failure:?}"
        );
        backend(pool, pid, false).await;
        gate.pool.close().await;
        assert_eq!(state(pool, id).await, untouched);
        assert_eq!(revision(pool).await, before);
        println!(
            "actual short write: {resource} exhausted after complete reads; writer ROLLBACK and original state preserved"
        );
    }
    for cancel in [true, false] {
        let gate = PreparedGate::new(pool).await;
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&gate.pool)
            .await
            .unwrap();
        let reader = PgStore::for_fixtures(gate.pool.clone());
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        let mut pending = tokio::spawn(async move {
            reader
                .validation_first_evaluation(query(id), &|| {
                    if flag.load(Ordering::SeqCst) {
                        Err(
                            DomainError::new("cancelled", "synthetic_first_write", "cancelled")
                                .into(),
                        )
                    } else {
                        Ok(())
                    }
                })
                .await
        });
        tokio::select! {
            _ = gate.reached.notified() => {},
            result = &mut pending => panic!("Start ended before write gate: {}", result.unwrap().map(|_| "unexpected success".to_owned()).unwrap_or_else(|e| e.code().to_owned())),
            _ = tokio::time::sleep(Duration::from_secs(300)) => panic!("write gate not reached"),
        }
        assert_eq!(gate.commits.load(Ordering::SeqCst), 3);
        let mut lock = pool.begin().await.unwrap();
        sqlx::query("SELECT id FROM m1_job WHERE id=$1 FOR UPDATE")
            .bind(id)
            .execute(&mut *lock)
            .await
            .unwrap();
        gate.release.notify_one();
        backend(pool, pid, true).await;
        let failure = if cancel {
            stopped.store(true, Ordering::SeqCst);
            tokio::time::timeout(Duration::from_secs(2), pending)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err()
        } else {
            tokio::time::timeout(Duration::from_secs(5), pending)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err()
        };
        if cancel {
            assert_eq!(failure.code(), "cancelled");
        } else {
            assert!(
                matches!(failure, AppError::Storage { ref code, .. } if code == "55P03"),
                "{failure:?}"
            );
        }
        lock.rollback().await.unwrap();
        gate.pool.close().await;
        assert_eq!(state(pool, id).await, untouched);
        assert_eq!(revision(pool).await, before);
        println!(
            "actual blocked first write: {} releases original transaction with no partial rows/revision",
            if cancel {
                "cancellation"
            } else {
                "SQL lock timeout"
            }
        );
    }
    let mut valid = query(id);
    valid.previous_source_bytes = 17;
    valid.previous_visits = 19;
    let result = store
        .validation_first_evaluation(valid, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(revision(pool).await, before + 1);
    assert_eq!(
        result.record().scopes().all_test().observations(),
        protected
    );
    assert!(result.source_bytes_used() > bytes && result.reference_visits() > visits);
    println!(
        "actual write boundaries: both cumulative budgets, blocked cancellation/lock timeout and same-parent valid retry preserve complete {} observations",
        protected.len()
    );
}
