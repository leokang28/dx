//! Exercise the actual model port with SQLx-owned source publications and databases.
use super::*;
use dx::{
    application::{
        comparison_b0_preparation::{PreparedComparisonB0, prepare_comparison_b0},
        comparison_linear_preparation::{
            PreparedComparisonCandidates, prepare_comparison_candidates,
        },
        comparison_model::{ComparisonModelInput, freeze_comparison_model},
        comparison_model_persistence::ComparisonModelRepository,
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_statistics_persistence::ComparisonStatisticsRepository,
        comparison_statistics_preparation::prepare_comparison_statistics,
        comparison_statistics_restoration::restore_comparison_training,
        comparison_training::{ComparisonTraining, prepare_comparison_training},
        comparison_tuning_preparation::{PreparedComparisonTuning, prepare_comparison_tuning},
    },
    domain::{m1_job::M1Lease, research_capabilities::ResearchBaseline},
};
use serde_json::Value;
fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
pub(super) enum Prepared {
    B0(Box<PreparedComparisonB0>),
    Linear(
        Box<PreparedComparisonCandidates>,
        Box<PreparedComparisonTuning>,
    ),
}
impl Prepared {
    pub(super) fn input(&self) -> ComparisonModelInput<'_> {
        match self {
            Self::B0(b) => ComparisonModelInput::B0 { prepared: b },
            Self::Linear(c, t) => ComparisonModelInput::Linear {
                candidates: c,
                tuning: t,
            },
        }
    }
}
pub(super) async fn prepare(
    store: &PgStore,
    reg: &ComparisonRegistration,
    b: ResearchBaseline,
) -> Prepared {
    if b == ResearchBaseline::B0 {
        Prepared::B0(Box::new(
            prepare_comparison_b0(store, reg, 0, &|| Ok(()))
                .await
                .unwrap(),
        ))
    } else {
        let c = prepare_comparison_candidates(store, reg, b, 0, &|| Ok(()))
            .await
            .unwrap();
        let t = prepare_comparison_tuning(store, reg, &c, 0, &|| Ok(()))
            .await
            .unwrap();
        Prepared::Linear(Box::new(c), Box::new(t))
    }
}
pub(super) async fn ready(pool: &PgPool) -> (PgStore, ComparisonRegistration, ComparisonTraining) {
    let (store, mut req) = super::comparison_registration::ready(pool).await;
    req.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&req).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    assert!(store.claim_comparison_model(id).await.unwrap().is_none());
    assert_eq!(store.m1_job(id).await.unwrap().attempt_count, 0);
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    let batch = prepare_comparison_statistics(&store, &reg, &train, 0, &|| Ok(()))
        .await
        .unwrap();
    let lease = store
        .claim_comparison_statistics(id)
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_statistics(&lease, &reg, &train, &batch)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
    (store, reg, train)
}
async fn facts(pool: &PgPool, id: Uuid) -> Vec<String> {
    let mut rows = super::comparison_statistics_persistence::contents(pool, id).await;
    rows.extend(
        sqlx::query_scalar::<_, String>(
            "SELECT to_jsonb(m)::text FROM comparison_model m WHERE job_id=$1 ORDER BY ordinal",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .unwrap(),
    );
    rows
}
async fn claim(store: &PgStore, reg: &ComparisonRegistration) -> M1Lease {
    assert!(
        store
            .claim_comparison_statistics(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
    store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap()
}
async fn full_models(
    pool: &PgPool,
    store: &PgStore,
    reg: &ComparisonRegistration,
    train: &ComparisonTraining,
    mut lease: M1Lease,
) {
    let initial = lease.job.checkpoint;
    for b in ResearchBaseline::ALL {
        let prepared = prepare(store, reg, b).await;
        let model = freeze_comparison_model(reg, train, prepared.input(), 0, &|| Ok(())).unwrap();
        assert_eq!(model.unit().ordinal, lease.job.checkpoint);
        let (a, c) = tokio::join!(
            store.commit_comparison_model(&lease, reg, train, &model, 0),
            store.commit_comparison_model(&lease, reg, train, &model, 0)
        );
        let a = a.unwrap();
        assert_eq!(value(&a), value(&c.unwrap()));
        assert_eq!(a.checkpoint, model.unit().ordinal + 1);
        let before = facts(pool, reg.job_id()).await;
        let retry = store
            .commit_comparison_model(&lease, reg, train, &model, 0)
            .await
            .unwrap();
        assert_eq!(retry.checkpoint, a.checkpoint);
        assert_eq!(facts(pool, reg.job_id()).await, before);
        let stored: Value = sqlx::query_scalar(
            "SELECT content FROM comparison_model WHERE job_id=$1 AND ordinal=$2",
        )
        .bind(reg.job_id())
        .bind(model.unit().ordinal as i32)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(stored, value(&model));
        lease.job = a;
    }
    assert_eq!(lease.job.checkpoint, initial + 7);
    assert_ne!(lease.job.state, "succeeded");
    let before = facts(pool, reg.job_id()).await;
    store.end_m1(&lease, None).await.unwrap();
    assert!(
        store
            .claim_comparison_model(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
    store.cancel_m1(reg.job_id()).await.unwrap();
    assert_eq!(facts(pool, reg.job_id()).await, before);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_persistence_all_seven_complete_bodies_concurrent_duplicates(
    pool: PgPool,
) {
    let (store, reg, train) = ready(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let input = super::comparison_registration::restored(&store, &reg).await;
    let original = restore_comparison_training(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let lease = claim(&store, &reg).await;
    full_models(&pool, &store, &reg, &train, lease).await;
    assert_eq!(
        value(
            &restore_comparison_training(&store, &reg, 0, &|| Ok(()))
                .await
                .unwrap()
        ),
        value(&original)
    );
    assert_eq!(
        super::comparison_registration::restored(&store, &reg).await,
        input
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}
async fn reject_receipt(pool: &PgPool) {
    sqlx::raw_sql("CREATE FUNCTION reject_model_receipt() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF EXISTS(SELECT 1 FROM comparison_model WHERE job_id=NEW.job_id AND ordinal=NEW.ordinal) THEN RAISE EXCEPTION 'synthetic model receipt failure' USING ERRCODE='23514'; END IF; RETURN NEW; END; $$; CREATE TRIGGER reject_model_receipt BEFORE INSERT ON m1_committed_unit FOR EACH ROW EXECUTE FUNCTION reject_model_receipt();").execute(pool).await.unwrap();
}
async fn permit_receipt(pool: &PgPool) {
    sqlx::query("DROP TRIGGER reject_model_receipt ON m1_committed_unit")
        .execute(pool)
        .await
        .unwrap();
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_persistence_claim_race_receipt_rollback_and_retry(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    let (a, b) = tokio::join!(
        store.claim_comparison_model(reg.job_id()),
        store.claim_comparison_model(reg.job_id())
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.is_some(), b.is_some());
    let lease = a.or(b).unwrap();
    let prepared = prepare(&store, &reg, ResearchBaseline::B0).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    let before = facts(&pool, reg.job_id()).await;
    reject_receipt(&pool).await;
    assert!(
        store
            .commit_comparison_model(&lease, &reg, &train, &model, 0)
            .await
            .is_err()
    );
    assert_eq!(store.m1_job(reg.job_id()).await.unwrap().checkpoint, 1);
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    permit_receipt(&pool).await;
    assert_eq!(
        store
            .commit_comparison_model(&lease, &reg, &train, &model, 0)
            .await
            .unwrap()
            .checkpoint,
        2
    );
    let before = facts(&pool, reg.job_id()).await;
    store.cancel_m1(reg.job_id()).await.unwrap();
    assert_eq!(
        store
            .commit_comparison_model(&lease, &reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_persistence_takeover_fences_old_owner_and_deadline(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    let old = claim(&store, &reg).await;
    let prepared = prepare(&store, &reg, ResearchBaseline::B0).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .commit_comparison_model(&old, &reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let current = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    assert!(current.job.generation > old.job.generation);
    for before_commit in [true, false] {
        assert_eq!(
            store
                .commit_comparison_model(&old, &reg, &train, &model, 0)
                .await
                .unwrap_err()
                .code(),
            "ownership_lost"
        );
        if before_commit {
            store
                .commit_comparison_model(&current, &reg, &train, &model, 0)
                .await
                .unwrap();
        }
    }
    let generation: i64 =
        sqlx::query_scalar("SELECT generation FROM comparison_model WHERE job_id=$1")
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(generation, current.job.generation);
    let before = facts(&pool, reg.job_id()).await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("ALTER TABLE m1_job DISABLE TRIGGER m1_job_guard")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET deadline_at=clock_timestamp() WHERE id=$1")
        .bind(reg.job_id())
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE m1_job ENABLE TRIGGER m1_job_guard")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        store
            .commit_comparison_model(&current, &reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_persistence_budget_context_and_changed_duplicate_rejected(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    let lease = claim(&store, &reg).await;
    let prepared = prepare(&store, &reg, ResearchBaseline::B0).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    let before = facts(&pool, reg.job_id()).await;
    for reserve in [usize::MAX, reg.request().rules.maximum_frozen_bytes - 1024] {
        assert_eq!(
            store
                .commit_comparison_model(&lease, &reg, &train, &model, reserve)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let mut bad = lease.clone();
    bad.job.checkpoint += 1;
    assert_eq!(
        store
            .commit_comparison_model(&bad, &reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    bad = lease.clone();
    bad.owner_token = Uuid::new_v4();
    assert_eq!(
        store
            .commit_comparison_model(&bad, &reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    // Privileged fault injection retains the old root, exercising exact-body checks.
    sqlx::query("ALTER TABLE comparison_intent DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_intent SET header=jsonb_set(header,'{original,counts,registered}','999'::jsonb) WHERE job_id=$1").bind(reg.job_id()).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .commit_comparison_model(&lease, &reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE comparison_intent SET header=$2 WHERE job_id=$1")
        .bind(reg.job_id())
        .bind(value(reg.header()))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE comparison_intent ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    store
        .commit_comparison_model(&lease, &reg, &train, &model, 0)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE comparison_model DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_model SET content=jsonb_set(content,'{model,prepared,model,random_seed}','999'::jsonb) WHERE job_id=$1").bind(reg.job_id()).execute(&pool).await.unwrap();
    let corrupt = facts(&pool, reg.job_id()).await;
    assert_eq!(
        store
            .commit_comparison_model(&lease, &reg, &train, &model, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, corrupt);
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_persistence_changed_publications_rejected_before_and_after_commit(
    pool: PgPool,
) {
    let (store, reg, train) = ready(&pool).await;
    let mut lease = claim(&store, &reg).await;
    let b0 = prepare(&store, &reg, ResearchBaseline::B0).await;
    let b0 = freeze_comparison_model(&reg, &train, b0.input(), 0, &|| Ok(())).unwrap();
    lease.job = store
        .commit_comparison_model(&lease, &reg, &train, &b0, 0)
        .await
        .unwrap();
    let prepared = prepare(&store, &reg, ResearchBaseline::B1).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    for published in [false, true] {
        if published {
            store
                .commit_comparison_model(&lease, &reg, &train, &model, 0)
                .await
                .unwrap();
        }
        for table in ["comparison_training", "comparison_statistics_batch"] {
            // Table names are this fixed allowlist; no external input is interpolated.
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE {table} DISABLE TRIGGER USER"
            )))
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE {table} SET committed_at=committed_at+interval '1 microsecond' WHERE job_id=$1"))).bind(reg.job_id()).execute(&pool).await.unwrap();
            let changed = facts(&pool, reg.job_id()).await;
            assert_eq!(
                store
                    .commit_comparison_model(&lease, &reg, &train, &model, 0)
                    .await
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
            assert_eq!(facts(&pool, reg.job_id()).await, changed);
            sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE {table} SET committed_at=committed_at-interval '1 microsecond' WHERE job_id=$1"))).bind(reg.job_id()).execute(&pool).await.unwrap();
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "ALTER TABLE {table} ENABLE TRIGGER USER"
            )))
            .execute(&pool)
            .await
            .unwrap();
        }
    }
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_persistence_claim_rejects_cancelled_and_old_build(pool: PgPool) {
    let (store, reg, _) = ready(&pool).await;
    sqlx::query("ALTER TABLE m1_job DISABLE TRIGGER m1_job_guard")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET build_fingerprint=repeat('f',64) WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE m1_job ENABLE TRIGGER m1_job_guard")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .claim_comparison_model(reg.job_id())
            .await
            .unwrap()
            .is_none()
    );
    let failed = store.m1_job(reg.job_id()).await.unwrap();
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.last_error.as_deref(), Some("build_mismatch"));
    let mut req = reg.request().clone();
    req.intent_key = "synthetic-model-cancelled-claim".into();
    let id = store.create_comparison_job(&req).await.unwrap().id;
    store.cancel_m1(id).await.unwrap();
    assert!(store.claim_comparison_model(id).await.unwrap().is_none());
    assert_eq!(store.m1_job(id).await.unwrap().attempt_count, 0);
}
async fn assert_empty(
    pool: &PgPool,
    store: &PgStore,
    view: &dx::application::research_queries::ResearchView,
) {
    let mut req = super::comparison_samples::request(view);
    req.intent_key = "synthetic-model-empty-port".into();
    req.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&req).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    let train = prepare_comparison_training(store, &reg, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(reg.header().plan().registered_samples(), 0);
    let lease = claim(store, &reg).await;
    let prepared = prepare(store, &reg, ResearchBaseline::B0).await;
    let model = freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
    reject_receipt(pool).await;
    assert!(
        store
            .commit_comparison_model(&lease, &reg, &train, &model, 0)
            .await
            .is_err()
    );
    assert!(facts(pool, id).await.is_empty());
    assert_eq!(store.m1_job(id).await.unwrap().checkpoint, 0);
    permit_receipt(pool).await;
    full_models(pool, store, &reg, &train, lease).await;
    let restored = restore_comparison_training(store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(value(restored.training()), value(&train));
    assert_eq!(restored.publication().generation(), 1);
}

// Keep this independently scoped contract out of the existing all-feature
// empty-source test; each case runs with the harness's unchanged default stack.
#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_persistence_empty_first_train_receipt_rollback_and_seven_models(
    pool: PgPool,
) {
    let (store, view) = empty_source(&pool).await;
    let check = assert_empty(&pool, &store, &view);
    eprintln!(
        "model_empty_contract_future_bytes={}",
        std::mem::size_of_val(&check)
    );
    check.await;
}
pub(super) async fn empty_source(
    pool: &PgPool,
) -> (PgStore, dx::application::research_queries::ResearchView) {
    use dx::application::{history_runs::HistoryRepository, research_runs::ResearchRepository};
    let (store, sources, base) = m1::fixture(pool).await;
    sqlx::raw_sql("DELETE FROM stock_daily; DELETE FROM news_article;")
        .execute(pool)
        .await
        .unwrap();
    let selected = next_day(pool, &store, &sources, &base, 1, false).await;
    let calendar: Value = sqlx::query_scalar("SELECT i.payload->'calendar' FROM candidate_report_intent i JOIN theme_evidence_run e ON e.report_id=i.job_id WHERE e.id=$1")
        .bind(selected.evidence_run_id).fetch_one(pool).await.unwrap();
    let history = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-model-empty-history", "sources":[{"evidence_run_id":selected.evidence_run_id,"as_of":selected.context.as_of}],
        "calendar":calendar,"previous_episode_run_id":null
    })).unwrap();
    let parent = store.create_history_job(&history).await.unwrap();
    super::research_sources::drive_to(&store, parent.id, 1).await;
    let req = super::research_sources::request(&[super::research_sources::view(
        &store,
        parent.id,
        0,
        selected.context.as_of,
    )
    .await]);
    let job = store.create_research_job(&req).await.unwrap();
    let view = super::comparison_samples::finish(&store, job.id).await;
    assert!(!view.partial && view.batches.is_empty());
    assert_eq!(view.committed_samples, 0);
    (store, view)
}
