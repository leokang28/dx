#[path = "common/m1.rs"]
mod fixture;
use dx::application::{daily_report::ReportRepository, m1_worker::M1JobRepository};
use sqlx::{ConnectOptions, PgPool};
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
};
use tokio::time::{Duration, sleep, timeout};
use uuid::Uuid;
struct SourceEnv(PathBuf);
impl SourceEnv {
    fn new(pool: &PgPool) -> Self {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let options = pool.connect_options();
        let url = options.to_url_lossy();
        let file = std::env::temp_dir().join(format!("dx-report-test-{}.env", Uuid::new_v4()));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)
            .unwrap();
        for prefix in ["EXTERNAL_DB_", "NEWS_DB_"] {
            writeln!(f,"{prefix}HOST={}\n{prefix}PORT={}\n{prefix}USERNAME={}\n{prefix}PASSWORD={}\n{prefix}DATABASE={}",options.get_host(),options.get_port(),options.get_username(),url.password().unwrap_or(""),options.get_database().unwrap()).unwrap();
        }
        Self(file)
    }
}
impl Drop for SourceEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn spawn(pool: &PgPool, env: &SourceEnv, job: Uuid) -> Worker {
    Worker(
        Command::new(env!("CARGO_BIN_EXE_dx"))
            .env(
                "DATABASE_URL",
                pool.connect_options().to_url_lossy().as_str(),
            )
            .args([
                "m1-worker",
                "--once",
                "--job",
                &job.to_string(),
                "--env-file",
                env.0.to_str().unwrap(),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}
async fn wait(worker: &mut Worker) -> bool {
    timeout(Duration::from_secs(20), async {
        loop {
            if let Some(s) = worker.0.try_wait().unwrap() {
                return s.success();
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("bounded report worker")
}
async fn blocked(pool: &PgPool) {
    timeout(Duration::from_secs(10),async{loop{if sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND pid<>pg_backend_pid() AND wait_event_type='Lock' AND wait_event='advisory')").fetch_one(pool).await.unwrap(){break;}sleep(Duration::from_millis(20)).await;}}).await.expect("deterministic report boundary");
}
async fn expire(pool: &PgPool, id: Uuid) {
    sqlx::query("UPDATE job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
}
#[sqlx::test]
async fn sigkill_before_and_after_component_commit_and_two_process_recovery(pool: PgPool) {
    let (store, _, request) = fixture::fixture(&pool).await;
    let env = SourceEnv::new(&pool);
    sqlx::raw_sql("CREATE FUNCTION test_report_pause() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.sealed THEN PERFORM pg_advisory_xact_lock(7676); END IF;RETURN NEW;END;$$;").execute(&pool).await.unwrap();
    for index in 0..2 {
        let job = store
            .create_report_job(&dx::domain::daily_report::DailyReportRequest {
                intent_key: format!("kill-{index}"),
                ..request.clone()
            })
            .await
            .unwrap();
        sqlx::raw_sql(if index==0 {"CREATE TRIGGER test_report_pause AFTER UPDATE ON news_discovery_run FOR EACH ROW EXECUTE FUNCTION test_report_pause()"}else{"CREATE TRIGGER test_report_pause AFTER UPDATE ON market_discovery_run FOR EACH ROW EXECUTE FUNCTION test_report_pause()"}).execute(&pool).await.unwrap();
        let mut barrier = pool.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(7676)")
            .execute(&mut *barrier)
            .await
            .unwrap();
        let mut first = spawn(&pool, &env, job.id);
        blocked(&pool).await;
        assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, index);
        let committed: Vec<String> = sqlx::query_scalar(
            "SELECT n.content_hash FROM job_unit_receipt u
             JOIN news_discovery_run n ON n.id=u.artifact_id
             WHERE u.job_id=$1 AND u.unit_kind='news_run'",
        )
        .bind(job.id)
        .fetch_all(&pool)
        .await
        .unwrap();
        first.0.kill().unwrap();
        first.0.wait().unwrap();
        barrier.rollback().await.unwrap();
        assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, index);
        expire(&pool, job.id).await;
        let mut second = spawn(&pool, &env, job.id);
        let mut third = spawn(&pool, &env, job.id);
        assert!(wait(&mut second).await);
        assert!(wait(&mut third).await);
        let done = store.m1_job(job.id).await.unwrap();
        assert_eq!(
            (done.state.as_str(), done.checkpoint, done.attempt_count),
            ("succeeded", 3, 2)
        );
        let report = store.sealed_report(job.id).await.unwrap();
        if index == 1 {
            assert_eq!(committed, vec![report.summary.news_content_hash]);
        }
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM job_unit_receipt WHERE job_id=$1")
                .bind(job.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count, 3);
        sqlx::raw_sql(if index == 0 {
            "DROP TRIGGER test_report_pause ON news_discovery_run"
        } else {
            "DROP TRIGGER test_report_pause ON market_discovery_run"
        })
        .execute(&pool)
        .await
        .unwrap();
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(DISTINCT event_id) FROM news_event")
            .fetch_one(&pool)
            .await
            .unwrap(),
        5
    );
}
#[sqlx::test]
async fn live_process_cancellation_and_expired_generation_cannot_publish(pool: PgPool) {
    let (store, _, request) = fixture::fixture(&pool).await;
    let env = SourceEnv::new(&pool);
    sqlx::raw_sql("CREATE FUNCTION test_stage_pause() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN PERFORM pg_advisory_xact_lock(7677);RETURN NEW;END;$$;CREATE TRIGGER test_stage_pause AFTER INSERT ON news_event FOR EACH ROW EXECUTE FUNCTION test_stage_pause();").execute(&pool).await.unwrap();
    for cancel in [true, false] {
        let job = store
            .create_report_job(&dx::domain::daily_report::DailyReportRequest {
                intent_key: format!("race-{cancel}"),
                ..request.clone()
            })
            .await
            .unwrap();
        let mut barrier = pool.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(7677)")
            .execute(&mut *barrier)
            .await
            .unwrap();
        let mut old = spawn(&pool, &env, job.id);
        blocked(&pool).await;
        if cancel {
            store.cancel_m1(job.id).await.unwrap();
            barrier.rollback().await.unwrap();
            let _ = wait(&mut old).await;
            assert_eq!(store.m1_job(job.id).await.unwrap().state, "cancelled");
            assert!(store.sealed_report(job.id).await.is_err());
        } else {
            expire(&pool, job.id).await;
            let mut replacement = spawn(&pool, &env, job.id);
            timeout(Duration::from_secs(5), async {
                while store.m1_job(job.id).await.unwrap().generation < 2 {
                    sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
            barrier.rollback().await.unwrap();
            let _ = wait(&mut old).await;
            assert!(wait(&mut replacement).await);
            assert_eq!(store.m1_job(job.id).await.unwrap().state, "succeeded");
            assert_eq!(
                sqlx::query_scalar::<_, i64>(
                    "SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND generation=1"
                )
                .bind(job.id)
                .fetch_one(&pool)
                .await
                .unwrap(),
                0
            );
        }
    }
}
#[sqlx::test]
async fn discover_report_status_cancel_cli_preserves_explicit_context(pool: PgPool) {
    let (store, _, request) = fixture::fixture(&pool).await;
    let env = SourceEnv::new(&pool);
    let file = std::env::temp_dir().join(format!("dx-report-request-{}.json", Uuid::new_v4()));
    std::fs::write(&file, serde_json::to_vec(&request).unwrap()).unwrap();
    let db = pool.connect_options().to_url_lossy().to_string();
    let command = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_dx"))
            .env("DATABASE_URL", &db)
            .args(args)
            .output()
            .unwrap()
    };
    let p = command(&[
        "discover",
        file.to_str().unwrap(),
        "--env-file",
        env.0.to_str().unwrap(),
        "--run",
    ]);
    std::fs::remove_file(&file).unwrap();
    assert!(p.status.success(), "CLI exit {:?}", p.status.code());
    let output: serde_json::Value = serde_json::from_slice(&p.stdout).unwrap();
    let id = output["job"]["id"].as_str().unwrap();
    assert_eq!(output["report"]["session_date"], "2026-10-08");
    let status = command(&["m1-status", id]);
    assert!(status.status.success());
    let report = command(&[
        "report",
        id,
        "--as-of",
        &request.as_of.to_rfc3339(),
        "--mode",
        "exploratory",
        "--input-manifest-id",
        &request.input_manifest_id.to_string(),
    ]);
    assert!(report.status.success());
    assert!(!command(&["report", id]).status.success());
    let job = store
        .create_report_job(&dx::domain::daily_report::DailyReportRequest {
            intent_key: "cli-cancel".into(),
            ..request
        })
        .await
        .unwrap();
    let result = command(&["m1-cancel", &job.id.to_string()]);
    assert!(result.status.success());
    assert_eq!(store.m1_job(job.id).await.unwrap().state, "cancelled");
}

#[sqlx::test]
async fn sigterm_finishes_current_component_then_releases_for_resume(pool: PgPool) {
    let (store, _, request) = fixture::fixture(&pool).await;
    let env = SourceEnv::new(&pool);
    let job = store.create_report_job(&request).await.unwrap();
    sqlx::raw_sql("CREATE FUNCTION test_term_pause() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN PERFORM pg_advisory_xact_lock(7678);RETURN NEW;END;$$;CREATE TRIGGER test_term_pause AFTER INSERT ON news_event FOR EACH ROW EXECUTE FUNCTION test_term_pause();").execute(&pool).await.unwrap();
    let mut barrier = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(7678)")
        .execute(&mut *barrier)
        .await
        .unwrap();
    let mut worker = spawn(&pool, &env, job.id);
    blocked(&pool).await;
    assert!(
        Command::new("kill")
            .args(["-TERM", &worker.0.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    // The worker must remain alive while its current source-independent write is blocked.
    sleep(Duration::from_millis(200)).await;
    assert!(worker.0.try_wait().unwrap().is_none());
    barrier.rollback().await.unwrap();
    assert!(wait(&mut worker).await);
    let paused = store.m1_job(job.id).await.unwrap();
    assert_eq!((paused.state.as_str(), paused.checkpoint), ("queued", 1));
    let mut resumed = spawn(&pool, &env, job.id);
    assert!(wait(&mut resumed).await);
    assert_eq!(store.m1_job(job.id).await.unwrap().state, "succeeded");
}
