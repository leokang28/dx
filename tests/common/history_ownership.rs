//! Synthetic sources, real frozen children and PostgreSQL uniqueness/lock races.
//! Commit barriers observe pg_blocking_pids; no sleep guesses a transaction order.
use super::*;
use dx::{
    application::{
        error::AppError,
        history_runs::{HistoryDayPlan, HistoryMutation, HistoryRepository},
    },
    domain::{
        history_request::HistoryRunRequest,
        history_state_plan::{HistoryStateCoordinate, plan_state_prefix, state_targets},
        history_work::{
            HistoryChildReceipt, HistoryChildRequest, HistoryCursor, HistoryPhase, HistoryWork,
        },
        m1_job::M1Job,
    },
};
use sqlx::{Postgres, Transaction};
use std::time::Duration;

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

fn rejected_storage(error: AppError) {
    match error {
        AppError::Storage { code, .. } => assert_eq!(code, "23514"),
        other => panic!("expected ownership SQL constraint, got {other:?}"),
    }
}

async fn request_hash(pool: &PgPool, id: Uuid) -> String {
    sqlx::query_scalar("SELECT request_hash FROM m1_job WHERE id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn rejected_sql(error: sqlx::Error, message: &str) {
    let database = error.as_database_error().unwrap();
    assert_eq!(database.code().as_deref(), Some("23514"));
    assert!(database.message().contains(message), "{database}");
}

async fn reservation(pool: &PgPool, intent: &str) -> Option<Uuid> {
    sqlx::query_scalar("SELECT history_parent_id FROM m1_intent_reservation WHERE intent_key=$1")
        .bind(intent)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn wait_for_blocker(pool: &PgPool, blocker: i32) {
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() \
                 AND wait_event_type='Lock' AND $1=ANY(pg_blocking_pids(pid)))",
            )
            .bind(blocker)
            .fetch_one(pool)
            .await
            .unwrap();
            if blocked {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("competing INSERT must reach the real reservation lock barrier");
}

async fn clone_ordinary(
    tx: &mut Transaction<'_, Postgres>,
    template: Uuid,
    id: Uuid,
    intent: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) SELECT $2,kind,$3,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at FROM m1_job WHERE id=$1")
        .bind(template).bind(id).bind(intent).execute(&mut **tx).await?;
    sqlx::query("INSERT INTO episode_intent(job_id,source_run_id,previous_run_id,business_hash,payload,frozen_input,input_hash) SELECT $2,source_run_id,previous_run_id,business_hash,jsonb_set(payload,'{intent_key}',to_jsonb($3::text)),frozen_input,input_hash FROM episode_intent WHERE job_id=$1")
        .bind(template).bind(id).bind(intent).execute(&mut **tx).await?;
    Ok(())
}

async fn insert_work(
    tx: &mut Transaction<'_, Postgres>,
    parent: Uuid,
    work: &HistoryWork,
    request_hash: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO theme_history_work(parent_id,work_key,day_index,kind,episode_id,trigger_day,child_intent_key,request_hash,content,content_hash) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
        .bind(parent).bind(&work.work_key).bind(work.day_index as i32).bind(work.child.kind())
        .bind(work.episode_id()).bind(work.trigger_day().map(|day| day as i32)).bind(work.child.intent_key())
        .bind(request_hash).bind(serde_json::to_value(work).unwrap()).bind(&work.content_hash)
        .execute(&mut **tx).await?;
    Ok(())
}

async fn stage_plan(tx: &mut Transaction<'_, Postgres>, f: &Fixture) {
    // The same bounded Plan mutation as commit_history, held open solely to put
    // a second real transaction behind its uniqueness barrier. All production
    // guards, owner/generation receipts and deferred checks remain enabled.
    sqlx::query("SELECT id FROM m1_job WHERE id=$1 FOR UPDATE")
        .bind(f.owner.job.id)
        .execute(&mut **tx)
        .await
        .unwrap();
    insert_work(tx, f.owner.job.id, &f.work, &f.history_hash)
        .await
        .unwrap();
    let mutation = HistoryMutation::Plan {
        works: vec![f.work.clone()],
    };
    sqlx::query("INSERT INTO theme_history_micro_receipt(parent_id,sequence,generation,owner_token,before_cursor,after_cursor,action_hash) VALUES($1,1,$2,$3,$4,$5,$6)")
        .bind(f.owner.job.id).bind(f.owner.job.generation).bind(f.owner.owner_token)
        .bind(serde_json::to_value(HistoryCursor::initial()).unwrap()).bind(serde_json::to_value(planned()).unwrap())
        .bind(content_hash(&mutation).unwrap()).execute(&mut **tx).await.unwrap();
    sqlx::query("UPDATE theme_history_progress SET micro_steps=1,phase='states' WHERE job_id=$1")
        .bind(f.owner.job.id)
        .execute(&mut **tx)
        .await
        .unwrap();
}

#[sqlx::test]
async fn history_ownership_rejects_existing_equal_hash_and_preserves_external_task(pool: PgPool) {
    let f = fixture(&pool).await;
    let external = create_child(&f).await;
    assert_eq!(external.kind, f.work.child.kind());
    assert_eq!(request_hash(&pool, external.id).await, f.history_hash);
    assert_eq!(reservation(&pool, f.work.child.intent_key()).await, None);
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
    rejected_storage(error);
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
    assert_eq!(reservation(&pool, f.work.child.intent_key()).await, None);
}

#[sqlx::test]
async fn history_ownership_ordinary_transaction_wins_without_parent_lock_deadlock(pool: PgPool) {
    let f = fixture(&pool).await;
    let external = Uuid::new_v4();
    let mut ordinary = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL statement_timeout='10s'")
        .execute(&mut *ordinary)
        .await
        .unwrap();
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *ordinary)
        .await
        .unwrap();
    clone_ordinary(
        &mut ordinary,
        f.ordinary_template,
        external,
        f.work.child.intent_key(),
    )
    .await
    .unwrap();
    let competitor = {
        let store = f.store.clone();
        let owner = f.owner.clone();
        let work = f.work.clone();
        tokio::spawn(async move {
            store
                .commit_history(
                    &owner,
                    &HistoryCursor::initial(),
                    &planned(),
                    &HistoryMutation::Plan { works: vec![work] },
                )
                .await
        })
    };
    wait_for_blocker(&pool, blocker).await;
    ordinary.commit().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), competitor)
        .await
        .expect("no reservation/parent lock cycle")
        .unwrap();
    rejected_storage(result.unwrap_err());
    assert_eq!(reservation(&pool, f.work.child.intent_key()).await, None);
    assert_eq!(
        f.store
            .history_progress(f.owner.job.id)
            .await
            .unwrap()
            .registered_work,
        0
    );
    // The committed ordinary payload still resolves through its real creator.
    let request = f.store.episode_request(external).await.unwrap();
    assert_eq!(
        f.store.create_episode_job(&request).await.unwrap().id,
        external
    );
    f.store.cancel_m1(f.owner.job.id).await.unwrap();
    assert_eq!(f.store.m1_job(external).await.unwrap().state, "queued");
}

#[sqlx::test]
async fn history_ownership_history_transaction_wins_then_creates_and_cancels_owned_child(
    pool: PgPool,
) {
    let f = fixture(&pool).await;
    let mut history = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL statement_timeout='10s'")
        .execute(&mut *history)
        .await
        .unwrap();
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *history)
        .await
        .unwrap();
    stage_plan(&mut history, &f).await;
    let external = Uuid::new_v4();
    let competitor = {
        let pool = pool.clone();
        let template = f.ordinary_template;
        let intent = f.work.child.intent_key().to_owned();
        tokio::spawn(async move {
            let mut tx = pool.begin().await.unwrap();
            sqlx::query("SET LOCAL statement_timeout='10s'")
                .execute(&mut *tx)
                .await
                .unwrap();
            let result = clone_ordinary(&mut tx, template, external, &intent).await;
            match result {
                Ok(()) => tx.commit().await,
                Err(error) => {
                    tx.rollback().await.unwrap();
                    Err(error)
                }
            }
        })
    };
    wait_for_blocker(&pool, blocker).await;
    history.commit().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), competitor)
        .await
        .expect("history reservation releases before child parent lock")
        .unwrap();
    rejected_sql(result.unwrap_err(), "frozen request differs");
    assert!(matches!(
        f.store.m1_job(external).await,
        Err(AppError::NotFound)
    ));
    assert_eq!(
        reservation(&pool, f.work.child.intent_key()).await,
        Some(f.owner.job.id)
    );
    assert_eq!(
        f.store.history_cursor(f.owner.job.id).await.unwrap(),
        planned()
    );
    let child = create_child(&f).await;
    assert_eq!(create_child(&f).await.id, child.id);
    for statement in [
        "UPDATE m1_intent_reservation SET history_parent_id=NULL WHERE intent_key=$1",
        "DELETE FROM m1_intent_reservation WHERE intent_key=$1",
        "UPDATE theme_history_work SET content=content WHERE child_intent_key=$1",
        "DELETE FROM theme_history_work WHERE child_intent_key=$1",
        "UPDATE m1_job SET request_hash=repeat('a',64) WHERE intent_key=$1",
    ] {
        let error = sqlx::query(statement)
            .bind(f.work.child.intent_key())
            .execute(&pool)
            .await
            .unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("55000"),
            "{statement}"
        );
    }
    // Ownership begins at reservation, before a separate child-id acknowledgement.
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
    let child = create_child(&f).await;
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
    let wrong_origin = output
        .snapshots
        .iter()
        .find(|snapshot| snapshot.observation.origin != origin)
        .expect("fixture retains different actual candidate origins")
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
    let mut template_request = state_plan.request.clone();
    template_request.intent_key = format!("origin-state-template:{}", f.owner.job.id);
    let template = f.store.create_state_job(&template_request).await.unwrap();
    let invalid = HistoryWork::new(
        f.owner.job.id,
        0,
        HistoryChildRequest::State {
            plan: Box::new(state_plan.clone()),
            target: target.clone(),
            origin: wrong_origin,
        },
    )
    .unwrap();
    // Bypass application checks to prove the SQL association itself. Every other
    // coordinate/hash/request/source is a valid real fixture product.
    let mut tx = pool.begin().await.unwrap();
    let template_hash = request_hash(&pool, template.id).await;
    let error = insert_work(&mut tx, f.owner.job.id, &invalid, &template_hash)
        .await
        .unwrap_err();
    rejected_sql(error, "complete day plan");
    tx.rollback().await.unwrap();
    let reserved: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM m1_intent_reservation WHERE intent_key=$1)",
    )
    .bind(invalid.child.intent_key())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        !reserved,
        "rejected work cannot leave an orphan reservation"
    );
    assert_eq!(
        f.store.history_cursor(f.owner.job.id).await.unwrap(),
        cursor
    );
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
