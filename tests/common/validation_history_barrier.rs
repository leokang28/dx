//! Reuse actual M0-M4 fixtures; these assertions prove commit visibility, not prior-use semantics.
use super::*;
use dx::application::{comparison_runs::ComparisonRepository, research_runs::ResearchRepository};
use sqlx::{Postgres, Transaction};
use std::time::{Duration, Instant};

pub(super) async fn revision(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT revision FROM validation_history_revision WHERE singleton")
        .fetch_one(pool)
        .await
        .unwrap()
}
async fn tx_revision(tx: &mut Transaction<'_, Postgres>) -> i64 {
    sqlx::query_scalar("SELECT revision FROM validation_history_revision WHERE singleton")
        .fetch_one(&mut **tx)
        .await
        .unwrap()
}
fn code(error: sqlx::Error, expected: &str) {
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some(expected),
        "{error}"
    );
}
pub(super) async fn copy_research(
    tx: &mut Transaction<'_, Postgres>,
    original: Uuid,
    id: Uuid,
    complete: bool,
) -> Result<(), sqlx::Error> {
    // Intent keys are transport identities; original business/input hashes and all sources stay exact.
    sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) SELECT $2,kind,$2::text,request_hash,manifest_id,retry,build_fingerprint,total_units,clock_timestamp()+interval '1 hour' FROM m1_job WHERE id=$1")
        .bind(original).bind(id).execute(&mut **tx).await?;
    sqlx::query("INSERT INTO research_intent(job_id,business_hash,payload,frozen_input,input_hash,expected_sources,expected_samples,expected_batches) SELECT $2,business_hash,jsonb_set(payload,'{intent_key}',to_jsonb($2::text)),frozen_input,input_hash,expected_sources,expected_samples,expected_batches FROM research_intent WHERE job_id=$1")
        .bind(original).bind(id).execute(&mut **tx).await?;
    if complete {
        sqlx::query("INSERT INTO research_source SELECT $2,ordinal,history_parent_id,history_day,report_id,episode_run_id,as_of,source_hash,day_hash,candidate_hash FROM research_source WHERE job_id=$1")
            .bind(original).bind(id).execute(&mut **tx).await?;
    }
    Ok(())
}
async fn blocked(pool: &PgPool, pid: i32) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND wait_event_type='Lock' AND cardinality(pg_blocking_pids(pid))>0)")
            .bind(pid).fetch_one(pool).await.unwrap();
        if waiting {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "backend {pid} never reached the expected lock"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
async fn absent(pool: &PgPool, id: Uuid) {
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_job WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap(),
        0
    );
}

pub(super) async fn exercise(pool: PgPool, store: PgStore, comparison: Uuid) {
    // Keep the parent fixture on the default stack; no global stack increase.
    tokio::spawn(async move { exercise_inner(&pool, &store, comparison).await })
        .await
        .unwrap();
}
async fn exercise_inner(pool: &PgPool, store: &PgStore, comparison: Uuid) {
    let request = store
        .comparison_registration(comparison)
        .await
        .unwrap()
        .request()
        .clone();
    let research = request.original.job_id;
    let old = serde_json::to_value(store.research_registration(research).await.unwrap()).unwrap();
    let initial = revision(pool).await;
    assert!(
        initial > 0,
        "real existing research/comparison writers must participate"
    );
    for expected in [None, Some(-1_i64)] {
        code(
            sqlx::query("SELECT lock_validation_history($1)")
                .bind(expected)
                .execute(pool)
                .await
                .unwrap_err(),
            "22023",
        );
    }
    for statement in [
        "DELETE FROM validation_history_revision",
        "INSERT INTO validation_history_revision VALUES(true,0)",
    ] {
        code(
            sqlx::query(statement).execute(pool).await.unwrap_err(),
            "55000",
        );
    }
    for statement in [
        "UPDATE validation_history_revision SET revision=revision",
        "UPDATE validation_history_revision SET revision=revision+2",
        "UPDATE validation_history_revision SET revision=revision-1",
    ] {
        code(
            sqlx::query(statement).execute(pool).await.unwrap_err(),
            "23514",
        );
    }
    for statement in [
        "INSERT INTO research_intent SELECT * FROM research_intent WHERE false",
        "INSERT INTO comparison_intent SELECT * FROM comparison_intent WHERE false",
        "INSERT INTO m1_committed_unit SELECT * FROM m1_committed_unit WHERE false",
        "INSERT INTO validation_holdout_start SELECT * FROM validation_holdout_start WHERE false",
        "INSERT INTO m1_committed_unit SELECT * FROM m1_committed_unit LIMIT 1 ON CONFLICT DO NOTHING",
    ] {
        sqlx::query(statement).execute(pool).await.unwrap();
    }
    assert_eq!(
        revision(pool).await,
        initial,
        "empty statements/retries are not new evidence"
    );

    // A genuine writer can finish while a read-only scan holds its old snapshot.
    let mut snapshot = pool.begin().await.unwrap();
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *snapshot)
        .await
        .unwrap();
    assert_eq!(tx_revision(&mut snapshot).await, initial);
    let mut writer = pool.begin().await.unwrap();
    let first = Uuid::new_v4();
    copy_research(&mut writer, research, first, true)
        .await
        .unwrap();
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *writer)
        .await
        .unwrap();
    assert_eq!(tx_revision(&mut writer).await, initial + 1);
    assert_eq!(tx_revision(&mut snapshot).await, initial);
    absent(pool, first).await;
    let (send, recv) = tokio::sync::oneshot::channel();
    let fence_pool = pool.clone();
    let pending_fence = tokio::spawn(async move {
        let mut tx = fence_pool.begin().await.unwrap();
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        send.send(pid).unwrap();
        let result = sqlx::query("SELECT lock_validation_history($1)")
            .bind(initial)
            .execute(&mut *tx)
            .await;
        tx.rollback().await.unwrap();
        result
    });
    blocked(pool, recv.await.unwrap()).await;
    writer.commit().await.unwrap();
    code(pending_fence.await.unwrap().unwrap_err(), "40001");
    assert_eq!(revision(pool).await, initial + 1);
    assert_eq!(
        tx_revision(&mut snapshot).await,
        initial,
        "snapshot silently refreshed"
    );
    code(
        sqlx::query("SELECT lock_validation_history($1)")
            .bind(initial)
            .execute(&mut *snapshot)
            .await
            .unwrap_err(),
        "40001",
    );
    snapshot.rollback().await.unwrap();
    store.research_registration(first).await.unwrap();

    // Once a matching final fence is held, an old writer cannot pass its commit.
    let current = revision(pool).await;
    let mut fence = pool.begin().await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT lock_validation_history($1)")
            .bind(current)
            .fetch_one(&mut *fence)
            .await
            .unwrap(),
        current
    );
    let next = Uuid::new_v4();
    let (send, recv) = tokio::sync::oneshot::channel();
    let writer_pool = pool.clone();
    let pending_writer = tokio::spawn(async move {
        let mut tx = writer_pool.begin().await.unwrap();
        let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        send.send(pid).unwrap();
        copy_research(&mut tx, research, next, true).await.unwrap();
        tx.commit().await.unwrap();
    });
    blocked(pool, recv.await.unwrap()).await;
    absent(pool, next).await;
    assert_eq!(
        revision(pool).await,
        current,
        "ordinary reads must not wait for the fence"
    );
    let timed_id = Uuid::new_v4();
    let mut timed = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL lock_timeout='40ms'")
        .execute(&mut *timed)
        .await
        .unwrap();
    code(
        copy_research(&mut timed, research, timed_id, true)
            .await
            .unwrap_err(),
        "55P03",
    );
    timed.rollback().await.unwrap();
    absent(pool, timed_id).await;
    fence.commit().await.unwrap();
    pending_writer.await.unwrap();
    assert_eq!(revision(pool).await, current + 1);
    store.research_registration(next).await.unwrap();

    // Rollback and deferred completeness failure roll the token back with the facts.
    for complete in [true, false] {
        let before = revision(pool).await;
        let id = Uuid::new_v4();
        let mut tx = pool.begin().await.unwrap();
        copy_research(&mut tx, research, id, complete)
            .await
            .unwrap();
        assert_eq!(tx_revision(&mut tx).await, before + 1);
        assert_eq!(revision(pool).await, before);
        if complete {
            tx.rollback().await.unwrap();
        } else {
            code(tx.commit().await.unwrap_err(), "23514");
        }
        assert_eq!(revision(pool).await, before);
        absent(pool, id).await;
    }
    // Neither mutable scheduler progress nor an unrelated receipt is a new frozen M4 use.
    let before = revision(pool).await;
    sqlx::query("UPDATE m1_job SET updated_at=clock_timestamp(),state='cancelled' WHERE id=$1")
        .bind(next)
        .execute(pool)
        .await
        .unwrap();
    let mut unrelated = pool.begin().await.unwrap();
    let inserted = sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation,input_unit_id) SELECT u.job_id,2048,u.generation,u.input_unit_id FROM m1_committed_unit u JOIN m1_job j ON j.id=u.job_id WHERE j.kind NOT IN ('research_experiment','research_comparison','research_validation') LIMIT 1")
        .execute(&mut *unrelated).await.unwrap();
    assert_eq!(
        inserted.rows_affected(),
        1,
        "fixture lacks a real M0-M3 receipt"
    );
    assert_eq!(tx_revision(&mut unrelated).await, before);
    unrelated.rollback().await.unwrap();
    assert_eq!(revision(pool).await, before);

    // Exercise actual public old registration and worker publication paths, not just SQL copies.
    let mut original_request = store.research_registration(research).await.unwrap().request;
    original_request.intent_key = "synthetic-history-barrier-research".into();
    original_request.retry.lease_seconds = 300;
    let id = store
        .create_research_job(&original_request)
        .await
        .unwrap()
        .id;
    assert_eq!(revision(pool).await, before + 1);
    assert_eq!(
        store
            .create_research_job(&original_request)
            .await
            .unwrap()
            .id,
        id
    );
    assert_eq!(revision(pool).await, before + 1);
    run_and_check_receipts(pool, store, id).await;
    let mut comparison_request = request;
    comparison_request.intent_key = "synthetic-history-barrier-comparison".into();
    comparison_request.retry.lease_seconds = 300;
    let before = revision(pool).await;
    let id = store
        .create_comparison_job(&comparison_request)
        .await
        .unwrap()
        .id;
    assert_eq!(revision(pool).await, before + 1);
    assert_eq!(
        store
            .create_comparison_job(&comparison_request)
            .await
            .unwrap()
            .id,
        id
    );
    assert_eq!(revision(pool).await, before + 1);
    run_and_check_receipts(pool, store, id).await;
    assert_eq!(
        serde_json::to_value(store.research_registration(research).await.unwrap()).unwrap(),
        old
    );
    let latest = revision(pool).await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT lock_validation_history($1)")
            .bind(latest)
            .fetch_one(pool)
            .await
            .unwrap(),
        latest
    );
    println!(
        "history revision: actual old registration/workers, stale RR and pending commit rejected; final fence blocks writers, rollback/timeout preserve facts, unchanged token accepted"
    );
}
async fn run_and_check_receipts(pool: &PgPool, store: &PgStore, id: Uuid) {
    let before = revision(pool).await;
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(id))
        .await
        .unwrap();
    assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
    let receipts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(receipts > 0);
    assert_eq!(revision(pool).await, before + receipts);
}
