//! Complete model recovery over real immutable publications in SQLx-owned databases.
use super::comparison_model_persistence::{empty_source, prepare, ready};
use super::*;
use dx::{
    application::{
        comparison_model::{PreparedComparisonModel, freeze_comparison_model},
        comparison_model_persistence::ComparisonModelRepository,
        comparison_model_publication::ComparisonModelReadRepository,
        comparison_model_restoration::restore_comparison_models,
        comparison_request::ComparisonRequest,
        comparison_runs::{ComparisonInputPage, ComparisonRegistration, ComparisonRepository},
        comparison_statistics_preparation::PreparedComparisonStatistics,
        comparison_statistics_restoration::{
            ComparisonPublication, ComparisonStatisticsReadRepository, RestoredComparisonTraining,
        },
        comparison_training::{ComparisonTraining, prepare_comparison_training},
        error::{AppError, Result as AppResult},
    },
    domain::{m1_job::M1Job, research_capabilities::ResearchBaseline},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
pub(super) struct Counting {
    store: PgStore,
    pages: Mutex<BTreeMap<usize, usize>>,
    train: AtomicUsize,
    stats: AtomicUsize,
    models: AtomicUsize,
}
impl Counting {
    pub(super) fn new(store: PgStore) -> Self {
        Self {
            store,
            pages: Mutex::new(BTreeMap::new()),
            train: AtomicUsize::new(0),
            stats: AtomicUsize::new(0),
            models: AtomicUsize::new(0),
        }
    }
    pub(super) fn page_count(&self) -> usize {
        self.pages.lock().unwrap().values().sum()
    }
}
impl ComparisonRepository for Counting {
    async fn create_comparison_job(&self, r: &ComparisonRequest) -> AppResult<M1Job> {
        self.store.create_comparison_job(r).await
    }
    async fn comparison_registration(&self, id: Uuid) -> AppResult<ComparisonRegistration> {
        self.store.comparison_registration(id).await
    }
    async fn comparison_input_page(
        &self,
        r: &ComparisonRegistration,
        n: usize,
    ) -> AppResult<ComparisonInputPage> {
        self.comparison_input_page_reserved(r, n, 0).await
    }
    async fn comparison_input_page_reserved(
        &self,
        r: &ComparisonRegistration,
        n: usize,
        reserve: usize,
    ) -> AppResult<ComparisonInputPage> {
        {
            *self.pages.lock().unwrap().entry(n).or_default() += 1;
        }
        self.store
            .comparison_input_page_reserved(r, n, reserve)
            .await
    }
}
impl ComparisonStatisticsReadRepository for Counting {
    async fn comparison_training_publication(
        &self,
        r: &ComparisonRegistration,
        t: &ComparisonTraining,
        reserve: usize,
    ) -> AppResult<ComparisonPublication> {
        self.train.fetch_add(1, Ordering::SeqCst);
        self.store
            .comparison_training_publication(r, t, reserve)
            .await
    }
    async fn comparison_statistics_publication(
        &self,
        r: &ComparisonRegistration,
        t: &RestoredComparisonTraining,
        s: &PreparedComparisonStatistics,
        reserve: usize,
    ) -> AppResult<ComparisonPublication> {
        self.stats.fetch_add(1, Ordering::SeqCst);
        self.store
            .comparison_statistics_publication(r, t, s, reserve)
            .await
    }
}
impl ComparisonModelReadRepository for Counting {
    async fn comparison_model_publication(
        &self,
        r: &ComparisonRegistration,
        t: &ComparisonTraining,
        m: &PreparedComparisonModel<'_>,
        reserve: usize,
    ) -> AppResult<ComparisonPublication> {
        self.models.fetch_add(1, Ordering::SeqCst);
        self.store
            .comparison_model_publication(r, t, m, reserve)
            .await
    }
}
pub(super) async fn publish(
    store: &PgStore,
    reg: &ComparisonRegistration,
    train: &ComparisonTraining,
    all: bool,
) {
    let mut lease = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    for b in ResearchBaseline::ALL {
        let prepared = prepare(store, reg, b).await;
        let model = freeze_comparison_model(reg, train, prepared.input(), 0, &|| Ok(())).unwrap();
        lease.job = store
            .commit_comparison_model(&lease, reg, train, &model, 0)
            .await
            .unwrap();
        if b == ResearchBaseline::B0 {
            store.end_m1(&lease, None).await.unwrap();
            if !all {
                return;
            }
            lease = store
                .claim_comparison_model(reg.job_id())
                .await
                .unwrap()
                .unwrap();
        }
    }
    store.end_m1(&lease, None).await.unwrap();
}
pub(super) async fn facts(pool: &PgPool, id: Uuid) -> Vec<String> {
    let mut rows = super::comparison_linear_preparation::facts(pool, id).await;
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

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_restoration_shared_six_inputs_exact_originals_and_readonly_cancel(
    pool: PgPool,
) {
    let (store, reg, train) = ready(&pool).await;
    publish(&store, &reg, &train, true).await;
    let old = super::research_registration::old_products(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    let connection = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = Counting::new(PgStore::new(connection.clone()));
    let restored = restore_comparison_models(&reader, &reg, 4096, &|| Ok(()))
        .await
        .unwrap();
    restored.validate_registration(&reg).unwrap();
    assert_eq!(
        restored.models().keys().copied().collect::<Vec<_>>(),
        ResearchBaseline::ALL
    );
    assert_eq!(value(restored.training().training()), value(&train));
    for (&b, m) in restored.models() {
        let frozen =
            freeze_comparison_model(&reg, restored.training().training(), m.model(), 0, &|| {
                Ok(())
            })
            .unwrap();
        let actual: Value = sqlx::query_scalar(
            "SELECT content FROM comparison_model WHERE job_id=$1 AND baseline=$2",
        )
        .bind(reg.job_id())
        .bind(format!("{b:?}"))
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(value(&frozen), actual);
        assert_eq!(m.content_hash(), frozen.content_hash());
        assert_eq!(
            m.publication().generation(),
            if b == ResearchBaseline::B0 { 2 } else { 3 }
        );
    }
    assert_eq!(reader.train.load(Ordering::SeqCst), 1);
    assert_eq!(
        reader.stats.load(Ordering::SeqCst),
        2 * reg.header().plan().registered_samples().div_ceil(256)
    );
    assert_eq!(reader.models.load(Ordering::SeqCst), 7);
    assert_eq!(
        *reader.pages.lock().unwrap(),
        reg.header()
            .plan()
            .input_pages()
            .iter()
            .map(|p| (p.ordinal, 5))
            .collect()
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let cancelled = facts(&pool, reg.job_id()).await;
    let repeat = restore_comparison_models(&reader, &reg, 4096, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(value(&restored), value(&repeat));
    assert_eq!(facts(&pool, reg.job_id()).await, cancelled);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    connection.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_restoration_missing_tail_never_returns_partial_set(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    publish(&store, &reg, &train, false).await;
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        restore_comparison_models(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_restoration_rejects_last_model_same_root_corruption(pool: PgPool) {
    let (store, reg, train) = ready(&pool).await;
    publish(&store, &reg, &train, true).await;
    sqlx::query("ALTER TABLE comparison_model DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_model SET content=jsonb_set(content,'{model,tuning,content_hash}',to_jsonb(repeat('f',64))) WHERE job_id=$1 AND baseline='B6'").bind(reg.job_id()).execute(&pool).await.unwrap();
    let damaged = facts(&pool, reg.job_id()).await;
    let reader = Counting::new(store);
    assert_eq!(
        restore_comparison_models(&reader, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(reader.models.load(Ordering::SeqCst), 7);
    assert_eq!(facts(&pool, reg.job_id()).await, damaged);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_restoration_caller_cancel_and_shared_workspace_keep_original_facts(
    pool: PgPool,
) {
    let (store, reg, train) = ready(&pool).await;
    publish(&store, &reg, &train, true).await;
    let reader = Counting::new(store);
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        restore_comparison_models(&reader, &reg, 0, &|| Err(AppError::WorkTimeout))
            .await
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    assert_eq!(reader.page_count(), 0);
    for reserve in [usize::MAX, reg.request().rules.maximum_frozen_bytes - 1024] {
        assert_eq!(
            restore_comparison_models(&reader, &reg, reserve, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    assert_eq!(reader.page_count(), 0);
    let reserve =
        reg.request().rules.maximum_frozen_bytes - reg.request().rules.maximum_sample_bytes * 24;
    assert_eq!(
        restore_comparison_models(&reader, &reg, reserve, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert!(reader.page_count() > 0);
    let count = reader.page_count() + reg.header().plan().input_pages().len() * 4 + 1;
    assert_eq!(
        restore_comparison_models(&reader, &reg, 0, &|| {
            if reader.page_count() >= count {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .await
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert_eq!(reader.page_count(), count);
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_restoration_changed_statistics_and_foreign_registration_reject(
    pool: PgPool,
) {
    let (store, reg, train) = ready(&pool).await;
    publish(&store, &reg, &train, true).await;
    let restored = restore_comparison_models(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let mut request = reg.request().clone();
    request.intent_key = "synthetic-foreign-restored-set".into();
    let other = store.create_comparison_job(&request).await.unwrap();
    let other = store.comparison_registration(other.id).await.unwrap();
    assert_eq!(
        restored.validate_registration(&other).unwrap_err().code(),
        "context_conflict"
    );
    sqlx::query("ALTER TABLE comparison_statistics_batch DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_statistics_batch SET content=jsonb_set(content,'{models,B6,statistics,training,sum_y}','\"9\"'::jsonb) WHERE job_id=$1").bind(reg.job_id()).execute(&pool).await.unwrap();
    let damaged = facts(&pool, reg.job_id()).await;
    assert_eq!(
        restore_comparison_models(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, damaged);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_restoration_zero_needs_seven_actual_models_without_fake_statistics(
    pool: PgPool,
) {
    let (store, view) = empty_source(&pool).await;
    let mut request = super::comparison_samples::request(&view);
    request.intent_key = "synthetic-empty-model-restoration".into();
    request.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    assert_eq!(reg.header().plan().registered_samples(), 0);
    assert_eq!(
        restore_comparison_models(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    publish(&store, &reg, &train, true).await;
    let before = facts(&pool, id).await;
    let reader = Counting::new(store);
    let restored = restore_comparison_models(&reader, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(restored.models().len(), 7);
    assert_eq!(reader.page_count(), 0);
    assert_eq!(reader.stats.load(Ordering::SeqCst), 0);
    assert_eq!(reader.models.load(Ordering::SeqCst), 7);
    for (&b, m) in restored.models() {
        let frozen =
            freeze_comparison_model(&reg, restored.training().training(), m.model(), 0, &|| {
                Ok(())
            })
            .unwrap();
        let actual: Value = sqlx::query_scalar(
            "SELECT content FROM comparison_model WHERE job_id=$1 AND baseline=$2",
        )
        .bind(id)
        .bind(format!("{b:?}"))
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(value(&frozen), actual);
    }
    assert_eq!(facts(&pool, id).await, before);
}
