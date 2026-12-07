//! Synthetic durable execution over actual sealed products and real PostgreSQL.
use super::{
    research_registration::{old_products, registered},
    *,
};
use dx::application::{
    research_persistence::{ResearchPersistenceRepository, ResearchPreparationStatus},
    research_runs::ResearchRepository,
};
use std::time::Duration;

async fn once(store: &PgStore, id: Uuid) {
    let (_sender, stop) = watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(30),
        run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(id)),
    )
    .await
    .unwrap()
    .unwrap();
}

async fn first_batch(store: &PgStore, id: Uuid) -> M1Lease {
    let input = store.research_registration(id).await.unwrap();
    let batch = input.prepared.batch(0, &input.request.rules).unwrap();
    let mut lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    lease.job = store.commit_research_batch(&lease, &batch).await.unwrap();
    assert_eq!(lease.job.checkpoint, 1);
    lease
}

async fn blocked_registration(pool: &PgPool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND pid<>pg_backend_pid() AND wait_event_type='Lock' AND query LIKE '%octet_length(payload%')")
                .fetch_one(pool).await.unwrap();
            if waiting { return; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("worker must reach the blocked registration read");
}

#[sqlx::test(migrations = "./migrations")]
async fn research_worker_seals_all_samples_and_preserves_frozen_inputs_without_source_calls(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let input = store.research_registration(id).await.unwrap();
    let before = old_products(&pool).await;
    // Execution uses the sealed registration, not changing raw upstream tables.
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    once(&store, id).await;
    let job = store.m1_job(id).await.unwrap();
    assert_eq!(job.state, "succeeded");
    assert_eq!(job.checkpoint, job.total_units);
    let result = store.research_result(id).await.unwrap();
    assert_eq!(result.status, ResearchPreparationStatus::InsufficientData);
    assert!(!result.model_fitted && !result.research_eligible);
    assert_eq!(result.counts, input.prepared.preparation.counts);
    for plan in &input.prepared.preparation.batches {
        assert_eq!(
            serde_json::to_vec(&store.research_batch(id, plan.ordinal).await.unwrap()).unwrap(),
            serde_json::to_vec(
                &input
                    .prepared
                    .batch(plan.ordinal, &input.request.rules)
                    .unwrap()
            )
            .unwrap()
        );
    }
    once(&store, id).await;
    assert_eq!(store.m1_job(id).await.unwrap().attempt_count, 1);
    assert_eq!(result, store.research_result(id).await.unwrap());
    assert_eq!(before, old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn research_worker_takes_over_committed_prefix_and_fences_old_attempt(pool: PgPool) {
    let (store, _, id) = registered(&pool).await;
    let old = first_batch(&store, id).await;
    let frozen = serde_json::to_vec(&store.research_batch(id, 0).await.unwrap()).unwrap();
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let new = store.claim_m1(Some(id)).await.unwrap().unwrap();
    assert!(new.job.generation > old.job.generation);
    assert_eq!(new.job.checkpoint, 1);
    assert_eq!(new.job.deadline_at, old.job.deadline_at);
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, old, stop.clone())
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let done = run_m1_owned(&store, &FrozenEvidenceOnly, new, stop)
        .await
        .unwrap();
    assert_eq!(done.state, "succeeded");
    assert_eq!(done.attempt_count, 2);
    assert_eq!(
        frozen,
        serde_json::to_vec(&store.research_batch(id, 0).await.unwrap()).unwrap()
    );
    let generations: Vec<i64> = sqlx::query_scalar(
        "SELECT generation FROM m1_committed_unit WHERE job_id=$1 ORDER BY ordinal",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(generations[0], 1);
    assert!(generations[1..].iter().all(|g| *g == 2));
}

#[sqlx::test(migrations = "./migrations")]
async fn research_worker_heartbeats_during_read_and_shutdown_releases_attempt(pool: PgPool) {
    let (store, mut request, original) = registered(&pool).await;
    store.cancel_m1(original).await.unwrap();
    request.intent_key = "synthetic-research-heartbeat-shutdown".into();
    request.retry.lease_seconds = 3;
    request.retry.heartbeat_seconds = 1;
    let id = store.create_research_job(&request).await.unwrap().id;
    let lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE research_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (sender, stop) = watch::channel(false);
    let worker_store = store.clone();
    let worker =
        tokio::spawn(
            async move { run_m1_owned(&worker_store, &FrozenEvidenceOnly, lease, stop).await },
        );
    blocked_registration(&pool).await;
    tokio::time::sleep(Duration::from_millis(3500)).await;
    let alive:bool=sqlx::query_scalar("SELECT state='running' AND lease_until>clock_timestamp() AND heartbeat_at>created_at+interval '2 seconds' FROM m1_job WHERE id=$1")
        .bind(id).fetch_one(&pool).await.unwrap();
    assert!(alive, "blocked source read must not starve the heartbeat");
    sender.send(true).unwrap();
    let stopped = tokio::time::timeout(Duration::from_secs(5), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(stopped.state, "queued");
    assert_eq!(stopped.checkpoint, 0);
    lock.rollback().await.unwrap();
    once(&store, id).await;
    assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
    assert_eq!(store.m1_job(id).await.unwrap().attempt_count, 2);
}

#[sqlx::test(migrations = "./migrations")]
async fn research_worker_cancel_preserves_committed_prefix_without_result(pool: PgPool) {
    let (store, _, id) = registered(&pool).await;
    let lease = first_batch(&store, id).await;
    let frozen = serde_json::to_vec(&store.research_batch(id, 0).await.unwrap()).unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE research_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (_sender, stop) = watch::channel(false);
    let worker_store = store.clone();
    let worker =
        tokio::spawn(
            async move { run_m1_owned(&worker_store, &FrozenEvidenceOnly, lease, stop).await },
        );
    blocked_registration(&pool).await;
    assert_eq!(store.cancel_m1(id).await.unwrap().state, "cancelled");
    let done = tokio::time::timeout(Duration::from_secs(10), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(done.state, "cancelled");
    assert_eq!(done.checkpoint, 1);
    lock.rollback().await.unwrap();
    assert_eq!(
        frozen,
        serde_json::to_vec(&store.research_batch(id, 0).await.unwrap()).unwrap()
    );
    assert_eq!(
        store.research_result(id).await.unwrap_err().code(),
        "not_found"
    );
    assert!(store.claim_m1(Some(id)).await.unwrap().is_none());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_worker_unit_timeout_retries_without_resetting_input_or_deadline(pool: PgPool) {
    let (store, mut req, original) = registered(&pool).await;
    store.cancel_m1(original).await.unwrap();
    req.intent_key = "synthetic-research-unit-timeout".into();
    req.retry.unit_timeout_seconds = 1;
    let job = store.create_research_job(&req).await.unwrap();
    let frozen = serde_json::to_vec(&store.research_registration(job.id).await.unwrap()).unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE research_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (_sender, stop) = watch::channel(false);
    let done = run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
        .await
        .unwrap();
    assert_eq!(done.state, "retry_wait");
    assert_eq!(done.last_error.as_deref(), Some("work_timeout"));
    assert_eq!(done.checkpoint, 0);
    lock.rollback().await.unwrap();
    sqlx::query("UPDATE m1_job SET next_run_at=clock_timestamp() WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    once(&store, job.id).await;
    let done = store.m1_job(job.id).await.unwrap();
    assert_eq!(done.state, "succeeded");
    assert_eq!(done.attempt_count, 2);
    assert_eq!(done.deadline_at, job.deadline_at);
    assert_eq!(
        frozen,
        serde_json::to_vec(&store.research_registration(job.id).await.unwrap()).unwrap()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_worker_corrupt_frozen_input_fails_instead_of_insufficient_data(pool: PgPool) {
    let (store, _, id) = registered(&pool).await;
    let before = old_products(&pool).await;
    sqlx::query("ALTER TABLE research_intent DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE research_intent SET frozen_input=jsonb_set(frozen_input,'{preparation,samples,0,sample_hash}',to_jsonb(repeat('f',64))) WHERE job_id=$1")
        .bind(id).execute(&pool).await.unwrap();
    sqlx::query("ALTER TABLE research_intent ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    once(&store, id).await;
    let done = store.m1_job(id).await.unwrap();
    assert_eq!(done.state, "failed");
    assert_eq!(done.last_error.as_deref(), Some("context_conflict"));
    assert_eq!(done.checkpoint, 0);
    assert_eq!(
        store.research_result(id).await.unwrap_err().code(),
        "not_found"
    );
    assert_eq!(before, old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn research_worker_expired_deadline_keeps_committed_prefix(pool: PgPool) {
    let (store, _, id) = registered(&pool).await;
    let lease = first_batch(&store, id).await;
    let frozen = serde_json::to_vec(&store.research_batch(id, 0).await.unwrap()).unwrap();
    let error = sqlx::query(
        "UPDATE m1_job SET deadline_at=clock_timestamp()-interval '1 second' WHERE id=$1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("55000")
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE m1_job DISABLE TRIGGER m1_job_guard")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET deadline_at=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE m1_job ENABLE TRIGGER m1_job_guard")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    once(&store, id).await;
    let done = store.m1_job(id).await.unwrap();
    assert_eq!(done.state, "failed");
    assert_eq!(done.last_error.as_deref(), Some("deadline_exceeded"));
    assert_eq!(done.checkpoint, 1);
    assert_eq!(
        frozen,
        serde_json::to_vec(&store.research_batch(id, 0).await.unwrap()).unwrap()
    );
    assert_eq!(
        store.research_result(id).await.unwrap_err().code(),
        "not_found"
    );
}
