//! Synthetic lifecycle evidence in disposable PostgreSQL databases, never production clocks.
use super::*;
use chrono::{DateTime, Utc};
use dx::{
    application::{
        error::AppError,
        history_runs::{HistoryDayPlan, HistoryMutation, HistoryRepository},
    },
    domain::{
        history_request::HistoryRunRequest,
        history_state_plan::state_targets,
        history_work::{
            HistoryChildReceipt, HistoryChildRequest, HistoryCursor, HistoryPhase, HistoryWork,
        },
        m1_job::M1Job,
    },
};
use sqlx::Row;

fn domain_error(error: AppError, code: &str, field: &str) {
    match error {
        AppError::Domain(error) => {
            assert_eq!(error.code, code);
            assert_eq!(error.field, field);
        }
        other => panic!("expected {code}/{field}, got {other:?}"),
    }
}

async fn claim_scope(store: &PgStore, scope: Uuid) -> M1Lease {
    // An exiting heartbeat can briefly hold the row. This is bounded claim polling,
    // not rerunning a failed test or resetting an execution deadline.
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let Some(lease) = store.claim_m1(Some(scope)).await.unwrap() {
                return lease;
            }
            let job = store.m1_job(scope).await.unwrap();
            assert!(
                !["succeeded", "failed", "cancelled"].contains(&job.state.as_str()),
                "scope terminated: {job:?}"
            );
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("owned task becomes claimable within the bounded poll")
}

async fn episode_work(
    store: &PgStore,
    state: &StateRunRequest,
    history: &HistoryRunRequest,
    parent: Uuid,
) -> HistoryWork {
    let mut request = store
        .episode_request(state.sources[0].episode_run_id)
        .await
        .unwrap();
    request.intent_key = format!("history:{parent}:episode:0");
    request.retry = history.retry.clone();
    let frozen = store.history_input(parent).await.unwrap();
    let work = HistoryWork::new(
        parent,
        0,
        HistoryChildRequest::Episode {
            request: Box::new(request),
            relation_hashes: frozen.days[0].relation_hashes.clone(),
        },
    )
    .unwrap();
    work.validate(history, parent).unwrap();
    work
}

async fn create_child(store: &PgStore, work: &HistoryWork) -> Result<M1Job, AppError> {
    let HistoryChildRequest::Episode {
        request,
        relation_hashes,
    } = &work.child
    else {
        panic!("episode fixture expected")
    };
    store
        .create_history_episode_job(request, relation_hashes)
        .await
}

fn planned_cursor() -> HistoryCursor {
    HistoryCursor {
        phase: HistoryPhase::States,
        micro_steps: 1,
        ..HistoryCursor::initial()
    }
}

#[derive(Debug, sqlx::FromRow)]
struct LifecycleClock {
    state: String,
    owner_token: Option<Uuid>,
    lease_until: Option<DateTime<Utc>>,
    last_progress_at: DateTime<Utc>,
    deadline_at: DateTime<Utc>,
    active_started_at: DateTime<Utc>,
    micro_steps: i64,
    generation: i64,
    attempt_count: i32,
}

async fn clock(pool: &PgPool, parent: Uuid) -> LifecycleClock {
    sqlx::query_as("SELECT j.state,j.owner_token,j.lease_until,j.last_progress_at,j.deadline_at,j.generation,j.attempt_count,p.active_started_at,p.micro_steps FROM m1_job j JOIN theme_history_progress p ON p.job_id=j.id WHERE j.id=$1")
        .bind(parent).fetch_one(pool).await.unwrap()
}

#[sqlx::test]
async fn history_registration_preserves_first_freeze_complete_sources_and_immutable_intent(
    pool: PgPool,
) {
    let (store, _, request) = super::history_sources::fixture(&pool).await;
    let before: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let (first, concurrent) = tokio::join!(
        store.create_history_job(&request),
        store.create_history_job(&request)
    );
    let first = first.unwrap();
    assert_eq!(first.id, concurrent.unwrap().id);
    assert_eq!(first.checkpoint, 0);
    assert_eq!(first.total_units, request.sources.len());
    let frozen = store.history_input(first.id).await.unwrap();
    let after: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(frozen.frozen_at >= before && frozen.frozen_at <= after);
    let frozen_hash = frozen.content_hash(&request).unwrap();
    assert_eq!(
        serde_json::to_value(store.history_request(first.id).await.unwrap()).unwrap(),
        serde_json::to_value(&request).unwrap()
    );
    let rows = sqlx::query("SELECT ordinal,content,content_hash FROM theme_history_source WHERE job_id=$1 ORDER BY ordinal")
        .bind(first.id).fetch_all(&pool).await.unwrap();
    assert_eq!(rows.len(), request.sources.len());
    for (index, (row, day)) in rows.iter().zip(&frozen.days).enumerate() {
        assert_eq!(row.try_get::<i32, _>("ordinal").unwrap(), index as i32);
        assert_eq!(
            row.try_get::<serde_json::Value, _>("content").unwrap(),
            serde_json::to_value(day).unwrap()
        );
        assert_eq!(
            row.try_get::<String, _>("content_hash").unwrap(),
            content_hash(day).unwrap()
        );
        let observed: i64 =
            sqlx::query_scalar("SELECT count(*) FROM theme_observation WHERE run_id=$1")
                .bind(day.evidence_run_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(day.observations, observed as usize);
        assert!(day.projected_observations > 0);
    }
    let progress = store.history_progress(first.id).await.unwrap();
    assert_eq!(progress.cursor, HistoryCursor::initial());
    assert_eq!(progress.registered_work, 0);
    assert_eq!(progress.completed_work, 0);
    for statement in [
        "UPDATE theme_history_intent SET input_hash=input_hash WHERE job_id=$1",
        "DELETE FROM theme_history_intent WHERE job_id=$1",
        "UPDATE theme_history_source SET content=content WHERE job_id=$1",
        "DELETE FROM theme_history_source WHERE job_id=$1",
    ] {
        let error = sqlx::query(statement)
            .bind(first.id)
            .execute(&pool)
            .await
            .unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("55000"),
            "{statement}"
        );
    }
    // Only synthetic raw fixture tables are removed. Sealed products and input
    // receipts remain; a registered retry must retain the first freeze verbatim.
    sqlx::raw_sql("DROP TABLE stock_daily; DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store.create_history_job(&request).await.unwrap().id,
        first.id
    );
    let repeated = store.history_input(first.id).await.unwrap();
    assert_eq!(repeated.frozen_at, frozen.frozen_at);
    assert_eq!(repeated.content_hash(&request).unwrap(), frozen_hash);
    assert_eq!(
        serde_json::to_value(&repeated).unwrap(),
        serde_json::to_value(&frozen).unwrap()
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM m1_job WHERE intent_key=$1")
        .bind(&request.intent_key)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);

    for omit_progress in [false, true] {
        let clone_id = Uuid::new_v4();
        let key = format!("history-incomplete-{omit_progress}");
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) SELECT $2,kind,$3,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at FROM m1_job WHERE id=$1")
            .bind(first.id).bind(clone_id).bind(&key).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO theme_history_intent(job_id,business_hash,payload,frozen_input,input_hash) SELECT $2,business_hash,jsonb_set(payload,'{intent_key}',to_jsonb($3::text)),frozen_input,input_hash FROM theme_history_intent WHERE job_id=$1")
            .bind(first.id).bind(clone_id).bind(&key).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO theme_history_source(job_id,ordinal,evidence_run_id,report_id,as_of,content,content_hash) SELECT $2,ordinal,evidence_run_id,report_id,as_of,content,content_hash FROM theme_history_source WHERE job_id=$1 AND ($3 OR ordinal>0)")
            .bind(first.id).bind(clone_id).bind(omit_progress).execute(&mut *tx).await.unwrap();
        if !omit_progress {
            sqlx::query("INSERT INTO theme_history_progress(job_id) VALUES($1)")
                .bind(clone_id)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        let error = tx.commit().await.unwrap_err();
        let database = error.as_database_error().unwrap();
        assert_eq!(database.code().as_deref(), Some("23514"));
        assert!(
            database.message().contains(if omit_progress {
                "no frozen intent or progress"
            } else {
                "complete source inventory"
            }),
            "{database}"
        );
        assert!(matches!(
            store.m1_job(clone_id).await,
            Err(AppError::NotFound)
        ));
    }
}

#[sqlx::test]
async fn history_micro_steps_are_fenced_and_cancel_finds_children_before_acknowledgement(
    pool: PgPool,
) {
    let (store, state, mut request) = super::history_sources::fixture(&pool).await;
    request.retry.lease_seconds = 300;
    let parent = store.create_history_job(&request).await.unwrap();
    let old = claim_scope(&store, parent.id).await;
    let work = episode_work(&store, &state, &request, parent.id).await;
    let before = HistoryCursor::initial();
    let after = planned_cursor();
    let mutation = HistoryMutation::Plan {
        works: vec![work.clone()],
    };
    let committed = store
        .commit_history(&old, &before, &after, &mutation)
        .await
        .unwrap();
    assert_eq!(committed.checkpoint, 0);
    assert_eq!(committed.total_units, request.sources.len());
    assert_eq!(store.history_cursor(parent.id).await.unwrap(), after);
    let pending = store
        .history_pending_work(parent.id, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.work.content_hash, work.content_hash);
    for invalid_day in [usize::MAX, 1usize << 32] {
        domain_error(
            store
                .history_pending_work(parent.id, invalid_day)
                .await
                .unwrap_err(),
            "context_conflict",
            "history_day_index",
        );
    }
    domain_error(
        store
            .commit_history(&old, &before, &after, &mutation)
            .await
            .unwrap_err(),
        "context_conflict",
        "history_cursor_changed",
    );
    let receipts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM theme_history_micro_receipt WHERE parent_id=$1")
            .bind(parent.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(receipts, 1);
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(parent.id)
        .execute(&pool)
        .await
        .unwrap();
    let current = claim_scope(&store, parent.id).await;
    assert_eq!(current.job.id, parent.id);
    assert!(current.job.generation > old.job.generation);
    domain_error(
        store
            .commit_history(&old, &before, &after, &mutation)
            .await
            .unwrap_err(),
        "ownership_lost",
        "lease",
    );
    let child = create_child(&store, &work).await.unwrap();
    assert_eq!(create_child(&store, &work).await.unwrap().id, child.id);
    assert!(
        store
            .history_work(parent.id, &work.work_key)
            .await
            .unwrap()
            .child_id
            .is_none()
    );
    let child_owner = claim_scope(&store, child.id).await;
    let cancelled = store.cancel_m1(parent.id).await.unwrap();
    assert_eq!(cancelled.state, "cancelled");
    let child_cancelled = store.m1_job(child.id).await.unwrap();
    assert_eq!(child_cancelled.state, "cancelled");
    assert_eq!(
        child_cancelled.last_error.as_deref(),
        Some("history_cancelled")
    );
    let outcome: (Option<String>, Option<String>) = sqlx::query_as(
        "SELECT outcome,error_code FROM m1_attempt WHERE job_id=$1 AND generation=$2",
    )
    .bind(child.id)
    .bind(child_owner.job.generation)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        outcome,
        (Some("cancelled".into()), Some("history_cancelled".into()))
    );
    domain_error(
        store.heartbeat_m1(&child_owner).await.unwrap_err(),
        "ownership_lost",
        "lease",
    );
    let mut registered = after.clone();
    registered.micro_steps += 1;
    domain_error(
        store
            .commit_history(
                &current,
                &after,
                &registered,
                &HistoryMutation::Register {
                    work_key: work.work_key.clone(),
                    child_id: child.id,
                },
            )
            .await
            .unwrap_err(),
        "ownership_lost",
        "lease",
    );
    assert!(store.claim_m1(Some(parent.id)).await.unwrap().is_none());
    let published: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM episode_run WHERE id=$1 AND sealed)")
            .bind(child.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!published);
    assert_eq!(store.history_cursor(parent.id).await.unwrap(), after);

    // Cancel a distinct parent after planning but before the actual child INSERT.
    request.intent_key = "history-cancel-before-child-insert".into();
    let other = store.create_history_job(&request).await.unwrap();
    let other_owner = claim_scope(&store, other.id).await;
    let never_created = episode_work(&store, &state, &request, other.id).await;
    store
        .commit_history(
            &other_owner,
            &before,
            &after,
            &HistoryMutation::Plan {
                works: vec![never_created.clone()],
            },
        )
        .await
        .unwrap();
    store.cancel_m1(other.id).await.unwrap();
    match create_child(&store, &never_created).await.unwrap_err() {
        AppError::Storage { code, retryable } => {
            assert_eq!(code, "23514");
            assert!(!retryable);
        }
        other => panic!("expected parent-owner SQL rejection, got {other:?}"),
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM m1_job WHERE intent_key=$1")
        .bind(never_created.child.intent_key())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test]
async fn history_wait_releases_capacity_and_resumes_without_spending_a_retry_or_faking_progress(
    pool: PgPool,
) {
    let (store, state, mut request) = super::history_sources::fixture(&pool).await;
    request.retry.lease_seconds = 300;
    request.retry.max_attempts = 1; // Waiting must remain valid on the final execution attempt.
    let parent = store.create_history_job(&request).await.unwrap();
    let mut owner = claim_scope(&store, parent.id).await;
    let work = episode_work(&store, &state, &request, parent.id).await;
    let first = HistoryCursor::initial();
    let planned = planned_cursor();
    owner.job = store
        .commit_history(
            &owner,
            &first,
            &planned,
            &HistoryMutation::Plan {
                works: vec![work.clone()],
            },
        )
        .await
        .unwrap();
    let child = create_child(&store, &work).await.unwrap();
    let mut registered = planned.clone();
    registered.micro_steps += 1;
    owner.job = store
        .commit_history(
            &owner,
            &planned,
            &registered,
            &HistoryMutation::Register {
                work_key: work.work_key.clone(),
                child_id: child.id,
            },
        )
        .await
        .unwrap();
    let mut unrelated_request = store
        .episode_request(state.sources[0].episode_run_id)
        .await
        .unwrap();
    unrelated_request.intent_key = "history-unrelated-queued-episode".into();
    let unrelated = store.create_episode_job(&unrelated_request).await.unwrap();
    let before = clock(&pool, parent.id).await;
    let waiting = store
        .wait_history(&owner, &registered, child.id)
        .await
        .unwrap();
    assert_eq!(waiting.state, "waiting");
    let released = clock(&pool, parent.id).await;
    assert!(released.owner_token.is_none() && released.lease_until.is_none());
    assert_eq!(released.micro_steps, before.micro_steps);
    assert_eq!(released.last_progress_at, before.last_progress_at);
    assert_eq!(released.deadline_at, before.deadline_at);
    assert_eq!(released.active_started_at, before.active_started_at);
    assert_eq!(released.attempt_count, before.attempt_count);
    assert_eq!(released.generation, before.generation);
    assert_eq!(store.history_cursor(parent.id).await.unwrap(), registered);
    let wait_outcome: Option<String> =
        sqlx::query_scalar("SELECT outcome FROM m1_attempt WHERE job_id=$1 AND generation=$2")
            .bind(parent.id)
            .bind(owner.job.generation)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(wait_outcome.as_deref(), Some("waiting"));

    // Synthetic elapsed waiting, only in this disposable test DB: change evidence
    // clocks, not budgets, states, generation, receipts or global deadline.
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql("ALTER TABLE m1_job DISABLE TRIGGER m1_job_guard; ALTER TABLE theme_history_progress DISABLE TRIGGER theme_history_progress_guard").execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE m1_job SET last_progress_at=clock_timestamp()-$2::int*interval '1 second' WHERE id=$1")
        .bind(parent.id).bind(request.retry.progress_timeout_seconds as i32 + 1).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE theme_history_progress SET active_started_at=(SELECT last_progress_at FROM m1_job WHERE id=$1) WHERE job_id=$1")
        .bind(parent.id).execute(&mut *tx).await.unwrap();
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE m1_job ENABLE TRIGGER m1_job_guard; ALTER TABLE theme_history_progress ENABLE TRIGGER theme_history_progress_guard").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let aged = clock(&pool, parent.id).await;
    assert_eq!(aged.state, "waiting");
    assert_eq!(aged.deadline_at, before.deadline_at);
    let child_owner = claim_scope(&store, parent.id).await;
    assert_eq!(child_owner.job.id, child.id);
    assert_eq!(store.m1_job(unrelated.id).await.unwrap().state, "queued");
    assert_eq!(store.m1_job(parent.id).await.unwrap().state, "waiting");
    let (_sender, stop) = watch::channel(false);
    let done = run_m1_owned(&store, &FrozenEvidenceOnly, child_owner, stop)
        .await
        .unwrap();
    assert_eq!(done.state, "succeeded");
    let resumed = claim_scope(&store, parent.id).await;
    assert_eq!(resumed.job.id, parent.id);
    assert_eq!(resumed.job.attempt_count, owner.job.attempt_count);
    assert_eq!(resumed.job.generation, owner.job.generation + 1);
    let active = clock(&pool, parent.id).await;
    assert_eq!(active.last_progress_at, aged.last_progress_at);
    assert_eq!(active.micro_steps, aged.micro_steps);
    assert_eq!(active.deadline_at, aged.deadline_at);
    assert!(active.active_started_at > aged.active_started_at);
    assert_eq!(active.owner_token, Some(resumed.owner_token));

    let output = store.episode_step(child.id).await.unwrap();
    let frozen = store.history_input(parent.id).await.unwrap();
    let targets =
        state_targets(&output, frozen.days[0].observations, &request.episode_rules).unwrap();
    let day_plan = HistoryDayPlan::new(0, child.id, output.content_hash.clone(), targets).unwrap();
    let receipt = HistoryChildReceipt {
        child_id: child.id,
        result_hash: output.content_hash,
        snapshot_hash: None,
        plan_hash: None,
    };
    let mut confirmed = registered.clone();
    confirmed.micro_steps += 1;
    let mut wrong = receipt.clone();
    wrong.result_hash = "f".repeat(64);
    domain_error(
        store
            .commit_history(
                &resumed,
                &registered,
                &confirmed,
                &HistoryMutation::Confirm {
                    work_key: work.work_key.clone(),
                    receipt: wrong,
                    day_plan: Some(Box::new(day_plan.clone())),
                },
            )
            .await
            .unwrap_err(),
        "context_conflict",
        "history_episode_confirmation",
    );
    assert_eq!(store.history_cursor(parent.id).await.unwrap(), registered);
    let committed = store
        .commit_history(
            &resumed,
            &registered,
            &confirmed,
            &HistoryMutation::Confirm {
                work_key: work.work_key.clone(),
                receipt: receipt.clone(),
                day_plan: Some(Box::new(day_plan.clone())),
            },
        )
        .await
        .unwrap();
    assert_eq!(committed.checkpoint, 0);
    assert_eq!(committed.total_units, request.sources.len());
    assert_eq!(
        store
            .history_day_plan(parent.id, 0)
            .await
            .unwrap()
            .content_hash,
        day_plan.content_hash
    );
    assert_eq!(
        store
            .history_work(parent.id, &work.work_key)
            .await
            .unwrap()
            .receipt,
        Some(receipt)
    );
    let progress = store.history_progress(parent.id).await.unwrap();
    assert_eq!(progress.cursor, confirmed);
    assert_eq!(progress.completed_work, 1);
    assert_eq!(progress.registered_work, 1);
    assert!(progress.waiting_child_id.is_none());
    let counts: (i64, i64) = sqlx::query_as("SELECT (SELECT count(*) FROM theme_history_micro_receipt WHERE parent_id=$1),(SELECT count(*) FROM m1_committed_unit WHERE job_id=$1)")
        .bind(parent.id).fetch_one(&pool).await.unwrap();
    assert_eq!(counts, (3, 0));
    assert_eq!(store.m1_job(unrelated.id).await.unwrap().state, "queued");
}
