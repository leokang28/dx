//! Complete worker execution with real leases and immutable synthetic publications.
use super::*;
use dx::application::{
    comparison_request::ComparisonRequest,
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_statistics_persistence::ComparisonStatisticsRepository,
    comparison_statistics_preparation::prepare_comparison_statistics,
    comparison_summary_preparation::prepare_comparison_summary,
    comparison_training::prepare_comparison_training,
};
use serde_json::Value;
use std::time::Duration;

async fn registered(pool: &PgPool) -> (PgStore, ComparisonRegistration) {
    let (store, request) = super::comparison_registration::ready(pool).await;
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    (store, reg)
}
async fn once(store: &PgStore, id: Uuid) -> dx::domain::m1_job::M1Job {
    let (_sender, stop) = watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(180),
        run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(id)),
    )
    .await
    .unwrap()
    .unwrap();
    store.m1_job(id).await.unwrap()
}
async fn first(store: &PgStore, reg: &ComparisonRegistration) -> M1Lease {
    let training = prepare_comparison_training(store, reg, &|| Ok(()))
        .await
        .unwrap();
    let batch = prepare_comparison_statistics(store, reg, &training, 0, &|| Ok(()))
        .await
        .unwrap();
    let mut lease = store.claim_m1(Some(reg.job_id())).await.unwrap().unwrap();
    lease.job = store
        .commit_comparison_statistics(&lease, reg, &training, &batch)
        .await
        .unwrap();
    assert_eq!(lease.job.checkpoint, 1);
    lease
}
async fn blocked(pool: &PgPool) {
    tokio::time::timeout(Duration::from_secs(5),async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND pid<>pg_backend_pid() AND wait_event_type='Lock' AND query LIKE '%octet_length(payload%' AND query LIKE '%comparison_intent%')").fetch_one(pool).await.unwrap();
            if waiting {return;}
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("worker must reach blocked original comparison registration");
}
pub(super) async fn facts(pool: &PgPool, id: Uuid) -> Vec<String> {
    let mut rows = super::comparison_prediction_persistence::facts(pool, id).await;
    rows.extend(sqlx::query_scalar::<_,String>("SELECT 'result|'||to_jsonb(x)::text FROM comparison_result x WHERE job_id=$1 UNION ALL SELECT 'result_model|'||to_jsonb(x)::text FROM comparison_result_model x WHERE job_id=$1 UNION ALL SELECT 'result_prediction|'||to_jsonb(x)::text FROM comparison_result_prediction x WHERE job_id=$1 ORDER BY 1").bind(id).fetch_all(pool).await.unwrap());
    rows
}
async fn outputs(pool: &PgPool, id: Uuid) -> Vec<String> {
    sqlx::query_scalar("SELECT 'train|'||to_jsonb(x)::text FROM comparison_training x WHERE job_id=$1 UNION ALL SELECT 'statistics|'||to_jsonb(x)::text FROM comparison_statistics_batch x WHERE job_id=$1 UNION ALL SELECT 'receipt|'||to_jsonb(x)::text FROM m1_committed_unit x WHERE job_id=$1 AND ordinal=0 ORDER BY 1").bind(id).fetch_all(pool).await.unwrap()
}
async fn result_count(pool: &PgPool, id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM comparison_result WHERE job_id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_worker_complete_plan_preserves_original_results_and_never_reads_upstream(
    pool: PgPool,
) {
    let (store, reg) = registered(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let original = serde_json::to_vec(&reg).unwrap();
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let job = once(&store, reg.job_id()).await;
    assert_eq!(job.state, "succeeded");
    assert_eq!(job.checkpoint, job.total_units);
    assert_eq!(job.attempt_count, 1);
    let actual: Value = sqlx::query_scalar("SELECT content FROM comparison_result WHERE job_id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let expected = prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(actual, serde_json::to_value(expected).unwrap());
    let counts:(i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM comparison_model WHERE job_id=$1),(SELECT count(*) FROM comparison_prediction_batch WHERE job_id=$1),(SELECT count(*) FROM m1_committed_unit WHERE job_id=$1)").bind(job.id).fetch_one(&pool).await.unwrap();
    assert_eq!(
        counts,
        (
            7,
            reg.header().plan().input_pages().len() as i64,
            job.total_units as i64
        )
    );
    let models: Vec<Value> =
        sqlx::query_scalar("SELECT content FROM comparison_model WHERE job_id=$1 ORDER BY ordinal")
            .bind(job.id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(
        models
            .iter()
            .all(|v| !v.to_string().contains("numerical_failure"))
    );
    assert!(
        models
            .iter()
            .any(|v| v.to_string().contains("no_training_data"))
    );
    let before = facts(&pool, job.id).await;
    once(&store, job.id).await;
    assert_eq!(facts(&pool, job.id).await, before);
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(job.id).await.unwrap()).unwrap(),
        original
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_worker_empty_finishes_eight_units_with_real_seven_models(pool: PgPool) {
    let (store, view) = super::comparison_model_persistence::empty_source(&pool).await;
    let request = super::comparison_samples::request(&view);
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let job = once(&store, id).await;
    assert_eq!(job.state, "succeeded");
    assert_eq!(job.checkpoint, 8);
    assert_eq!(job.attempt_count, 1);
    let counts:(i64,i64,i64,i64)=sqlx::query_as("SELECT (SELECT count(*) FROM comparison_training WHERE job_id=$1),(SELECT count(*) FROM comparison_statistics_batch WHERE job_id=$1),(SELECT count(*) FROM comparison_model WHERE job_id=$1),(SELECT count(*) FROM comparison_prediction_batch WHERE job_id=$1)").bind(id).fetch_one(&pool).await.unwrap();
    assert_eq!(counts, (1, 0, 7, 0));
    assert_eq!(result_count(&pool, id).await, 1);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_worker_claim_race_takeover_and_stale_worker_keep_committed_prefix(
    pool: PgPool,
) {
    let (store, reg) = registered(&pool).await;
    let old = first(&store, &reg).await;
    let prefix = outputs(&pool, reg.job_id()).await;
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        store.claim_m1(Some(reg.job_id())),
        store.claim_m1(Some(reg.job_id()))
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(usize::from(a.is_some()) + usize::from(b.is_some()), 1);
    let lease = a.or(b).unwrap();
    assert_eq!(lease.job.checkpoint, 1);
    assert_eq!(lease.job.deadline_at, old.job.deadline_at);
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, old.clone(), stop.clone())
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let job = run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop.clone())
        .await
        .unwrap();
    assert_eq!(job.state, "succeeded");
    assert_eq!(job.attempt_count, 2);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, old, stop)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(outputs(&pool, job.id).await, prefix);
    let generations: Vec<i64> = sqlx::query_scalar(
        "SELECT generation FROM m1_committed_unit WHERE job_id=$1 ORDER BY ordinal",
    )
    .bind(job.id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(generations[0], 1);
    assert!(generations[1..].iter().all(|g| *g == 2));
}

async fn heartbeat_request(pool: &PgPool) -> (PgStore, ComparisonRequest, Uuid) {
    let (store, mut request) = super::comparison_registration::ready(pool).await;
    request.retry.lease_seconds = 3;
    request.retry.heartbeat_seconds = 1;
    let id = store.create_comparison_job(&request).await.unwrap().id;
    (store, request, id)
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_worker_heartbeat_during_blocked_read_and_graceful_stop_release(pool: PgPool) {
    let (store, _, id) = heartbeat_request(&pool).await;
    let lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    let original_lease: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT lease_until FROM m1_job WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    // A real query delay outlives the 3s lease without violating the reader's
    // independent 3s lock budget. Its original 5s statement timeout remains.
    sqlx::raw_sql("BEGIN; ALTER TABLE comparison_intent RENAME TO comparison_intent_worker_original; CREATE VIEW comparison_intent AS SELECT i.* FROM comparison_intent_worker_original i CROSS JOIN (SELECT pg_sleep(30)) delay; COMMIT;")
        .execute(&pool)
        .await
        .unwrap();
    let (sender, stop) = watch::channel(false);
    let running = store.clone();
    let task =
        tokio::spawn(async move { run_m1_owned(&running, &FrozenEvidenceOnly, lease, stop).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND pid<>pg_backend_pid() AND wait_event='PgSleep' AND query LIKE '%octet_length(payload%' AND query LIKE '%comparison_intent%')")
                .fetch_one(&pool).await.unwrap();
            if waiting {break;}
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("worker must reach delayed original registration query");
    tokio::time::sleep(Duration::from_millis(3500)).await;
    let alive:bool=sqlx::query_scalar("SELECT state='running' AND lease_until>clock_timestamp() AND lease_until>$2+interval '2 seconds' AND clock_timestamp()>$2 FROM m1_job WHERE id=$1").bind(id).bind(original_lease).fetch_one(&pool).await.unwrap();
    assert!(alive);
    sender.send(true).unwrap();
    let stopped = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(stopped.state, "queued");
    assert_eq!(stopped.checkpoint, 0);
    assert_eq!(result_count(&pool, id).await, 0);
    sqlx::raw_sql("BEGIN; DROP VIEW comparison_intent; ALTER TABLE comparison_intent_worker_original RENAME TO comparison_intent; COMMIT;")
        .execute(&pool).await.unwrap();
    let done = once(&store, id).await;
    assert_eq!(done.state, "succeeded");
    assert_eq!(done.attempt_count, 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_worker_abort_recovers_by_lease_and_keeps_original_prefix(pool: PgPool) {
    let (store, reg) = registered(&pool).await;
    let lease = first(&store, &reg).await;
    let prefix = outputs(&pool, reg.job_id()).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE comparison_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (_sender, stop) = watch::channel(false);
    let running = store.clone();
    let task =
        tokio::spawn(async move { run_m1_owned(&running, &FrozenEvidenceOnly, lease, stop).await });
    blocked(&pool).await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    lock.rollback().await.unwrap();
    assert_eq!(store.m1_job(reg.job_id()).await.unwrap().state, "running");
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    let done = once(&store, reg.job_id()).await;
    assert_eq!(done.state, "succeeded");
    assert_eq!(done.attempt_count, 2);
    assert_eq!(outputs(&pool, reg.job_id()).await, prefix);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_worker_cancel_during_read_never_publishes_partial_result(pool: PgPool) {
    let (store, reg) = registered(&pool).await;
    let lease = first(&store, &reg).await;
    let prefix = outputs(&pool, reg.job_id()).await;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE comparison_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (_sender, stop) = watch::channel(false);
    let running = store.clone();
    let task =
        tokio::spawn(async move { run_m1_owned(&running, &FrozenEvidenceOnly, lease, stop).await });
    blocked(&pool).await;
    assert_eq!(
        store.cancel_m1(reg.job_id()).await.unwrap().state,
        "cancelled"
    );
    let done = tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(done.state, "cancelled");
    assert_eq!(done.checkpoint, 1);
    lock.rollback().await.unwrap();
    assert_eq!(outputs(&pool, reg.job_id()).await, prefix);
    assert_eq!(result_count(&pool, reg.job_id()).await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_worker_timeout_attempts_keep_original_input_and_deadline(pool: PgPool) {
    // Keep registration small enough for this deliberately tiny original
    // budget; the worker's blocked read is the operation under test.
    let (store, view) = super::comparison_model_persistence::empty_source(&pool).await;
    let mut request = super::comparison_samples::request(&view);
    request.retry.unit_timeout_seconds = 1;
    let original = store.create_comparison_job(&request).await.unwrap();
    let frozen =
        serde_json::to_vec(&store.comparison_registration(original.id).await.unwrap()).unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE comparison_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    for attempt in 1..=request.retry.max_attempts {
        let lease = store.claim_m1(Some(original.id)).await.unwrap().unwrap();
        let (_sender, stop) = watch::channel(false);
        let done = run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap();
        assert_eq!(done.last_error.as_deref(), Some("work_timeout"));
        assert_eq!(done.checkpoint, 0);
        assert_eq!(done.attempt_count as u32, attempt);
        assert_eq!(done.deadline_at, original.deadline_at);
        assert_eq!(
            done.state,
            if attempt == request.retry.max_attempts {
                "failed"
            } else {
                "retry_wait"
            }
        );
        if attempt < request.retry.max_attempts {
            sqlx::query("UPDATE m1_job SET next_run_at=clock_timestamp() WHERE id=$1")
                .bind(original.id)
                .execute(&pool)
                .await
                .unwrap();
        }
    }
    assert!(store.claim_m1(Some(original.id)).await.unwrap().is_none());
    lock.rollback().await.unwrap();
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(original.id).await.unwrap()).unwrap(),
        frozen
    );
    assert_eq!(result_count(&pool, original.id).await, 0);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_worker_corrupt_original_input_fails_instead_of_sample_shortage(pool: PgPool) {
    let (store, reg) = registered(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_input SET content=content||'{\"synthetic_corruption\":true}'::jsonb WHERE job_id=$1 AND ordinal=0").bind(reg.job_id()).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let done = once(&store, reg.job_id()).await;
    assert_eq!(done.state, "failed");
    assert_eq!(done.last_error.as_deref(), Some("context_conflict"));
    assert_eq!(done.checkpoint, 0);
    assert_eq!(result_count(&pool, reg.job_id()).await, 0);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_worker_retryable_publication_failure_resumes_first_uncommitted_unit(
    pool: PgPool,
) {
    let (store, reg) = registered(&pool).await;
    sqlx::raw_sql("CREATE FUNCTION retry_model_write() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic serialization failure' USING ERRCODE='40001'; END; $$; CREATE TRIGGER retry_model_write BEFORE INSERT ON comparison_model FOR EACH ROW EXECUTE FUNCTION retry_model_write();").execute(&pool).await.unwrap();
    let failed = once(&store, reg.job_id()).await;
    assert_eq!(failed.state, "retry_wait");
    assert_eq!(failed.last_error.as_deref(), Some("storage_unavailable"));
    assert_eq!(failed.checkpoint, 1);
    let prefix = outputs(&pool, reg.job_id()).await;
    sqlx::query("DROP TRIGGER retry_model_write ON comparison_model")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET next_run_at=clock_timestamp() WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    let done = once(&store, reg.job_id()).await;
    assert_eq!(done.state, "succeeded");
    assert_eq!(done.attempt_count, 2);
    assert_eq!(done.deadline_at, failed.deadline_at);
    assert_eq!(outputs(&pool, reg.job_id()).await, prefix);
}
