//! Synthetic raw orders through actual capture/M1/M2 and the scoped single worker.
//! No fabricated progress, rewritten sealed inputs, altered rules or enlarged stack.
use super::*;
use dx::{
    application::{error::AppError, history_runs::HistoryRepository},
    domain::{history_request::HistoryRunRequest, history_work::HistoryPhase},
};
use std::{collections::BTreeMap, time::Duration};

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

#[sqlx::test]
async fn history_capacity_real_candidates_cross_1024_micro_steps_and_resume_one_fixed_day(
    pool: PgPool,
) {
    let mut diagnostic = String::from("preparing synthetic raw orders and sealed M1/M2 sources");
    // The first default-stack run took 288.84s with concurrent SQL tests. Keep
    // bounded scheduling headroom for the full suite; product budgets are unchanged.
    let completed = tokio::time::timeout(Duration::from_secs(600), async {
        let (mut store, sources, base) = m1::fixture(&pool).await;
        // Different proposition amounts prevent both exact repost deduplication
        // and automatic near-duplicate merging. All use an actual fixture code
        // with daily prices; none require fabricated security metadata.
        let inserted = sqlx::query(
            "INSERT INTO news_article(public_id,source,source_item_id,published_at,title,content,source_url)
             SELECT 'history-capacity-'||i,'synthetic','history-capacity-'||i,
                    '2026-10-09 02:00:00Z'::timestamptz,
                    '000001.SZ 签订'||i||'万元订单。','000001.SZ 签订'||i||'万元订单。',NULL
             FROM generate_series(1,270) i",
        )
        .execute(&pool)
        .await
        .unwrap()
        .rows_affected();
        assert_eq!(inserted, 270);
        let selected = next_day(&pool, &store, &sources, &base, 1, false).await;
        let calendar: serde_json::Value = sqlx::query_scalar(
            "SELECT request.request_payload->'calendar' FROM theme_evidence_run evidence
             JOIN job request ON request.id=evidence.report_id WHERE evidence.id=$1",
        )
        .bind(selected.evidence_run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        let mut request: HistoryRunRequest = serde_json::from_value(serde_json::json!({
            "intent_key":"synthetic-history-real-micro-capacity",
            "sources":[{"evidence_run_id":selected.evidence_run_id,"as_of":selected.context.as_of}],
            "calendar":calendar,"previous_episode_run_id":null,
        }))
        .unwrap();
        request.retry.max_attempts = 3;
        request.retry.lease_seconds = 300;
        request.validate().unwrap();
        let originals = old_products(&pool).await;
        let parent = store.create_history_job(&request).await.unwrap();
        assert_eq!(parent.total_units, 1);
        let frozen = store.history_input(parent.id).await.unwrap();
        let frozen_hash = frozen.content_hash(&request).unwrap();
        let (mut shutdown_sender, mut stop) = watch::channel(false);
        let mut candidates = None;
        let mut episode_identity = None;
        let mut resumed_child = None;
        let mut resume_generation = None;
        let mut calls = 0;

        for _ in 0..2500 {
            let progress = store.history_progress(parent.id).await.unwrap();
            diagnostic = format!(
                "calls={calls} parent={} state={} cursor={:?} last_error={:?}",
                parent.id, progress.job.state, progress.cursor, progress.job.last_error
            );
            assert_eq!(progress.job.total_units, 1, "{diagnostic}");
            assert!(
                !["failed", "cancelled"].contains(&progress.job.state.as_str()),
                "{diagnostic}"
            );
            if candidates.is_none() {
                match store.history_day_plan(parent.id, 0).await {
                    Ok(plan) => {
                        let step = store.episode_step(plan.episode_run_id).await.unwrap();
                        let actual = step.snapshots.len();
                        assert!(actual >= 255, "actual candidates={actual}; {diagnostic}");
                        assert_eq!(actual, plan.targets.targets.len());
                        assert!(step.absences.is_empty());
                        assert!(plan.targets.targets.iter().all(|target| {
                            target.candidate == Some(true) && !target.retired
                        }));
                        assert_eq!(step.content_hash, plan.episode_hash);
                        candidates = Some(actual);
                        episode_identity = Some((plan.episode_run_id, plan.episode_hash));
                        // This occurs immediately after the episode confirmation:
                        // the first state child may be queued but has not run yet.
                        assert_eq!(progress.completed_work, 1, "{diagnostic}");
                    }
                    Err(AppError::NotFound) => {
                        assert!(progress.cursor.micro_steps < 1024, "{diagnostic}");
                    }
                    Err(error) => panic!("day plan read failed: {error:?}; {diagnostic}"),
                }
            }

            if resumed_child.is_none()
                && progress.cursor.micro_steps > 1024
                && progress.job.checkpoint == 0
                && progress.job.state == "waiting"
            {
                assert!(candidates.is_some(), "{diagnostic}");
                let child_id = progress.waiting_child_id.expect("waiting owns a child");
                let child = store.m1_job(child_id).await.unwrap();
                assert!(
                    ["queued", "running", "retry_wait"].contains(&child.state.as_str()),
                    "resume requires unfinished child: state={} error={:?}; {diagnostic}",
                    child.state, child.last_error
                );
                assert_eq!(progress.cursor.day_index, 0, "{diagnostic}");
                let sealed_days: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_day'",
                )
                .bind(parent.id)
                .fetch_one(&pool)
                .await
                .unwrap();
                assert_eq!(sealed_days, 0, "{diagnostic}");
                let pending = store
                    .history_pending_work(parent.id, 0)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(pending.child_id, Some(child_id));
                assert!(pending.receipt.is_none());
                // Drop repository/worker control state at a durable dependency
                // boundary. Recovery must use the same database cursor and child.
                drop(store);
                drop(shutdown_sender);
                store = PgStore::new(pool.clone());
                let replacement = watch::channel(false);
                shutdown_sender = replacement.0;
                stop = replacement.1;
                let recovered = store.history_progress(parent.id).await.unwrap();
                assert_eq!(recovered.cursor, progress.cursor, "{diagnostic}");
                assert_eq!(recovered.job.checkpoint, 0, "{diagnostic}");
                assert_eq!(recovered.job.total_units, 1, "{diagnostic}");
                assert_eq!(recovered.waiting_child_id, Some(child_id));
                assert_eq!(recovered.registered_work, progress.registered_work);
                assert_eq!(recovered.completed_work, progress.completed_work);
                assert_eq!(
                    store.history_work(parent.id, &pending.work.work_key).await.unwrap().child_id,
                    Some(child_id)
                );
                resumed_child = Some(child_id);
                resume_generation = Some(progress.job.generation);
            }

            if progress.job.state == "succeeded" {
                assert!(resumed_child.is_some(), "no unfinished >1024 boundary: {diagnostic}");
                break;
            }
            assert_eq!(progress.job.checkpoint, 0, "{diagnostic}");
            calls += 1;
            if let Err(error) = run_m1_worker(
                &store, &FrozenEvidenceOnly, stop.clone(), true, Some(parent.id),
            )
            .await
            {
                let failed = store.history_progress(parent.id).await.unwrap();
                panic!("scoped worker failed: {error:?}; cursor={:?} last_error={:?}; {diagnostic}",
                    failed.cursor, failed.job.last_error);
            }
            // Bounded pacing allows an exiting heartbeat to release SKIP LOCKED
            // rows; it does not retry a failed task or invent business progress.
            tokio::time::sleep(Duration::from_millis(2)).await;
        }

        let progress = store.history_progress(parent.id).await.unwrap();
        diagnostic = format!(
            "calls={calls} parent={} state={} cursor={:?} last_error={:?}",
            parent.id, progress.job.state, progress.cursor, progress.job.last_error
        );
        assert_eq!(progress.job.state, "succeeded", "{diagnostic}");
        assert_eq!(progress.job.checkpoint, 1, "{diagnostic}");
        assert_eq!(progress.job.total_units, 1, "{diagnostic}");
        assert_eq!(progress.cursor.day_index, 1, "{diagnostic}");
        assert_eq!(progress.cursor.phase, HistoryPhase::Seal, "{diagnostic}");
        assert!(progress.cursor.micro_steps > 1024, "{diagnostic}");
        assert_eq!(progress.job.attempt_count, 1, "waits must not consume retries; {diagnostic}");
        assert!(progress.waiting_child_id.is_none());
        assert!(progress.cursor.after_key.is_none());
        assert!(progress.job.generation > resume_generation.unwrap(), "{diagnostic}");
        let child_id = resumed_child.unwrap();
        assert_eq!(store.m1_job(child_id).await.unwrap().state, "succeeded");
        let child_attempts: i64 = sqlx::query_scalar("SELECT count(*) FROM job_attempt WHERE job_id=$1")
            .bind(child_id).fetch_one(&pool).await.unwrap();
        assert_eq!(child_attempts, 1);

        let actual = candidates.unwrap();
        let day = store.history_day(parent.id, 0).await.unwrap();
        day.validate().unwrap();
        assert_eq!(day.states.len(), actual);
        assert_eq!(day.outcomes.len(), actual);
        assert!(day.outcomes.iter().all(|outcome| outcome.trigger_day == Some(0)));
        let (episode_id, episode_hash) = episode_identity.unwrap();
        assert_eq!(day.episode.receipt.child_id, episode_id);
        assert_eq!(day.episode.receipt.result_hash, episode_hash);
        assert_eq!(store.episode_step(episode_id).await.unwrap().content_hash, episode_hash);
        let expected_work = 1 + day.states.len() + day.outcomes.len();
        assert_eq!(progress.registered_work, expected_work);
        assert_eq!(progress.completed_work, expected_work);
        let inventory: (i64, i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_work'),
                    (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_child'),
                    (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_result'),
                    (SELECT (progress_state#>>'{cursor,micro_steps}')::bigint FROM job WHERE id=$1),
                    (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_day'),
                    (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_day')",
        ).bind(parent.id).fetch_one(&pool).await.unwrap();
        assert_eq!(inventory, (expected_work as i64, expected_work as i64, expected_work as i64,
            progress.cursor.micro_steps as i64, 1, 1), "{diagnostic}");
        let children: (i64, i64, i64) = sqlx::query_as(
            "SELECT count(*),count(DISTINCT child.id),count(*) FILTER(WHERE child.state<>'succeeded')
             FROM job_unit_receipt c JOIN job child ON child.id=c.child_job_id
             WHERE c.job_id=$1 AND c.unit_kind='history_child'",
        ).bind(parent.id).fetch_one(&pool).await.unwrap();
        assert_eq!(children, (expected_work as i64, expected_work as i64, 0));
        let attempts: (i64, i64, i64) = sqlx::query_as(
            "SELECT count(*),count(*) FILTER(WHERE outcome='waiting'),count(*) FILTER(WHERE outcome='succeeded')
             FROM job_attempt WHERE job_id=$1",
        ).bind(parent.id).fetch_one(&pool).await.unwrap();
        assert_eq!(attempts, (progress.job.generation, progress.job.generation-1, 1));
        assert!(attempts.1 > i64::from(request.retry.max_attempts));
        let current = old_products(&pool).await;
        for (key, hash) in originals {
            assert_eq!(current.get(&key), Some(&hash), "sealed product {key:?} changed");
        }
        let repeated = store.history_input(parent.id).await.unwrap();
        assert_eq!(repeated.frozen_at, frozen.frozen_at);
        assert_eq!(repeated.content_hash(&request).unwrap(), frozen_hash);
        eprintln!("history capacity: actual_candidates={actual}, micro_steps={}, child_results={expected_work}, worker_calls={calls}, waiting_attempts={}",
            progress.cursor.micro_steps, attempts.1);
        drop(shutdown_sender);
    })
    .await;
    assert!(
        completed.is_ok(),
        "600-second capacity deadline exceeded; {diagnostic}"
    );
}
