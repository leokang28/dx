mod common;
use dx::{
    application::{replay::JobRepository, worker::run_worker},
    domain::replay::RetryPolicy,
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use tokio::{
    sync::watch,
    time::{Duration, timeout},
};
#[sqlx::test]
async fn worker_executes_and_stop_before_claim_keeps_queue_untouched(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let job = common::create_job(&store, "worker-test").await;
    let (_send, stop) = watch::channel(true);
    run_worker(&store, stop, true).await.unwrap();
    assert_eq!(store.job(job.id).await.unwrap().attempt_count, 0);
    let (_send, stop) = watch::channel(false);
    run_worker(&store, stop, true).await.unwrap();
    assert_eq!(store.job(job.id).await.unwrap().state, "succeeded");
}
#[sqlx::test]
async fn heartbeat_survives_inflight_read_and_shutdown_finishes_only_current_unit(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let first = common::create_job_with_retry(
        &store,
        "graceful-first",
        RetryPolicy {
            lease_seconds: 3,
            heartbeat_seconds: 1,
            unit_timeout_seconds: 5,
            ..RetryPolicy::default()
        },
    )
    .await;
    let second = common::create_job(&store, "graceful-second").await;
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE fact_revision IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let (send, stop) = watch::channel(false);
    let worker_store = store.clone();
    let task = tokio::spawn(async move { run_worker(&worker_store, stop, false).await });
    timeout(Duration::from_secs(3), async {
        loop {
            let reading: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND pid<>pg_backend_pid() AND wait_event_type='Lock' AND query LIKE '%FROM dataset_member%')")
                .fetch_one(&pool).await.unwrap();
            if store.job(first.id).await.unwrap().state == "running" && reading {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let initial: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT heartbeat_at FROM replay_job WHERE id=$1")
            .bind(first.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    send.send(true).unwrap();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let renewed: bool = sqlx::query_scalar(
        "SELECT heartbeat_at>$2+interval '0.5 second' FROM replay_job WHERE id=$1",
    )
    .bind(first.id)
    .bind(initial)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(renewed);
    blocker.rollback().await.unwrap();
    timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(store.job(first.id).await.unwrap().state, "succeeded");
    assert_eq!(store.job(second.id).await.unwrap().attempt_count, 0);
}

#[sqlx::test]
async fn heartbeat_waiting_on_commit_does_not_stop_the_lock_owner(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job_with_retry(
        &store,
        "commit-heartbeat",
        RetryPolicy {
            heartbeat_seconds: 1,
            unit_timeout_seconds: 10,
            ..Default::default()
        },
    )
    .await;
    sqlx::raw_sql("CREATE FUNCTION block_snapshot_commit() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN PERFORM pg_advisory_xact_lock(71424); RETURN NEW; END $$; CREATE TRIGGER commit_barrier BEFORE INSERT ON input_snapshot FOR EACH ROW EXECUTE FUNCTION block_snapshot_commit()").execute(&pool).await.unwrap();
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(71424)")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let (_send, stop) = watch::channel(false);
    let worker_store = store.clone();
    let task = tokio::spawn(async move { run_worker(&worker_store, stop, true).await });
    timeout(Duration::from_secs(5),async {loop {
        let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock' AND query LIKE 'SELECT * FROM replay_job WHERE id=$1 AND state=%')").fetch_one(&pool).await.unwrap();
        if blocked {break;}tokio::time::sleep(Duration::from_millis(10)).await;
    }}).await.unwrap();
    blocker.commit().await.unwrap();
    timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(store.job(job.id).await.unwrap().state, "succeeded");
}
