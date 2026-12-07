mod common;
use dx::{
    application::replay::*,
    domain::replay::{RetryPolicy, retry_delay_seconds},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
#[sqlx::test]
async fn retries_are_bounded_and_deterministic_failures_stop(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "retry-test").await;
    for attempt in 1..=3 {
        let lease = store.claim().await.unwrap().unwrap();
        assert_eq!(lease.job.attempt_count, attempt);
        let result = store
            .fail_attempt(&lease, "work_timeout", true)
            .await
            .unwrap();
        assert_eq!(
            result.state,
            if attempt < 3 { "retry_wait" } else { "failed" }
        );
        if attempt < 3 {
            sqlx::query("UPDATE job SET next_run_at=clock_timestamp() WHERE id=$1")
                .bind(job.id)
                .execute(&pool)
                .await
                .unwrap();
        }
    }
    assert!(store.claim().await.unwrap().is_none());
    assert_eq!(store.job(job.id).await.unwrap().attempt_count, 3);
    let deterministic = common::create_job(&store, "deterministic-test").await;
    let lease = store.claim().await.unwrap().unwrap();
    assert_eq!(lease.job.id, deterministic.id);
    assert_eq!(
        store
            .fail_attempt(&lease, "non_advancing_cursor", true)
            .await
            .unwrap()
            .state,
        "failed"
    );
}
#[sqlx::test]
async fn heartbeat_does_not_reset_business_progress_deadline(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "stuck-test").await;
    let lease = store.claim().await.unwrap().unwrap();
    sqlx::query(
        "UPDATE job SET last_progress_at=clock_timestamp()-interval '2 minutes' WHERE id=$1",
    )
    .bind(job.id)
    .execute(&pool)
    .await
    .unwrap();
    store.heartbeat(&lease).await.unwrap();
    assert_eq!(store.reap().await.unwrap(), 1);
    assert_eq!(
        store.job(job.id).await.unwrap().last_error.as_deref(),
        Some("stuck_progress")
    );
    assert_eq!(
        store.heartbeat(&lease).await.unwrap_err().code(),
        "ownership_lost"
    );
}
#[test]
fn retry_jitter_is_reproducible_and_capped() {
    let policy = RetryPolicy::default();
    for attempt in 1..=10 {
        for seed in 0..=100 {
            let delay = retry_delay_seconds(&policy, attempt, seed);
            assert!((1..=policy.max_backoff_seconds).contains(&delay));
            assert_eq!(delay, retry_delay_seconds(&policy, attempt, seed));
        }
    }
    assert_ne!(
        retry_delay_seconds(&policy, 6, 0),
        retry_delay_seconds(&policy, 6, 1)
    );
}

#[sqlx::test]
async fn queued_jobs_expire_under_total_deadline(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let retry = RetryPolicy {
        lease_seconds: 3,
        heartbeat_seconds: 1,
        unit_timeout_seconds: 1,
        progress_timeout_seconds: 10,
        total_timeout_seconds: 3,
        ..RetryPolicy::default()
    };
    let job = common::create_job_with_retry(&store, "deadline-test", retry).await;
    sqlx::query("SELECT pg_sleep(greatest(0,extract(epoch FROM(deadline_at-clock_timestamp())))+0.05) FROM job WHERE id=$1").bind(job.id).execute(&pool).await.unwrap();
    assert_eq!(store.reap().await.unwrap(), 1);
    let job = store.job(job.id).await.unwrap();
    assert_eq!(job.state, "failed");
    assert_eq!(job.last_error.as_deref(), Some("total_deadline"));
    assert_eq!(job.attempt_count, 0);
}

struct SlowCommit(PgStore);
impl dx::application::reading::InputRepository for SlowCommit {
    async fn load(
        &self,
        ctx: dx::domain::policy::ReadContext,
    ) -> dx::application::error::Result<dx::application::reading::CapturedInput> {
        self.0.load(ctx).await
    }
}
impl WorkRepository for SlowCommit {
    async fn commit_tick(
        &self,
        _: &dx::domain::replay::Lease,
        _: u32,
        _: dx::domain::snapshot::Snapshot,
    ) -> dx::application::error::Result<dx::domain::replay::Job> {
        std::future::pending().await
    }
}
#[sqlx::test]
async fn work_timeout_is_bounded_and_does_not_publish_a_partial_unit(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    common::create_job_with_retry(
        &store,
        "timeout-test",
        RetryPolicy {
            unit_timeout_seconds: 1,
            ..RetryPolicy::default()
        },
    )
    .await;
    let lease = store.claim().await.unwrap().unwrap();
    let slow = SlowCommit(store.clone());
    let error = process_tick_bounded(&slow, &lease).await.unwrap_err();
    assert_eq!(error.code(), "work_timeout");
    assert!(error.retryable());
    let job = store
        .fail_attempt(&lease, error.code(), error.retryable())
        .await
        .unwrap();
    assert_eq!(job.state, "retry_wait");
    assert_eq!(job.checkpoint, 0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM job_unit_receipt WHERE unit_kind='input_snapshot'",
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
}
