//! Full summary over actual immutable publications in SQLx-owned PostgreSQL.
use super::*;
use dx::application::{
    comparison_model::PreparedComparisonModel,
    comparison_model_publication::ComparisonModelReadRepository,
    comparison_model_restoration::RestoredComparisonModels,
    comparison_prediction_persistence::ComparisonPredictionRepository,
    comparison_prediction_preparation::PreparedComparisonPrediction,
    comparison_prediction_publication::ComparisonPredictionReadRepository,
    comparison_request::ComparisonRequest,
    comparison_runs::{ComparisonInputPage, ComparisonRegistration, ComparisonRepository},
    comparison_statistics_preparation::PreparedComparisonStatistics,
    comparison_statistics_restoration::{
        ComparisonPublication, ComparisonStatisticsReadRepository, RestoredComparisonTraining,
    },
    comparison_summary_preparation::prepare_comparison_summary,
    comparison_training::ComparisonTraining,
    error::{AppError, Result as AppResult},
};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
async fn ready(
    pool: &PgPool,
) -> (
    PgStore,
    ComparisonRegistration,
    PreparedComparisonPrediction,
) {
    let (store, reg, models, page) = super::comparison_prediction_persistence::ready(pool).await;
    let lease = store
        .claim_comparison_prediction(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_prediction(&lease, &reg, &models, &page, 0)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
    (store, reg, page)
}
struct Observed {
    store: PgStore,
    pool: PgPool,
    calls: AtomicUsize,
    fault_at: usize,
    fault: &'static str,
}
impl Observed {
    fn new(store: PgStore, pool: &PgPool, fault_at: usize, fault: &'static str) -> Self {
        Self {
            store,
            pool: pool.clone(),
            calls: AtomicUsize::new(0),
            fault_at,
            fault,
        }
    }
}
impl ComparisonRepository for Observed {
    async fn create_comparison_job(
        &self,
        r: &ComparisonRequest,
    ) -> AppResult<dx::domain::m1_job::M1Job> {
        self.store.create_comparison_job(r).await
    }
    async fn comparison_registration(&self, id: Uuid) -> AppResult<ComparisonRegistration> {
        self.store.comparison_registration(id).await
    }
    async fn comparison_input_page(
        &self,
        r: &ComparisonRegistration,
        p: usize,
    ) -> AppResult<ComparisonInputPage> {
        self.store.comparison_input_page(r, p).await
    }
    async fn comparison_input_page_reserved(
        &self,
        r: &ComparisonRegistration,
        p: usize,
        reserve: usize,
    ) -> AppResult<ComparisonInputPage> {
        self.store
            .comparison_input_page_reserved(r, p, reserve)
            .await
    }
}
impl ComparisonStatisticsReadRepository for Observed {
    async fn comparison_training_publication(
        &self,
        r: &ComparisonRegistration,
        t: &ComparisonTraining,
        b: usize,
    ) -> AppResult<ComparisonPublication> {
        self.store.comparison_training_publication(r, t, b).await
    }
    async fn comparison_statistics_publication(
        &self,
        r: &ComparisonRegistration,
        t: &RestoredComparisonTraining,
        s: &PreparedComparisonStatistics,
        b: usize,
    ) -> AppResult<ComparisonPublication> {
        self.store
            .comparison_statistics_publication(r, t, s, b)
            .await
    }
}
impl ComparisonModelReadRepository for Observed {
    async fn comparison_model_publication(
        &self,
        r: &ComparisonRegistration,
        t: &ComparisonTraining,
        m: &PreparedComparisonModel<'_>,
        b: usize,
    ) -> AppResult<ComparisonPublication> {
        self.store.comparison_model_publication(r, t, m, b).await
    }
}
impl ComparisonPredictionReadRepository for Observed {
    async fn comparison_prediction_publication(
        &self,
        r: &ComparisonRegistration,
        m: &RestoredComparisonModels,
        p: &PreparedComparisonPrediction,
        b: usize,
    ) -> AppResult<ComparisonPublication> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if call == self.fault_at {
            if self.fault == "wrong" {
                return Ok(m.training().publication().clone());
            }
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET LOCAL session_replication_role=replica")
                .execute(&mut *tx)
                .await?;
            match self.fault {
                "missing" => {
                    sqlx::query(
                        "DELETE FROM comparison_prediction_model WHERE job_id=$1 AND baseline='B6'",
                    )
                    .bind(r.job_id())
                    .execute(&mut *tx)
                    .await?;
                }
                "future" => {
                    sqlx::query("UPDATE m1_committed_unit SET committed_at=clock_timestamp()+interval '1 day' WHERE job_id=$1 AND ordinal=$2").bind(r.job_id()).bind(p.unit().ordinal as i32).execute(&mut *tx).await?;
                }
                _ => panic!("unknown synthetic fault"),
            }
            tx.commit().await?;
        }
        self.store
            .comparison_prediction_publication(r, m, p, b)
            .await
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_preparation_complete_counts_repeat_and_cancel_readonly(pool: PgPool) {
    let (store, reg, page) = ready(&pool).await;
    store.cancel_m1(reg.job_id()).await.unwrap();
    let old = super::research_registration::old_products(&pool).await;
    let before = super::comparison_prediction_persistence::facts(&pool, reg.job_id()).await;
    let connection = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = Observed::new(PgStore::new(connection.clone()), &pool, usize::MAX, "none");
    let summary = prepare_comparison_summary(&reader, &reg, 4096, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(reader.calls.load(Ordering::SeqCst), 3);
    let count = page.samples().len();
    assert!(count > 0);
    assert_eq!(summary.detection().declared_sample_count(), count);
    assert_eq!(summary.detection().detectors().len(), 8);
    assert_eq!(summary.prediction_publications().len(), 1);
    assert_eq!(summary.prediction_publications()[0].generation(), 4);
    let known = page
        .samples()
        .iter()
        .filter(|s| {
            s.triggers[0]
                .original_label()
                .is_some_and(|l| l.value.is_some())
        })
        .count();
    for detector in summary.detection().detectors() {
        let counts = &detector.total.all;
        assert_eq!(counts.registered, count);
        assert_eq!(counts.known_labels, known);
        assert_eq!(counts.unknown_labels, count - known);
        assert_eq!(counts.unknown_prediction, count);
        assert_eq!(counts.triggered, 0);
        assert_eq!(detector.total.stages.len(), 4);
        assert_eq!(
            detector.days.len(),
            reg.header().original().capabilities.sources.len()
        );
        assert_eq!(
            detector
                .total
                .stages
                .values()
                .map(|s| s.counts.registered)
                .sum::<usize>()
                + detector.total.outside_partitions.registered,
            count
        );
    }
    assert_eq!(summary.delay().registered_samples(), count);
    assert_eq!(
        summary
            .delay()
            .episodes()
            .iter()
            .map(|e| e.registered)
            .sum::<usize>(),
        count
    );
    assert_eq!(summary.delay().detectors().len(), 8);
    assert_eq!(summary.delay().event_lead_lag(), None);
    assert_eq!(
        summary.delay().event_lead_lag_reason(),
        "no_event_onset_evidence"
    );
    assert_eq!(
        serde_json::to_vec(&summary).unwrap(),
        serde_json::to_vec(
            &prepare_comparison_summary(&reader, &reg, 0, &|| Ok(()))
                .await
                .unwrap()
        )
        .unwrap()
    );
    assert_eq!(reader.calls.load(Ordering::SeqCst), 6);
    assert_eq!(
        super::comparison_prediction_persistence::facts(&pool, reg.job_id()).await,
        before
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    connection.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_preparation_requires_actual_prediction_publication(pool: PgPool) {
    let (store, reg, _, _) = super::comparison_prediction_persistence::ready(&pool).await;
    let before = super::comparison_prediction_persistence::facts(&pool, reg.job_id()).await;
    assert_eq!(
        prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(
        super::comparison_prediction_persistence::facts(&pool, reg.job_id()).await,
        before
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_preparation_refuses_mixed_publications_in_each_scan(pool: PgPool) {
    let (store, reg, _) = ready(&pool).await;
    let before = super::comparison_prediction_persistence::facts(&pool, reg.job_id()).await;
    for pass in 1..=3 {
        let reader = Observed::new(store.clone(), &pool, pass, "wrong");
        assert_eq!(
            prepare_comparison_summary(&reader, &reg, 0, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(reader.calls.load(Ordering::SeqCst), pass);
        assert_eq!(
            super::comparison_prediction_persistence::facts(&pool, reg.job_id()).await,
            before
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_preparation_missing_reference_during_delay_aborts_full_result(
    pool: PgPool,
) {
    let (store, reg, _) = ready(&pool).await;
    let before = value(&store.m1_job(reg.job_id()).await.unwrap());
    let reader = Observed::new(store.clone(), &pool, 3, "missing");
    assert_eq!(
        prepare_comparison_summary(&reader, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(reader.calls.load(Ordering::SeqCst), 3);
    assert_eq!(value(&store.m1_job(reg.job_id()).await.unwrap()), before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_preparation_future_receipt_during_detection_aborts_full_result(
    pool: PgPool,
) {
    let (store, reg, _) = ready(&pool).await;
    let before = value(&store.m1_job(reg.job_id()).await.unwrap());
    let reader = Observed::new(store.clone(), &pool, 2, "future");
    assert_eq!(
        prepare_comparison_summary(&reader, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(reader.calls.load(Ordering::SeqCst), 2);
    assert_eq!(value(&store.m1_job(reg.job_id()).await.unwrap()), before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_preparation_shared_budget_and_cancellation_preserve_facts(
    pool: PgPool,
) {
    let (store, reg, _) = ready(&pool).await;
    let before = super::comparison_prediction_persistence::facts(&pool, reg.job_id()).await;
    for reserve in [reg.request().rules.maximum_frozen_bytes, usize::MAX] {
        assert_eq!(
            prepare_comparison_summary(&store, &reg, reserve, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    for stop in [0, 1, 2] {
        let reader = Observed::new(store.clone(), &pool, usize::MAX, "none");
        let check = || {
            if reader.calls.load(Ordering::SeqCst) >= stop {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        };
        assert_eq!(
            prepare_comparison_summary(&reader, &reg, 0, &check)
                .await
                .unwrap_err()
                .code(),
            "work_timeout"
        );
        assert_eq!(reader.calls.load(Ordering::SeqCst), stop);
        assert_eq!(
            super::comparison_prediction_persistence::facts(&pool, reg.job_id()).await,
            before
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_preparation_empty_keeps_days_components_and_requires_models(
    pool: PgPool,
) {
    use dx::application::comparison_training::prepare_comparison_training;
    let (store, view) = super::comparison_model_persistence::empty_source(&pool).await;
    let request = super::comparison_samples::request(&view);
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    super::comparison_model_restoration::publish(&store, &reg, &train, true).await;
    let before = super::comparison_prediction_persistence::facts(&pool, id).await;
    let summary = prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(summary.detection().declared_sample_count(), 0);
    assert_eq!(summary.detection().detectors().len(), 8);
    assert!(summary.prediction_publications().is_empty());
    assert!(summary.delay().episodes().is_empty());
    for d in summary.detection().detectors() {
        assert_eq!(d.total.all.registered, 0);
        assert_eq!(d.total.stages.len(), 4);
        assert_eq!(d.days.len(), view.capabilities.sources.len());
    }
    assert_eq!(
        value(&summary)["model_publications"]
            .as_object()
            .unwrap()
            .len(),
        7
    );
    assert_eq!(
        super::comparison_prediction_persistence::facts(&pool, id).await,
        before
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM comparison_model WHERE job_id=$1 AND baseline='B6'")
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(
        prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
            .await
            .is_err()
    );
    assert_eq!(store.m1_job(id).await.unwrap().checkpoint, 7);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_summary_preparation_requires_last_page_and_keeps_full_128_row_population(
    pool: PgPool,
) {
    use dx::application::{
        comparison_model_restoration::restore_comparison_models,
        comparison_prediction_preparation::prepare_comparison_prediction,
        comparison_statistics_persistence::ComparisonStatisticsRepository,
        comparison_statistics_preparation::prepare_comparison_statistics,
        comparison_training::prepare_comparison_training,
    };
    let owned = pool.clone();
    let (store, view) = tokio::spawn(async move {
        super::comparison_prediction_persistence::full_page_source(&owned).await
    })
    .await
    .unwrap();
    let mut request = super::comparison_samples::request(&view);
    request.retry.max_attempts = 6;
    request.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    assert_eq!(reg.header().plan().input_pages().len(), 2);
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    let stats = prepare_comparison_statistics(&store, &reg, &train, 0, &|| Ok(()))
        .await
        .unwrap();
    let lease = store
        .claim_comparison_statistics(id)
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_statistics(&lease, &reg, &train, &stats)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
    super::comparison_model_restoration::publish(&store, &reg, &train, true).await;
    let models = restore_comparison_models(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let mut lease = store
        .claim_comparison_prediction(id)
        .await
        .unwrap()
        .unwrap();
    let first =
        prepare_comparison_prediction(&store, &reg, &models, lease.job.checkpoint, 0, &|| Ok(()))
            .await
            .unwrap();
    assert_eq!(first.samples().len(), 128);
    lease.job = store
        .commit_comparison_prediction(&lease, &reg, &models, &first, 0)
        .await
        .unwrap();
    let before = super::comparison_prediction_persistence::facts(&pool, id).await;
    assert_eq!(
        prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(
        super::comparison_prediction_persistence::facts(&pool, id).await,
        before
    );
    let tail =
        prepare_comparison_prediction(&store, &reg, &models, lease.job.checkpoint, 0, &|| Ok(()))
            .await
            .unwrap();
    assert!(!tail.samples().is_empty());
    lease.job = store
        .commit_comparison_prediction(&lease, &reg, &models, &tail, 0)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
    let before = super::comparison_prediction_persistence::facts(&pool, id).await;
    let reader = Observed::new(store.clone(), &pool, usize::MAX, "none");
    let summary = prepare_comparison_summary(&reader, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(reader.calls.load(Ordering::SeqCst), 6);
    assert_eq!(summary.prediction_publications().len(), 2);
    assert_eq!(
        summary.detection().declared_sample_count(),
        view.counts.registered
    );
    for d in summary.detection().detectors() {
        assert_eq!(d.total.all.registered, view.counts.registered);
    }
    assert_eq!(
        summary.delay().registered_samples(),
        128 + tail.samples().len()
    );
    assert_eq!(
        super::comparison_prediction_persistence::facts(&pool, id).await,
        before
    );
}
