//! Synthetic sources, real frozen children and PostgreSQL uniqueness/lock races.
//! Commit barriers observe pg_blocking_pids; no sleep guesses a transaction order.
use super::*;
use dx::{
    application::history_runs::{HistoryDayPlan, HistoryMutation, HistoryRepository},
    domain::{
        history_request::HistoryRunRequest,
        history_state_plan::{HistoryStateCoordinate, plan_state_prefix, state_targets},
        history_work::{
            HistoryChildReceipt, HistoryChildRequest, HistoryCursor, HistoryPhase, HistoryWork,
        },
        m1_job::M1Job,
    },
};
struct Fixture {
    pool: PgPool,
    store: PgStore,
    request: HistoryRunRequest,
    owner: M1Lease,
    work: HistoryWork,
    history_hash: String,
    ordinary_template: Uuid,
}

async fn fixture(pool: &PgPool) -> Fixture {
    let (store, state, mut request) = super::history_sources::fixture(pool).await;
    request.retry.lease_seconds = 300;
    let parent = store.create_history_job(&request).await.unwrap();
    let owner = claim_released(&store, parent.id).await;
    let frozen = store.history_input(parent.id).await.unwrap();
    let mut child = store
        .episode_request(state.sources[0].episode_run_id)
        .await
        .unwrap();
    child.retry = request.retry.clone();
    // Both templates freeze actual source bodies before any copied SQL INSERT.
    // Their hashes come from the real creators, never invented hash strings.
    child.intent_key = format!("ownership-history-template:{}", parent.id);
    let history_template = store
        .create_history_episode_job(&child, &frozen.days[0].relation_hashes)
        .await
        .unwrap();
    child.intent_key = format!("ownership-ordinary-template:{}", parent.id);
    let ordinary_template = store.create_episode_job(&child).await.unwrap();
    let history_hash = request_hash(pool, history_template.id).await;
    assert_ne!(history_hash, request_hash(pool, ordinary_template.id).await);
    child.intent_key = format!("history:{}:episode:0", parent.id);
    let work = HistoryWork::new(
        parent.id,
        0,
        HistoryChildRequest::Episode {
            request: Box::new(child),
            relation_hashes: frozen.days[0].relation_hashes.clone(),
        },
    )
    .unwrap();
    work.validate(&request, parent.id).unwrap();
    Fixture {
        pool: pool.clone(),
        store,
        request,
        owner,
        work,
        history_hash,
        ordinary_template: ordinary_template.id,
    }
}

fn planned() -> HistoryCursor {
    HistoryCursor {
        phase: HistoryPhase::States,
        micro_steps: 1,
        ..HistoryCursor::initial()
    }
}

async fn create_child(f: &Fixture) -> M1Job {
    let HistoryChildRequest::Episode {
        request,
        relation_hashes,
    } = &f.work.child
    else {
        unreachable!()
    };
    let child = f
        .store
        .create_history_episode_job(request, relation_hashes)
        .await
        .unwrap();
    assert_eq!(request_hash(&f.pool, child.id).await, f.history_hash);
    child
}

async fn request_hash(pool: &PgPool, id: Uuid) -> String {
    sqlx::query_scalar("SELECT request_hash FROM job WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test]
async fn history_ownership_rejects_existing_equal_hash_and_preserves_external_task(pool: PgPool) {
    let f = fixture(&pool).await;
    let external = create_child(&f).await;
    assert_eq!(external.kind, f.work.child.kind());
    assert_eq!(request_hash(&pool, external.id).await, f.history_hash);
    let error = f
        .store
        .commit_history(
            &f.owner,
            &HistoryCursor::initial(),
            &planned(),
            &HistoryMutation::Plan {
                works: vec![f.work.clone()],
            },
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "context_conflict");
    assert_eq!(
        f.store
            .history_progress(f.owner.job.id)
            .await
            .unwrap()
            .registered_work,
        0
    );
    assert_eq!(
        f.store.history_cursor(f.owner.job.id).await.unwrap(),
        HistoryCursor::initial()
    );
    f.store.cancel_m1(f.owner.job.id).await.unwrap();
    assert_eq!(f.store.m1_job(external.id).await.unwrap().state, "queued");
}

#[sqlx::test]
async fn history_ownership_ordinary_transaction_wins_without_parent_lock_deadlock(pool: PgPool) {
    let f = fixture(&pool).await;
    let HistoryChildRequest::Episode { request, .. } = &f.work.child else {
        unreachable!()
    };
    let external = f.store.create_episode_job(request).await.unwrap();
    let result = f
        .store
        .commit_history(
            &f.owner,
            &HistoryCursor::initial(),
            &planned(),
            &HistoryMutation::Plan {
                works: vec![f.work.clone()],
            },
        )
        .await;
    assert_eq!(result.unwrap_err().code(), "context_conflict");
    assert_eq!(
        f.store
            .history_progress(f.owner.job.id)
            .await
            .unwrap()
            .registered_work,
        0
    );
    let request = f.store.episode_request(external.id).await.unwrap();
    assert_eq!(
        f.store.create_episode_job(&request).await.unwrap().id,
        external.id
    );
    f.store.cancel_m1(f.owner.job.id).await.unwrap();
    assert_eq!(f.store.m1_job(external.id).await.unwrap().state, "queued");
}

#[sqlx::test]
async fn history_ownership_history_transaction_wins_then_creates_and_cancels_owned_child(
    pool: PgPool,
) {
    let f = fixture(&pool).await;
    f.store
        .commit_history(
            &f.owner,
            &HistoryCursor::initial(),
            &planned(),
            &HistoryMutation::Plan {
                works: vec![f.work.clone()],
            },
        )
        .await
        .unwrap();
    assert_eq!(
        f.store.history_cursor(f.owner.job.id).await.unwrap(),
        planned()
    );
    let child = f
        .store
        .history_create_child(f.owner.job.id, &f.work.work_key)
        .await
        .unwrap();
    assert_eq!(
        f.store
            .history_create_child(f.owner.job.id, &f.work.work_key)
            .await
            .unwrap()
            .id,
        child.id
    );
    for statement in [
        "UPDATE job_unit_receipt SET content=content WHERE job_id=$1 AND unit_kind='history_work'",
        "DELETE FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_work'",
    ] {
        let error = sqlx::query(statement)
            .bind(f.owner.job.id)
            .execute(&pool)
            .await
            .unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("55000"),
            "{statement}"
        );
    }
    f.store.cancel_m1(f.owner.job.id).await.unwrap();
    assert_eq!(f.store.m1_job(child.id).await.unwrap().state, "cancelled");
    assert_eq!(
        f.store.m1_job(f.ordinary_template).await.unwrap().state,
        "queued"
    );
}

#[sqlx::test]
async fn history_state_origin_must_match_the_confirmed_target_snapshot(pool: PgPool) {
    let mut f = fixture(&pool).await;
    let mut cursor = planned();
    f.owner.job = f
        .store
        .commit_history(
            &f.owner,
            &HistoryCursor::initial(),
            &cursor,
            &HistoryMutation::Plan {
                works: vec![f.work.clone()],
            },
        )
        .await
        .unwrap();
    let child = f
        .store
        .history_create_child(f.owner.job.id, &f.work.work_key)
        .await
        .unwrap();
    let mut next = cursor.clone();
    next.micro_steps += 1;
    f.owner.job = f
        .store
        .commit_history(
            &f.owner,
            &cursor,
            &next,
            &HistoryMutation::Register {
                work_key: f.work.work_key.clone(),
                child_id: child.id,
            },
        )
        .await
        .unwrap();
    cursor = next;
    finish(&f.store, &FrozenEvidenceOnly, child.id).await;
    let output = f.store.episode_step(child.id).await.unwrap();
    let frozen = f.store.history_input(f.owner.job.id).await.unwrap();
    let targets = state_targets(
        &output,
        frozen.days[0].observations,
        &f.request.episode_rules,
    )
    .unwrap();
    let plan = HistoryDayPlan::new(0, child.id, output.content_hash.clone(), targets).unwrap();
    let target = plan.targets.targets[0].clone();
    let origin = output
        .snapshots
        .iter()
        .find(|snapshot| snapshot.snapshot_id == target.snapshot_id)
        .unwrap()
        .observation
        .origin
        .clone();
    let mut next = cursor.clone();
    next.micro_steps += 1;
    f.owner.job = f
        .store
        .commit_history(
            &f.owner,
            &cursor,
            &next,
            &HistoryMutation::Confirm {
                work_key: f.work.work_key.clone(),
                receipt: HistoryChildReceipt {
                    child_id: child.id,
                    result_hash: output.content_hash,
                    snapshot_hash: None,
                    plan_hash: None,
                },
                day_plan: Some(Box::new(plan)),
            },
        )
        .await
        .unwrap();
    cursor = next;
    let state_plan = plan_state_prefix(
        &f.request,
        HistoryStateCoordinate {
            parent_id: f.owner.job.id,
            episode_id: &target.episode_id,
            day_index: 0,
        },
        &[StateSourceRequest {
            episode_run_id: child.id,
            as_of: f.request.sources[0].as_of,
            member_run_id: None,
        }],
        None,
        None,
    )
    .unwrap();
    let valid = HistoryWork::new(
        f.owner.job.id,
        0,
        HistoryChildRequest::State {
            plan: Box::new(state_plan),
            target: target.clone(),
            origin,
        },
    )
    .unwrap();
    let mut next = cursor.clone();
    next.micro_steps += 1;
    next.trigger_count += 1;
    next.after_key = Some(target.episode_id);
    f.store
        .commit_history(
            &f.owner,
            &cursor,
            &next,
            &HistoryMutation::Plan { works: vec![valid] },
        )
        .await
        .unwrap();
}
