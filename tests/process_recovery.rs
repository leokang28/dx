mod common;
use dx::{application::replay::JobRepository, infrastructure::facts::PgStore};
use sqlx::{ConnectOptions, PgPool};
use std::process::{Child, Command, Stdio};
use tokio::time::{Duration, sleep, timeout};

struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn spawn(pool: &PgPool) -> Worker {
    Worker(
        Command::new(env!("CARGO_BIN_EXE_dx"))
            .env(
                "DATABASE_URL",
                pool.connect_options().to_url_lossy().as_str(),
            )
            .args(["worker", "--once"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}
async fn success(worker: &mut Worker) {
    timeout(Duration::from_secs(10), async {
        loop {
            if let Some(status) = worker.0.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("worker must terminate");
}
async fn blocked(pool: &PgPool) {
    timeout(Duration::from_secs(5),async {
        loop {
            let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND pid<>pg_backend_pid() AND wait_event_type='Lock' AND wait_event='advisory')").fetch_one(pool).await.unwrap();
            if blocked {break;}sleep(Duration::from_millis(20)).await;
        }
    }).await.expect("wait for deterministic database failure boundary");
}

#[sqlx::test]
async fn two_real_worker_processes_share_one_attempt_and_result(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "two-processes").await;
    let mut a = spawn(&pool);
    let mut b = spawn(&pool);
    success(&mut a).await;
    success(&mut b).await;
    let job = store.job(job.id).await.unwrap();
    assert_eq!(job.state, "succeeded");
    assert_eq!(job.attempt_count, 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM job_unit_receipt WHERE unit_kind='input_snapshot'",
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
}

#[sqlx::test]
async fn sigkill_during_snapshot_transaction_rolls_back_and_next_process_recovers(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "kill-before-commit").await;
    sqlx::raw_sql("CREATE FUNCTION test_pause_snapshot() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN PERFORM pg_advisory_xact_lock(4242); RETURN NEW; END; $$; CREATE TRIGGER test_pause_snapshot AFTER INSERT ON job_unit_receipt FOR EACH ROW EXECUTE FUNCTION test_pause_snapshot();").execute(&pool).await.unwrap();
    let mut barrier = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(4242)")
        .execute(&mut *barrier)
        .await
        .unwrap();
    let mut worker = spawn(&pool);
    blocked(&pool).await;
    worker.0.kill().unwrap();
    worker.0.wait().unwrap(); // SIGKILL; no application cleanup
    barrier.rollback().await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM job_unit_receipt WHERE unit_kind='input_snapshot'",
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
    assert_eq!(store.job(job.id).await.unwrap().checkpoint, 0);
    sqlx::query("UPDATE job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let mut replacement = spawn(&pool);
    success(&mut replacement).await;
    let done = store.job(job.id).await.unwrap();
    assert_eq!(done.state, "succeeded");
    assert_eq!(done.attempt_count, 2);
    assert_eq!(done.checkpoint, 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM job_unit_receipt WHERE unit_kind='input_snapshot'",
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
}

#[sqlx::test]
async fn sigkill_after_unit_commit_preserves_snapshot_and_resumes_finalization(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "kill-after-commit").await;
    sqlx::raw_sql("CREATE FUNCTION test_pause_finish() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.state='succeeded' THEN PERFORM pg_advisory_xact_lock(4243); END IF; RETURN NEW; END; $$; CREATE TRIGGER test_pause_finish BEFORE UPDATE ON job FOR EACH ROW EXECUTE FUNCTION test_pause_finish();").execute(&pool).await.unwrap();
    let mut barrier = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(4243)")
        .execute(&mut *barrier)
        .await
        .unwrap();
    let mut worker = spawn(&pool);
    blocked(&pool).await;
    assert_eq!(store.job(job.id).await.unwrap().checkpoint, 1);
    let hash: String = sqlx::query_scalar(
        "SELECT content_hash FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='input_snapshot'",
    )
    .bind(job.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    worker.0.kill().unwrap();
    worker.0.wait().unwrap();
    barrier.rollback().await.unwrap();
    sqlx::query("UPDATE job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let mut replacement = spawn(&pool);
    success(&mut replacement).await;
    let done = store.job(job.id).await.unwrap();
    assert_eq!(done.state, "succeeded");
    assert_eq!(done.attempt_count, 2);
    let hashes: Vec<String> = sqlx::query_scalar(
        "SELECT content_hash FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='input_snapshot'",
    )
    .bind(job.id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(hashes, vec![hash]);
}
