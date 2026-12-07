//! Synthetic process-loss/deadline boundaries in disposable PostgreSQL databases.
use super::*;
use dx::{
    application::{
        error::AppError,
        history_runs::{HistoryMutation, HistoryRepository},
        member_runs::MemberRepository,
    },
    domain::{history_request::HistoryRunRequest, member_request::MemberRunRequest},
};
use std::time::Duration;

fn configure(mut request: HistoryRunRequest) -> HistoryRunRequest {
    request.retry.lease_seconds = 300;
    request.retry.max_attempts = 3;
    request.validate().unwrap();
    request
}

async fn once(store: &PgStore, parent: Uuid) {
    let (_sender, stop) = watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(120),
        run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(parent)),
    )
    .await
    .expect("bounded worker invocation")
    .unwrap();
}

async fn finish_history(store: &PgStore, parent: Uuid) {
    tokio::time::timeout(Duration::from_secs(120), async {
        for _ in 0..512 {
            let job = store.m1_job(parent).await.unwrap();
            if job.state == "succeeded" {
                return;
            }
            assert!(
                !["failed", "cancelled"].contains(&job.state.as_str()),
                "{job:?}"
            );
            once(store, parent).await;
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert_eq!(
            store.m1_job(parent).await.unwrap().state,
            "succeeded",
            "bounded 512-step driver exhausted"
        );
    })
    .await
    .expect("bounded complete replay after recovery");
}

async fn inventory(pool: &PgPool, parent: Uuid) -> (i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM theme_history_work WHERE parent_id=$1),
                (SELECT count(*) FROM theme_history_child WHERE parent_id=$1),
                (SELECT count(*) FROM theme_history_child_result WHERE parent_id=$1),
                (SELECT count(*) FROM theme_history_day WHERE parent_id=$1)",
    )
    .bind(parent)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn ownership_lost(error: AppError) {
    match error {
        AppError::Domain(error) => {
            assert_eq!(error.code, "ownership_lost");
            assert_eq!(error.field, "lease");
        }
        other => panic!("expected ownership_lost, got {other:?}"),
    }
}

#[sqlx::test]
async fn exhausted_parent_beyond_reaper_batch_cannot_run_its_unregistered_child(pool: PgPool) {
    let (store, _, request) = super::history_sources::fixture(&pool).await;
    let mut request = configure(request);
    request.retry.max_attempts = 1;
    let mut original_sources = Vec::new();
    for source in &request.sources {
        let original = store.theme_run(source.evidence_run_id).await.unwrap();
        assert!(original.sealed);
        original_sources.push(original);
    }

    // Synthetic scheduling pressure over the same real sealed M2 fixture.
    // Claim every parent before releasing any: active 300-second leases keep
    // setup from reaping a previously exhausted parent on the next claim.
    let mut blockers = Vec::with_capacity(64);
    for index in 0..64 {
        request.intent_key = format!("synthetic-history-budget-blocker-{index:02}");
        let parent = store.create_history_job(&request).await.unwrap();
        blockers.push(store.claim_m1(Some(parent.id)).await.unwrap().unwrap());
    }
    request.intent_key = "synthetic-history-budget-target".into();
    let parent = store.create_history_job(&request).await.unwrap();
    let mut owner = store.claim_m1(Some(parent.id)).await.unwrap().unwrap();
    let before = store.history_cursor(parent.id).await.unwrap();
    let (planned, mutation) = store.history_next_plan(parent.id, &before).await.unwrap();
    let HistoryMutation::Plan { works } = &mutation else {
        panic!("first episode plan expected")
    };
    assert_eq!(works.len(), 1);
    let work = works[0].clone();
    owner.job = store
        .commit_history(&owner, &before, &planned, &mutation)
        .await
        .unwrap();
    let child = store
        .history_create_child(parent.id, &work.work_key)
        .await
        .unwrap();
    assert_eq!(child.state, "queued");
    assert_eq!(child.attempt_count, 0);
    assert!(
        store
            .history_work(parent.id, &work.work_key)
            .await
            .unwrap()
            .child_id
            .is_none()
    );
    assert_eq!(inventory(&pool, parent.id).await, (1, 0, 0, 0));

    let mut parent_ids = Vec::with_capacity(65);
    for lease in blockers.iter().chain(std::iter::once(&owner)) {
        let released = store.end_m1(lease, None).await.unwrap();
        assert_eq!(released.state, "queued");
        assert_eq!(released.attempt_count, 1);
        assert_eq!(released.retry.max_attempts, 1);
        parent_ids.push(released.id);
    }
    let expired: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM m1_job WHERE id=ANY($1) AND kind='theme_history'
         AND state='queued' AND attempt_count=(retry->>'max_attempts')::int
         AND deadline_at>clock_timestamp() ORDER BY created_at,id",
    )
    .bind(&parent_ids)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(expired.len(), 65);
    assert_eq!(expired, parent_ids);
    assert_eq!(parent_ids[64], parent.id);

    // A direct child scope must enforce its parent's exhausted budget even
    // though this reap can only terminate the first 64 older parents.
    let claimed = tokio::time::timeout(Duration::from_secs(5), store.claim_m1(Some(child.id)))
        .await
        .expect("bounded child claim behind an exhausted parent")
        .unwrap();
    assert!(
        claimed.is_none(),
        "child bypassed parent budget: {claimed:?}"
    );
    let unchanged_parent = store.m1_job(parent.id).await.unwrap();
    assert_eq!(unchanged_parent.state, "queued");
    assert_eq!(unchanged_parent.attempt_count, 1);
    assert_eq!(unchanged_parent.generation, owner.job.generation);
    let unchanged_child = store.m1_job(child.id).await.unwrap();
    assert_eq!(unchanged_child.state, "queued");
    assert_eq!(unchanged_child.attempt_count, 0);
    assert_eq!(unchanged_child.generation, 0);
    let reaped: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM m1_job WHERE id=ANY($1)
         AND state='failed' AND last_error='attempts_exhausted'
         AND attempt_count=1 AND generation=1 AND checkpoint=0",
    )
    .bind(&parent_ids[..64])
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reaped, 64);

    assert!(
        tokio::time::timeout(Duration::from_secs(5), store.claim_m1(Some(parent.id)))
            .await
            .expect("bounded remaining parent reap")
            .unwrap()
            .is_none()
    );
    let failed = store.history_progress(parent.id).await.unwrap();
    assert_eq!(failed.job.state, "failed");
    assert_eq!(failed.job.last_error.as_deref(), Some("attempts_exhausted"));
    assert_eq!(failed.job.attempt_count, 1);
    assert_eq!(failed.job.checkpoint, 0);
    assert_eq!(failed.cursor, planned);
    let cancelled = store.m1_job(child.id).await.unwrap();
    assert_eq!(cancelled.state, "cancelled");
    assert_eq!(cancelled.last_error.as_deref(), Some("attempts_exhausted"));
    assert_eq!(cancelled.attempt_count, 0);
    assert_eq!(cancelled.generation, 0);
    let child_execution: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM m1_attempt WHERE job_id=$1),
                (SELECT count(*) FROM m1_committed_unit WHERE job_id=$1)",
    )
    .bind(child.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(child_execution, (0, 0));
    assert_eq!(inventory(&pool, parent.id).await, (1, 0, 0, 0));
    for original in original_sources {
        let retained = store.theme_run(original.id).await.unwrap();
        assert!(retained.sealed);
        assert_eq!(retained.content_hash, original.content_hash);
        assert_eq!(store.m1_job(original.id).await.unwrap().state, "succeeded");
    }
}

#[sqlx::test]
async fn history_takeover_recovers_child_created_before_registration_without_duplicate_execution(
    pool: PgPool,
) {
    let (store, _, request) = super::history_sources::fixture(&pool).await;
    let request = configure(request);
    let parent = store.create_history_job(&request).await.unwrap();
    let original_input = store
        .history_input(parent.id)
        .await
        .unwrap()
        .content_hash(&request)
        .unwrap();
    let mut old = claim_released(&store, parent.id).await;
    let before = store.history_cursor(parent.id).await.unwrap();
    let (planned, mutation) = store.history_next_plan(parent.id, &before).await.unwrap();
    let HistoryMutation::Plan { works } = &mutation else {
        panic!("first episode plan expected")
    };
    assert_eq!(works.len(), 1);
    let work = works[0].clone();
    old.job = store
        .commit_history(&old, &before, &planned, &mutation)
        .await
        .unwrap();
    let child = store
        .history_create_child(parent.id, &work.work_key)
        .await
        .unwrap();
    assert_eq!(child.state, "queued");
    assert!(
        store
            .history_work(parent.id, &work.work_key)
            .await
            .unwrap()
            .child_id
            .is_none()
    );
    assert_eq!(inventory(&pool, parent.id).await, (1, 0, 0, 0));
    // Synthetic process loss: only expire the mutable lease. Frozen deadline,
    // retry budget, input and work content are never changed for this takeover.
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(parent.id)
        .execute(&pool)
        .await
        .unwrap();
    drop(store);

    let recovered = PgStore::new(pool.clone());
    once(&recovered, parent.id).await;
    let resumed = recovered.history_progress(parent.id).await.unwrap();
    assert_eq!(resumed.job.state, "waiting");
    assert_eq!(resumed.job.attempt_count, 2);
    assert!(resumed.job.generation > old.job.generation);
    assert_eq!(resumed.job.deadline_at, parent.deadline_at);
    assert_eq!(resumed.waiting_child_id, Some(child.id));
    assert_eq!(
        recovered
            .history_work(parent.id, &work.work_key)
            .await
            .unwrap()
            .child_id,
        Some(child.id)
    );
    let mut attempted = planned.clone();
    attempted.micro_steps += 1;
    ownership_lost(
        recovered
            .commit_history(
                &old,
                &planned,
                &attempted,
                &HistoryMutation::Register {
                    work_key: work.work_key.clone(),
                    child_id: child.id,
                },
            )
            .await
            .unwrap_err(),
    );
    assert_eq!(
        recovered.history_cursor(parent.id).await.unwrap(),
        resumed.cursor
    );
    finish_history(&recovered, parent.id).await;
    let done = recovered.history_progress(parent.id).await.unwrap();
    assert_eq!(done.job.checkpoint, request.sources.len());
    assert_eq!(done.job.total_units, request.sources.len());
    assert_eq!(
        done.job.attempt_count, 2,
        "dependency waits cannot spend takeover retries"
    );
    assert!(done.job.generation > i64::from(request.retry.max_attempts));
    assert_eq!(done.job.deadline_at, parent.deadline_at);
    assert_eq!(
        recovered
            .history_input(parent.id)
            .await
            .unwrap()
            .content_hash(&request)
            .unwrap(),
        original_input
    );
    assert_eq!(
        serde_json::to_value(recovered.history_request(parent.id).await.unwrap()).unwrap(),
        serde_json::to_value(&request).unwrap()
    );
    let counts = inventory(&pool, parent.id).await;
    assert_eq!(counts.0, counts.1);
    assert_eq!(counts.0, counts.2);
    assert!(counts.0 > 2);
    assert_eq!(counts.3, 2);
    let original_counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM m1_job WHERE intent_key=$3),
                (SELECT count(*) FROM theme_history_work WHERE parent_id=$1 AND work_key=$2),
                (SELECT count(*) FROM theme_history_child_result WHERE parent_id=$1 AND work_key=$2),
                (SELECT count(*) FROM m1_attempt WHERE job_id=$4)",
    ).bind(parent.id).bind(&work.work_key).bind(work.child.intent_key()).bind(child.id).fetch_one(&pool).await.unwrap();
    assert_eq!(original_counts, (1, 1, 1, 1));
    let sealed = recovered.episode_step(child.id).await.unwrap();
    let first_day = recovered.history_day(parent.id, 0).await.unwrap();
    assert_eq!(first_day.episode.receipt.child_id, child.id);
    assert_eq!(first_day.episode.receipt.result_hash, sealed.content_hash);
    recovered
        .history_day(parent.id, 1)
        .await
        .unwrap()
        .validate()
        .unwrap();
    let unsealed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM theme_history_work w JOIN theme_history_child c USING(parent_id,work_key)
         JOIN m1_job j ON j.id=c.child_id JOIN theme_history_child_result r USING(parent_id,work_key,child_id)
         WHERE w.parent_id=$1 AND (j.state<>'succeeded' OR CASE w.kind
            WHEN 'theme_episodes' THEN NOT EXISTS(SELECT 1 FROM episode_run WHERE id=j.id AND sealed AND content_hash=r.result_hash)
            WHEN 'theme_states' THEN NOT EXISTS(SELECT 1 FROM theme_state_run WHERE id=j.id AND sealed AND content_hash=r.result_hash)
            ELSE NOT EXISTS(SELECT 1 FROM theme_outcome_run WHERE id=j.id AND sealed AND content_hash=r.result_hash) END)",
    ).bind(parent.id).fetch_one(&pool).await.unwrap();
    assert_eq!(unsealed, 0);
    let lost_attempt: (String, String) = sqlx::query_as(
        "SELECT outcome,error_code FROM m1_attempt WHERE job_id=$1 AND generation=$2",
    )
    .bind(parent.id)
    .bind(old.job.generation)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        lost_attempt,
        ("lease_expired".into(), "lease_expired".into())
    );
}

#[sqlx::test]
async fn failed_or_cancelled_dependency_wakes_parent_without_registering_more_children(
    pool: PgPool,
) {
    let (store, state, request) = super::history_sources::fixture(&pool).await;
    let mut request = configure(request);
    request.retry.max_attempts = 1;
    let original = store
        .episode_step(state.sources[0].episode_run_id)
        .await
        .unwrap();
    for cancel in [true, false] {
        request.intent_key = format!("synthetic-history-terminal-child-{cancel}");
        let parent = store.create_history_job(&request).await.unwrap();
        once(&store, parent.id).await;
        let waiting = store.history_progress(parent.id).await.unwrap();
        assert_eq!(waiting.job.state, "waiting");
        let child = waiting.waiting_child_id.unwrap();
        let before = inventory(&pool, parent.id).await;
        assert_eq!(before, (1, 1, 0, 0));
        if cancel {
            assert_eq!(store.cancel_m1(child).await.unwrap().state, "cancelled");
        } else {
            let lease = claim_released(&store, child).await;
            assert_eq!(
                store
                    .end_m1(&lease, Some(("synthetic_dependency_error", false)))
                    .await
                    .unwrap()
                    .state,
                "failed"
            );
        }
        once(&store, parent.id).await;
        let failed = store.history_progress(parent.id).await.unwrap();
        assert_eq!(failed.job.state, "failed");
        assert_eq!(
            failed.job.last_error.as_deref(),
            Some("history_dependency_failed")
        );
        assert_eq!(failed.job.attempt_count, 1);
        assert!(failed.job.generation > waiting.job.generation);
        assert_eq!(failed.cursor, waiting.cursor);
        assert_eq!(failed.job.checkpoint, 0);
        assert_eq!(inventory(&pool, parent.id).await, before);
        assert!(
            !sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM episode_run WHERE id=$1 AND sealed)"
            )
            .bind(child)
            .fetch_one(&pool)
            .await
            .unwrap()
        );
        let terminal: (String, String) = sqlx::query_as(
            "SELECT outcome,error_code FROM m1_attempt WHERE job_id=$1 AND generation=$2",
        )
        .bind(parent.id)
        .bind(failed.job.generation)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            terminal,
            ("failed".into(), "history_dependency_failed".into())
        );
        once(&store, parent.id).await;
        assert_eq!(inventory(&pool, parent.id).await, before);
        assert_eq!(
            store
                .episode_step(state.sources[0].episode_run_id)
                .await
                .unwrap()
                .content_hash,
            original.content_hash
        );
        for source in &request.sources {
            assert!(
                store
                    .theme_run(source.evidence_run_id)
                    .await
                    .unwrap()
                    .sealed
            );
        }
    }
}

#[sqlx::test]
async fn waiting_deadline_expiry_cancels_only_owned_children_and_preserves_explicit_sources(
    pool: PgPool,
) {
    let (store, state, request) = super::history_sources::fixture(&pool).await;
    let mut request = configure(request);
    let evidence = store
        .theme_run(request.sources[0].evidence_run_id)
        .await
        .unwrap();
    let predecessor = store
        .episode_step(state.sources[0].episode_run_id)
        .await
        .unwrap();
    let observation = &predecessor
        .snapshots
        .iter()
        .find(|snapshot| snapshot.observation.members == ["000001.SZ"])
        .unwrap()
        .observation;
    let member_request: MemberRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-deadline-external-member", "evidence_run_id":evidence.id,
        "theme_id":observation.theme_id().unwrap(), "freeze_report_id":evidence.report_id,
        "evaluation_report_id":evidence.report_id, "evaluation_context":evidence.context,
        "rules":dx::domain::member_rules::MemberRules::baseline(),
        "numeric_environment":env!("DX_NUMERIC_ENV"),
    }))
    .unwrap();
    let member = store.create_member_job(&member_request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, member.id).await;
    let original_member = store.member_run(member.id).await.unwrap();
    request.sources.remove(0);
    request.prior_member_run_ids = vec![member.id];
    request.previous_episode_run_id = Some(state.sources[0].episode_run_id);
    request.validate().unwrap();
    let source = store
        .theme_run(request.sources[0].evidence_run_id)
        .await
        .unwrap();
    let mut external = store
        .episode_request(state.sources[0].episode_run_id)
        .await
        .unwrap();
    external.intent_key = "synthetic-unrelated-queued-episode".into();
    let unrelated = store.create_episode_job(&external).await.unwrap();
    let parent = store.create_history_job(&request).await.unwrap();
    let frozen = store.history_input(parent.id).await.unwrap();
    assert_eq!(frozen.prior_members[0].run_id, member.id);
    assert_eq!(
        frozen.previous.as_ref().unwrap().run_id,
        state.sources[0].episode_run_id
    );
    once(&store, parent.id).await;
    let waiting = store.history_progress(parent.id).await.unwrap();
    assert_eq!(waiting.job.state, "waiting");
    let child = waiting.waiting_child_id.unwrap();
    assert_eq!(store.m1_job(child).await.unwrap().state, "queued");
    // Production cannot edit its total deadline. The one rejected write proves
    // that invariant before controlling the clock in this dedicated synthetic DB.
    let immutable = sqlx::query(
        "UPDATE m1_job SET deadline_at=clock_timestamp()-interval '1 second' WHERE id=$1",
    )
    .bind(parent.id)
    .execute(&pool)
    .await
    .unwrap_err();
    assert_eq!(
        immutable.as_database_error().unwrap().code().as_deref(),
        Some("55000")
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE m1_job DISABLE TRIGGER m1_job_guard")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET deadline_at=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(parent.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE m1_job ENABLE TRIGGER m1_job_guard")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(store.claim_m1(Some(parent.id)).await.unwrap().is_none());
    let failed = store.history_progress(parent.id).await.unwrap();
    assert_eq!(failed.job.state, "failed");
    assert_eq!(failed.job.last_error.as_deref(), Some("deadline_exceeded"));
    assert_eq!(failed.cursor, waiting.cursor);
    assert_eq!(failed.job.checkpoint, 0);
    let cancelled = store.m1_job(child).await.unwrap();
    assert_eq!(cancelled.state, "cancelled");
    assert_eq!(cancelled.last_error.as_deref(), Some("deadline_exceeded"));
    assert_eq!(inventory(&pool, parent.id).await, (1, 1, 0, 0));
    assert_eq!(store.m1_job(unrelated.id).await.unwrap().state, "queued");
    assert_eq!(
        store.theme_run(source.id).await.unwrap().content_hash,
        source.content_hash
    );
    let retained_member = store.member_run(member.id).await.unwrap();
    assert!(retained_member.sealed);
    assert_eq!(retained_member.content_hash, original_member.content_hash);
    assert_eq!(
        store
            .episode_step(state.sources[0].episode_run_id)
            .await
            .unwrap()
            .content_hash,
        predecessor.content_hash
    );
    for id in [source.id, member.id, state.sources[0].episode_run_id] {
        assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
    }
    assert_eq!(
        store
            .history_input(parent.id)
            .await
            .unwrap()
            .content_hash(&request)
            .unwrap(),
        frozen.content_hash(&request).unwrap()
    );
}
