//! Full synthetic replay through the production worker and real PostgreSQL ownership.
use super::*;
use dx::{
    application::{
        history_runs::{HistoryDayResult, HistoryRepository},
        outcome_runs::OutcomeRepository,
    },
    domain::{
        history_request::HistoryRunRequest, history_state_plan::state_targets,
        history_work::HistoryPhase, outcome_version::OutcomeRevisionKind,
    },
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

fn request_for_worker(mut request: HistoryRunRequest) -> HistoryRunRequest {
    request.retry.max_attempts = 1;
    request.retry.lease_seconds = 300;
    request.validate().unwrap();
    request
}

async fn once(store: &PgStore, parent: Uuid, stop: watch::Receiver<bool>) {
    run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(parent))
        .await
        .unwrap();
}

async fn drive(store: &PgStore, parent: Uuid, stop: watch::Receiver<bool>) {
    tokio::time::timeout(Duration::from_secs(120), async {
        // One sequential worker invocation at a time. This also bounds harmless
        // SKIP LOCKED misses from a completing heartbeat; no failed run is retried.
        for _ in 0..512 {
            let job = store.m1_job(parent).await.unwrap();
            if job.state == "succeeded" {
                return;
            }
            assert!(
                !["failed", "cancelled"].contains(&job.state.as_str()),
                "history unexpectedly terminated: {job:?}"
            );
            once(store, parent, stop.clone()).await;
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert_eq!(
            store.m1_job(parent).await.unwrap().state,
            "succeeded",
            "history exceeded the explicit 512-invocation test budget"
        );
    })
    .await
    .expect("two-day synthetic history finishes within 120 seconds");
}

async fn old_products(pool: &PgPool) -> BTreeMap<(String, Uuid), String> {
    let rows: Vec<(String, Uuid, String)> = sqlx::query_as(
        "SELECT 'report'::text,id,content_hash FROM candidate_report WHERE sealed
         UNION ALL SELECT 'evidence',id,content_hash FROM theme_evidence_run WHERE sealed
         UNION ALL SELECT 'episode',id,content_hash FROM episode_run WHERE sealed",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(kind, id, hash)| ((kind, id), hash))
        .collect()
}

async fn inventory(pool: &PgPool, parent: Uuid) -> (i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_work'),
                (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_child'),
                (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_result'),
                (SELECT (progress_state#>>'{cursor,micro_steps}')::bigint FROM job WHERE id=$1)",
    )
    .bind(parent)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn assert_complete(
    pool: &PgPool,
    store: &PgStore,
    parent: Uuid,
    request: &HistoryRunRequest,
) -> Vec<HistoryDayResult> {
    assert_eq!(request.sources.len(), 2);
    let progress = store.history_progress(parent).await.unwrap();
    assert_eq!(progress.job.state, "succeeded");
    assert_eq!(progress.job.checkpoint, request.sources.len());
    assert_eq!(progress.job.total_units, request.sources.len());
    assert_eq!(progress.job.attempt_count, 1);
    assert!(progress.job.generation > i64::from(request.retry.max_attempts));
    assert_eq!(progress.cursor.day_index, request.sources.len());
    assert_eq!(progress.cursor.phase, HistoryPhase::Seal);
    assert!(progress.cursor.after_key.is_none());
    assert!(progress.waiting_child_id.is_none());
    assert!(progress.cursor.micro_steps > request.sources.len());
    let frozen = store.history_input(parent).await.unwrap();
    let mut days = Vec::new();
    let mut triggers = BTreeSet::new();
    let mut initial_versions = BTreeMap::new();
    let mut expected_work = 0;
    for day_index in 0..request.sources.len() {
        let day = store.history_day(parent, day_index).await.unwrap();
        day.validate().unwrap();
        let plan = store.history_day_plan(parent, day_index).await.unwrap();
        let episode = store
            .episode_step(day.episode.receipt.child_id)
            .await
            .unwrap();
        assert_eq!(
            day.source_hash,
            content_hash(&frozen.days[day_index]).unwrap()
        );
        assert_eq!(day.day_plan_hash, plan.content_hash);
        assert_eq!(plan.episode_run_id, day.episode.receipt.child_id);
        assert_eq!(plan.episode_hash, episode.content_hash);
        assert_eq!(day.episode.receipt.result_hash, episode.content_hash);
        assert_eq!(
            plan.targets,
            state_targets(
                &episode,
                frozen.days[day_index].observations,
                &request.episode_rules
            )
            .unwrap()
        );
        let state_ids: Vec<_> = day
            .states
            .iter()
            .map(|state| state.episode_id.as_deref().unwrap())
            .collect();
        let target_ids: Vec<_> = plan
            .targets
            .targets
            .iter()
            .map(|target| target.episode_id.as_str())
            .collect();
        assert_eq!(
            state_ids, target_ids,
            "all current and absent targets need state references"
        );
        for reference in &day.states {
            let state = store
                .state_result(reference.receipt.child_id)
                .await
                .unwrap();
            assert_eq!(state.content_hash, reference.receipt.result_hash);
            let last = state.snapshots.last().unwrap();
            assert_eq!(last.frame.as_of, request.sources[day_index].as_of);
            assert_eq!(
                Some(last.episode_id.as_str()),
                reference.episode_id.as_deref()
            );
            assert_eq!(
                Some(last.content_hash.as_str()),
                reference.receipt.snapshot_hash.as_deref()
            );
        }
        // Enumerate every sealed observation, including any unmapped or
        // nonresponsive fixture candidate. Never filter by pool, state or return.
        let current: BTreeSet<_> = episode
            .snapshots
            .iter()
            .map(|snapshot| (day_index, snapshot.episode_id.clone()))
            .collect();
        assert!(!current.is_empty());
        let actual_initial: BTreeSet<_> = day
            .outcomes
            .iter()
            .filter(|reference| reference.trigger_day == Some(day_index))
            .map(|reference| (day_index, reference.episode_id.clone().unwrap()))
            .collect();
        assert_eq!(actual_initial, current);
        triggers.extend(current);
        let actual_all: BTreeSet<_> = day
            .outcomes
            .iter()
            .map(|reference| {
                (
                    reference.trigger_day.unwrap(),
                    reference.episode_id.clone().unwrap(),
                )
            })
            .collect();
        // The fixture has two days, so the final day completes every older trigger
        // while publishing just one initial version for each new trigger.
        assert_eq!(actual_all, triggers);
        assert_eq!(day.outcomes.len(), actual_all.len());
        for reference in &day.outcomes {
            let coordinate = (
                reference.trigger_day.unwrap(),
                reference.episode_id.clone().unwrap(),
            );
            let run = store.outcome_run(reference.receipt.child_id).await.unwrap();
            let output = store
                .outcome_result(reference.receipt.child_id)
                .await
                .unwrap();
            assert!(run.sealed);
            assert_eq!(
                run.content_hash.as_deref(),
                Some(reference.receipt.result_hash.as_str())
            );
            assert_eq!(output.content_hash, reference.receipt.result_hash);
            assert_eq!(
                Some(run.plan_hash.as_str()),
                reference.receipt.plan_hash.as_deref()
            );
            assert_eq!(run.evaluation_as_of, request.sources[day_index].as_of);
            assert_eq!(run.source_as_of, request.sources[day_index].as_of);
            assert_eq!(output.returns.windows.len(), 4);
            assert_eq!(output.plan.candidate.episode_id, coordinate.1);
            if coordinate.0 == day_index {
                assert_eq!(run.revision_kind, OutcomeRevisionKind::Initial);
                assert!(run.previous_run_id.is_none());
                assert!(
                    initial_versions
                        .insert(coordinate, (run.id, run.plan_hash))
                        .is_none()
                );
            } else {
                let initial = initial_versions.get(&coordinate).unwrap();
                assert_eq!(run.revision_kind, OutcomeRevisionKind::Completion);
                assert_eq!(run.previous_run_id, Some(initial.0));
                assert_eq!(run.plan_hash, initial.1);
            }
        }
        expected_work += 1 + day.states.len() + day.outcomes.len();
        days.push(day);
    }
    assert_eq!(progress.cursor.trigger_count, triggers.len());
    assert_eq!(progress.registered_work, expected_work);
    assert_eq!(progress.completed_work, expected_work);
    let counts = inventory(pool, parent).await;
    assert_eq!(
        counts,
        (
            expected_work as i64,
            expected_work as i64,
            expected_work as i64,
            progress.cursor.micro_steps as i64
        )
    );
    let children: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),count(DISTINCT j.id),count(*) FILTER (WHERE j.state<>'succeeded')
         FROM job_unit_receipt c JOIN job j ON j.id=c.child_job_id
         WHERE c.job_id=$1 AND c.unit_kind='history_child'",
    )
    .bind(parent)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(children, (expected_work as i64, expected_work as i64, 0));
    let attempts: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),count(*) FILTER (WHERE outcome='waiting'),count(*) FILTER (WHERE outcome='succeeded')
         FROM job_attempt WHERE job_id=$1",
    ).bind(parent).fetch_one(pool).await.unwrap();
    assert_eq!(
        attempts,
        (progress.job.generation, progress.job.generation - 1, 1)
    );
    days
}

#[sqlx::test]
async fn history_single_worker_completes_every_daily_target_and_preserves_repeatable_products(
    pool: PgPool,
) {
    let (store, _, request) = super::history_sources::fixture(&pool).await;
    let request = request_for_worker(request);
    let old = old_products(&pool).await;
    let parent = store.create_history_job(&request).await.unwrap();
    let frozen = store.history_input(parent.id).await.unwrap();
    let input_hash = frozen.content_hash(&request).unwrap();
    let (_sender, stop) = watch::channel(false);
    drive(&store, parent.id, stop.clone()).await;
    let days = assert_complete(&pool, &store, parent.id, &request).await;
    let current_products = old_products(&pool).await;
    for (key, hash) in old {
        assert_eq!(
            current_products.get(&key),
            Some(&hash),
            "existing product {key:?} changed"
        );
    }
    assert_eq!(
        store
            .history_input(parent.id)
            .await
            .unwrap()
            .content_hash(&request)
            .unwrap(),
        input_hash
    );
    let before_counts = inventory(&pool, parent.id).await;
    let before_job = serde_json::to_value(store.m1_job(parent.id).await.unwrap()).unwrap();
    assert_eq!(
        store.create_history_job(&request).await.unwrap().id,
        parent.id
    );
    once(&store, parent.id, stop).await;
    assert_eq!(
        serde_json::to_value(store.m1_job(parent.id).await.unwrap()).unwrap(),
        before_job
    );
    assert_eq!(inventory(&pool, parent.id).await, before_counts);
    for (index, day) in days.iter().enumerate() {
        assert_eq!(
            serde_json::to_vec(&store.history_day(parent.id, index).await.unwrap()).unwrap(),
            serde_json::to_vec(day).unwrap()
        );
    }
    let repeated = store.history_input(parent.id).await.unwrap();
    assert_eq!(repeated.frozen_at, frozen.frozen_at);
    assert_eq!(repeated.content_hash(&request).unwrap(), input_hash);
}

#[sqlx::test]
async fn history_worker_recovers_waiting_and_sealed_child_before_parent_confirmation(pool: PgPool) {
    let (store, _, request) = super::history_sources::fixture(&pool).await;
    let request = request_for_worker(request);
    let parent = store.create_history_job(&request).await.unwrap();
    let (_sender, stop) = watch::channel(false);
    tokio::time::timeout(Duration::from_secs(120), once(&store, parent.id, stop))
        .await
        .unwrap();
    let waiting = store.history_progress(parent.id).await.unwrap();
    assert_eq!(waiting.job.state, "waiting");
    assert_eq!(waiting.job.checkpoint, 0);
    assert_eq!(waiting.cursor.day_index, 0);
    assert_eq!(waiting.registered_work, 1);
    assert_eq!(waiting.completed_work, 0);
    let child_id = waiting.waiting_child_id.unwrap();
    let pending = store
        .history_pending_work(parent.id, waiting.cursor.day_index)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.child_id, Some(child_id));
    assert_eq!(pending.work.child.kind(), "theme_episodes");
    assert!(pending.receipt.is_none());
    assert_eq!(store.m1_job(child_id).await.unwrap().state, "queued");
    let at_wait = inventory(&pool, parent.id).await;
    let child_intent = pending.work.child.intent_key().to_owned();
    let work_key = pending.work.work_key;
    drop(store);

    // A new repository and shutdown receiver model a process restart. One scoped
    // --once claims the owned child, not the waiting parent; it does not confirm it.
    let resumed = PgStore::new(pool.clone());
    let (_sender, stop) = watch::channel(false);
    tokio::time::timeout(Duration::from_secs(120), once(&resumed, parent.id, stop))
        .await
        .unwrap();
    assert_eq!(resumed.m1_job(child_id).await.unwrap().state, "succeeded");
    let sealed = resumed.episode_step(child_id).await.unwrap();
    let boundary = resumed.history_progress(parent.id).await.unwrap();
    assert_eq!(boundary.job.state, "waiting");
    assert_eq!(boundary.cursor, waiting.cursor);
    assert_eq!(boundary.completed_work, 0);
    assert_eq!(inventory(&pool, parent.id).await, at_wait);
    assert!(
        resumed
            .history_work(parent.id, &work_key)
            .await
            .unwrap()
            .receipt
            .is_none()
    );
    drop(resumed);

    // Resume again at the committed-child/unconfirmed-parent boundary. The
    // original child identity and result must be retained, not executed afresh.
    let recovered = PgStore::new(pool.clone());
    let (_sender, stop) = watch::channel(false);
    drive(&recovered, parent.id, stop).await;
    assert_complete(&pool, &recovered, parent.id, &request).await;
    let acknowledged = recovered.history_work(parent.id, &work_key).await.unwrap();
    assert_eq!(acknowledged.child_id, Some(child_id));
    assert_eq!(
        acknowledged.receipt.unwrap().result_hash,
        sealed.content_hash
    );
    assert_eq!(
        recovered.episode_step(child_id).await.unwrap().content_hash,
        sealed.content_hash
    );
    let originals: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM job WHERE intent_key=$3),
                (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_child' AND step_key=$2),
                (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_result' AND step_key=$2)",
    ).bind(parent.id).bind(&work_key).bind(&child_intent).fetch_one(&pool).await.unwrap();
    assert_eq!(originals, (1, 1, 1));
    let executions: i64 = sqlx::query_scalar("SELECT count(*) FROM job_attempt WHERE job_id=$1")
        .bind(child_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(executions, 1);
}
