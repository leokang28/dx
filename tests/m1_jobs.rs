use dx::{
    application::{direct_inputs::*, m1_worker::*},
    domain::{direct_inputs::*, m1_job::*, news_input::NewsReadRequest, time::Mode},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use tokio::sync::watch;
use uuid::Uuid;

fn request(key: &str) -> CaptureJobRequest {
    let as_of = "2026-11-18T00:00:00Z".parse().unwrap();
    CaptureJobRequest {
        intent_key: key.into(),
        plan: InputPlan {
            version: "direct-plan-v1".into(),
            as_of,
            mode: Mode::Exploratory,
            units: vec![InputScope::News(NewsReadRequest {
                from: "2026-11-16T00:00:00Z".parse().unwrap(),
                to: "2026-11-17T00:00:00Z".parse().unwrap(),
                as_of,
            })],
        },
        retry: capture_retry(),
    }
}
fn empty(scope: InputScope) -> CapturedUnit {
    CapturedUnit {
        metadata: UnitMetadata {
            scope,
            projection_version: "news-business-v1".into(),
            parser_version: "news-direct-v1".into(),
            started_at: "2026-11-18T00:00:00Z".parse().unwrap(),
            first_read_at: "2026-11-18T00:00:01Z".parse().unwrap(),
            scanned: 0,
            accepted: 0,
            rejected: 0,
            source_scan_hash: "a".repeat(64),
        },
        members: vec![],
    }
}
struct EmptySource {
    delay: std::time::Duration,
}
impl DirectSource for EmptySource {
    async fn capture(&self, scope: &InputScope) -> dx::application::error::Result<CapturedUnit> {
        tokio::time::sleep(self.delay).await;
        Ok(empty(scope.clone()))
    }
    async fn reread(&self, _: &StoredUnit) -> dx::application::error::Result<SourceValues> {
        Ok(SourceValues::News(vec![]))
    }
}
#[sqlx::test]
async fn capture_queue_is_idempotent_fenced_and_checkpoint_is_atomic(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let request = request("capture");
    let job = store.create_capture_job(&request).await.unwrap();
    assert_eq!(job.id, store.create_capture_job(&request).await.unwrap().id);
    let mut changed = request.clone();
    changed.retry.max_attempts += 1;
    assert_eq!(
        store.create_capture_job(&changed).await.unwrap_err().code(),
        "idempotency_conflict"
    );
    let (a, b) = tokio::join!(store.claim_m1(Some(job.id)), store.claim_m1(Some(job.id)));
    let a = a.unwrap();
    let b = b.unwrap();
    assert_eq!(usize::from(a.is_some()) + usize::from(b.is_some()), 1);
    let old = a.or(b).unwrap();
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let mut current = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    assert!(current.job.generation > old.job.generation);
    assert_eq!(
        store.heartbeat_m1(&old).await.unwrap_err().code(),
        "ownership_lost"
    );
    let unit = store
        .start_unit(job.manifest_id, 0, &empty(request.plan.units[0].clone()))
        .await
        .unwrap();
    assert_eq!(
        store
            .commit_m1(&old, M1Commit::InputUnit(unit))
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert!(
        store
            .sealed_unit(job.manifest_id, 0)
            .await
            .unwrap()
            .is_none()
    );
    current.job = store
        .commit_m1(&current, M1Commit::InputUnit(unit))
        .await
        .unwrap();
    assert_eq!(current.job.checkpoint, 1);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    // Restart after a committed unit: durable progress and the sealed input
    // survive a new owner generation without rereading or replacing that unit.
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let resumed = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    assert_eq!(resumed.job.checkpoint, 1);
    assert_eq!(
        store
            .sealed_unit(job.manifest_id, 0)
            .await
            .unwrap()
            .unwrap()
            .id,
        unit
    );
    assert_eq!(
        store
            .commit_m1(&current, M1Commit::InputManifest)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    current = resumed;
    let done = store
        .commit_m1(&current, M1Commit::InputManifest)
        .await
        .unwrap();
    assert_eq!(done.state, "succeeded");
    assert!(store.manifest(job.manifest_id).await.unwrap().sealed);
    assert!(store.claim_m1(Some(job.id)).await.unwrap().is_none());
}
#[sqlx::test]
async fn cancellation_blocks_both_unit_seal_and_checkpoint(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let request = request("cancel");
    let job = store.create_capture_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let unit = store
        .start_unit(job.manifest_id, 0, &empty(request.plan.units[0].clone()))
        .await
        .unwrap();
    store.cancel_m1(job.id).await.unwrap();
    assert_eq!(
        store
            .commit_m1(&lease, M1Commit::InputUnit(unit))
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert!(
        store
            .sealed_unit(job.manifest_id, 0)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
}
#[sqlx::test]
async fn heartbeat_survives_source_read_and_empty_work_finishes(pool: PgPool) {
    let store = PgStore::new(pool);
    let mut request = request("heartbeat");
    request.retry.lease_seconds = 3;
    request.retry.heartbeat_seconds = 1;
    let job = store.create_capture_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(false);
    let done = run_m1_owned(
        &store,
        &EmptySource {
            delay: std::time::Duration::from_millis(3500),
        },
        lease,
        stop,
    )
    .await
    .unwrap();
    assert_eq!(done.state, "succeeded");
    assert_eq!(done.checkpoint, 2);
    assert!(store.manifest(job.manifest_id).await.unwrap().sealed);
}
#[sqlx::test]
async fn retry_deadline_progress_and_shutdown_have_distinct_outcomes(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let job = store.create_capture_job(&request("retry")).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let retry = store
        .end_m1(&lease, Some(("storage_unavailable", true)))
        .await
        .unwrap();
    assert_eq!(retry.state, "retry_wait");
    assert_eq!(retry.last_error.as_deref(), Some("storage_unavailable"));
    assert!(store.claim_m1(Some(job.id)).await.unwrap().is_none());
    sqlx::query("UPDATE m1_job SET next_run_at=clock_timestamp() WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(true);
    let released = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        run_m1_owned(
            &store,
            &EmptySource {
                delay: std::time::Duration::ZERO,
            },
            lease,
            stop,
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(released.state, "queued");
    assert_eq!(released.checkpoint, 0);
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    assert_eq!(
        store
            .end_m1(&lease, Some(("source_changed", false)))
            .await
            .unwrap()
            .state,
        "failed"
    );
    let job = store.create_capture_job(&request("stuck")).await.unwrap();
    store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    sqlx::query(
        "UPDATE m1_job SET last_progress_at=clock_timestamp()-interval '181 seconds' WHERE id=$1",
    )
    .bind(job.id)
    .execute(&pool)
    .await
    .unwrap();
    assert!(store.claim_m1(Some(job.id)).await.unwrap().is_none());
    assert_eq!(
        store.m1_job(job.id).await.unwrap().last_error.as_deref(),
        Some("progress_timeout")
    );
}

// Synthetic scheduling fixture, with real creation, claims and attempt records.
// Keep every lease alive until all jobs exist, so setup cannot reap an earlier
// exhausted job before the bounded-reaper counterexample is exercised.
async fn running_one_attempt_batch(store: &PgStore, prefix: &str, count: usize) -> Vec<M1Lease> {
    let mut leases = Vec::with_capacity(count);
    for index in 0..count {
        let mut request = request(&format!("{prefix}-{index:02}"));
        request.retry.max_attempts = 1;
        request.retry.lease_seconds = 300;
        let job = store.create_capture_job(&request).await.unwrap();
        leases.push(store.claim_m1(Some(job.id)).await.unwrap().unwrap());
    }
    leases
}

async fn release_exhausted_batch(pool: &PgPool, store: &PgStore, leases: &[M1Lease]) {
    for lease in leases {
        let job = store.end_m1(lease, None).await.unwrap();
        assert_eq!(job.state, "queued");
        assert_eq!(job.attempt_count, 1);
        assert_eq!(job.retry.max_attempts, 1);
    }
    // Cover both persisted due-queue states. Only the scheduler state changes:
    // all attempts above really ran and were released, with no business commit.
    let retry_wait: Vec<_> = leases.iter().skip(1).step_by(2).map(|l| l.job.id).collect();
    assert_eq!(
        sqlx::query(
            "UPDATE m1_job SET state='retry_wait',next_run_at=clock_timestamp()
             WHERE id=ANY($1) AND state='queued' AND attempt_count=1",
        )
        .bind(&retry_wait)
        .execute(pool)
        .await
        .unwrap()
        .rows_affected() as usize,
        retry_wait.len()
    );
}

async fn assert_exhausted_without_new_attempts(pool: &PgPool, ids: &[Uuid]) {
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),
          count(*) FILTER (WHERE state='failed' AND last_error='attempts_exhausted'),
          count(*) FILTER (WHERE attempt_count=1 AND generation=1 AND checkpoint=0)
         FROM m1_job WHERE id=ANY($1)",
    )
    .bind(ids)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        counts,
        (ids.len() as i64, ids.len() as i64, ids.len() as i64)
    );
    let attempts: i64 = sqlx::query_scalar("SELECT count(*) FROM m1_attempt WHERE job_id=ANY($1)")
        .bind(ids)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(attempts, ids.len() as i64);
    let commits: i64 =
        sqlx::query_scalar("SELECT count(*) FROM m1_committed_unit WHERE job_id=ANY($1)")
            .bind(ids)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(commits, 0);
}

async fn assert_active_expired_batch(pool: &PgPool, ids: &[Uuid]) {
    let expired: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM m1_job WHERE id=ANY($1) AND kind='capture_inputs'
           AND deadline_at>clock_timestamp() AND (
             (state IN ('queued','retry_wait')
              AND attempt_count>=(retry->>'max_attempts')::int)
             OR (state='running' AND lease_until<=clock_timestamp()
                 AND last_progress_at+(retry->>'progress_timeout_seconds')::int
                     *interval '1 second'<=clock_timestamp())
           ) ORDER BY created_at,id",
    )
    .bind(ids)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        expired.len(),
        65,
        "counterexample needs 65 active expired jobs"
    );
    assert_eq!(expired, ids);
}

#[sqlx::test]
async fn exhausted_queue_skips_locked_reaper_batch_without_spending_another_attempt(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let leases = running_one_attempt_batch(&store, "locked-exhausted", 65).await;
    release_exhausted_batch(&pool, &store, &leases).await;
    let ids: Vec<_> = leases.iter().map(|lease| lease.job.id).collect();
    let tail = ids[64];
    assert_active_expired_batch(&pool, &ids).await;

    let mut locks = pool.begin().await.unwrap();
    let locked: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM m1_job WHERE id=ANY($1) ORDER BY created_at,id LIMIT 64 FOR UPDATE",
    )
    .bind(&ids)
    .fetch_all(&mut *locks)
    .await
    .unwrap();
    assert_eq!(locked, ids[..64]);
    let claimed = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        store.claim_m1(Some(tail)),
    )
    .await
    .expect("scoped claim must skip the locked first 64 jobs")
    .unwrap();
    assert!(claimed.is_none(), "exhausted tail was claimed: {claimed:?}");
    let tail_job = store.m1_job(tail).await.unwrap();
    assert_eq!(tail_job.attempt_count, 1);
    assert_eq!(tail_job.generation, 1);
    assert_eq!(tail_job.state, "failed");
    assert_eq!(tail_job.last_error.as_deref(), Some("attempts_exhausted"));

    // Releasing the actual transaction locks makes the remaining 64 reapable.
    locks.commit().await.unwrap();
    assert!(store.claim_m1(Some(tail)).await.unwrap().is_none());
    assert_exhausted_without_new_attempts(&pool, &ids).await;
}

#[sqlx::test]
async fn expired_work_beyond_one_reaper_batch_is_never_claimable(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let leases = running_one_attempt_batch(&store, "unlocked-exhausted", 65).await;
    release_exhausted_batch(&pool, &store, &leases).await;
    let ids: Vec<_> = leases.iter().map(|lease| lease.job.id).collect();
    let tail = ids[64];
    assert_active_expired_batch(&pool, &ids).await;
    let claimed = store.claim_m1(Some(tail)).await.unwrap();
    assert!(
        claimed.is_none(),
        "batch overflow spent another attempt: {claimed:?}"
    );
    let tail_job = store.m1_job(tail).await.unwrap();
    assert_eq!(tail_job.attempt_count, 1);
    assert_eq!(tail_job.generation, 1);
    assert!(store.claim_m1(Some(tail)).await.unwrap().is_none());
    assert_exhausted_without_new_attempts(&pool, &ids).await;

    // A still-budgeted running job can also be outside the first 64 expired
    // rows. Backdate only its clocks; its owner and open attempt are real.
    let leases = running_one_attempt_batch(&store, "before-progress-timeout", 64).await;
    let mut request = request("progress-timeout-after-batch");
    request.retry.lease_seconds = 300;
    let job = store.create_capture_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    assert!(lease.job.attempt_count < lease.job.retry.max_attempts as i32);
    release_exhausted_batch(&pool, &store, &leases).await;
    sqlx::query(
        "UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second',
         last_progress_at=clock_timestamp()-interval '181 seconds' WHERE id=$1",
    )
    .bind(job.id)
    .execute(&pool)
    .await
    .unwrap();
    let mut active_ids: Vec<_> = leases.iter().map(|lease| lease.job.id).collect();
    active_ids.push(job.id);
    assert_active_expired_batch(&pool, &active_ids).await;
    let claimed = store.claim_m1(Some(job.id)).await.unwrap();
    assert!(
        claimed.is_none(),
        "progress-timeout tail was reclaimed: {claimed:?}"
    );
    let unchanged = store.m1_job(job.id).await.unwrap();
    assert_eq!(unchanged.attempt_count, lease.job.attempt_count);
    assert_eq!(unchanged.generation, lease.job.generation);
    assert!(store.claim_m1(Some(job.id)).await.unwrap().is_none());
    let failed = store.m1_job(job.id).await.unwrap();
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.last_error.as_deref(), Some("progress_timeout"));
    let attempts: Vec<(i64, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT generation,outcome,error_code FROM m1_attempt WHERE job_id=$1 ORDER BY generation",
    )
    .bind(job.id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        attempts,
        vec![(
            lease.job.generation,
            Some("failed".into()),
            Some("progress_timeout".into())
        )]
    );
    let ids: Vec<_> = leases.iter().map(|lease| lease.job.id).collect();
    assert_exhausted_without_new_attempts(&pool, &ids).await;
}
