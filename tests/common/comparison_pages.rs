//! Actual synthetic PostgreSQL publications supply private preparations for page contracts.
use super::*;
use dx::application::{
    comparison_model_restoration::{RestoredComparisonModels, restore_comparison_models},
    comparison_pages::*,
    comparison_prediction_preparation::prepare_comparison_prediction,
    comparison_queries::{ComparisonQueryRepository, ComparisonView, ComparisonViewRequest},
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_work_plan::ComparisonWorkKind,
    error::AppError,
    research_runs::ResearchRepository,
};
use dx::domain::{research_capabilities::ResearchBaseline, research_request::ResearchTrack};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};

fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
async fn view(store: &PgStore, id: Uuid) -> ComparisonView {
    let at =
        chrono::DateTime::from_timestamp_micros(chrono::Utc::now().timestamp_micros()).unwrap();
    store
        .comparison_view(&ComparisonViewRequest {
            job_id: id,
            read_as_of: at,
            through_units: None,
        })
        .await
        .unwrap()
}
async fn ready(
    pool: &PgPool,
    full: bool,
) -> (
    PgStore,
    ComparisonRegistration,
    ComparisonView,
    RestoredComparisonModels,
) {
    let pool = pool.clone();
    tokio::spawn(async move {
        let (store, original_id) = if full {
            let (store, original) =
                super::comparison_prediction_persistence::full_page_source(&pool).await;
            (store, original.context.job_id)
        } else {
            let (store, req) = super::comparison_registration::ready(&pool).await;
            (store, req.original.job_id)
        };
        let mut req = store
            .research_registration(original_id)
            .await
            .unwrap()
            .request;
        req.intent_key = "synthetic-page-contract-detector".into();
        req.track = ResearchTrack::Detector;
        let id = store.create_research_job(&req).await.unwrap().id;
        let original = super::comparison_samples::finish(&store, id).await;
        let mut req = super::comparison_samples::request(&original);
        req.retry.lease_seconds = 300;
        let id = store.create_comparison_job(&req).await.unwrap().id;
        let (_sender, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
        let reg = store.comparison_registration(id).await.unwrap();
        let models = restore_comparison_models(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap();
        let view = view(&store, id).await;
        (store, reg, view, models)
    })
    .await
    .unwrap()
}
pub(super) async fn page(
    store: &PgStore,
    reg: &ComparisonRegistration,
    view: &ComparisonView,
    models: &RestoredComparisonModels,
    input_page: usize,
) -> ComparisonPredictionPage {
    let ordinal = reg
        .header()
        .plan()
        .units()
        .iter()
        .find(
            |u| matches!(u.work,ComparisonWorkKind::Prediction {input_page:p,..} if p==input_page),
        )
        .unwrap()
        .ordinal;
    let prepared = prepare_comparison_prediction(store, reg, models, ordinal, 0, &|| Ok(()))
        .await
        .unwrap();
    ComparisonPredictionPage::new(view, prepared, 0, &|| Ok(())).unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_pages_cross_128_empty_filter_full_and_partial_denominators(pool: PgPool) {
    let (store, reg, full, models) = ready(&pool, true).await;
    let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
    assert_eq!(full.plan.input_pages().len(), 2);
    let filter = ComparisonExclusionFilter {
        baseline: Some(ResearchBaseline::B0),
        axis: Some(ComparisonExclusionAxis::PredictionInput),
    };
    let mut progress = ComparisonPageProgress::new(&full, filter, 0).unwrap();
    for index in 0..2 {
        let page = page(&store, &reg, &full, &models, index).await;
        let stored: Value = sqlx::query_scalar(
            "SELECT content FROM comparison_prediction_batch WHERE job_id=$1 AND input_page=$2",
        )
        .bind(reg.job_id())
        .bind(index as i32)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(value(&page.prediction), stored);
        assert!(
            page.prediction
                .samples()
                .iter()
                .all(|r| r.triggers[0].cohort().prediction_input_eligible)
        );
        let excluded =
            ComparisonExclusionPage::from_predictions(&full, &page, filter, 0, &|| Ok(())).unwrap();
        assert!(excluded.samples.is_empty());
        assert_eq!(excluded.scanned_samples, page.prediction.samples().len());
        assert_eq!(excluded.next_input_page, (index == 0).then_some(1));
        if index == 0 {
            assert_eq!(excluded.scanned_samples, 128);
            let mut missing = ComparisonPageProgress::new(&full, filter, 0).unwrap();
            missing.accept(&page, &|| Ok(())).unwrap();
            assert_eq!(missing.finish().unwrap_err().code(), "context_conflict");
        } else {
            let mut wrong_order = ComparisonPageProgress::new(&full, filter, 0).unwrap();
            assert!(wrong_order.accept(&page, &|| Ok(())).is_err());
            assert_eq!(wrong_order.counts(), &ComparisonPageCounts::default());
        }
        progress
            .accept_with_exclusions(&page, &excluded, &|| Ok(()))
            .unwrap();
        let before = progress.counts().clone();
        assert!(progress.accept(&page, &|| Ok(())).is_err());
        assert_eq!(progress.counts(), &before);
    }
    let result = progress.finish().unwrap();
    assert_eq!(
        result.counts.scanned_samples,
        full.original.counts.registered
    );
    assert_eq!(result.counts.model_rows, result.counts.scanned_samples * 7);
    assert_eq!(result.counts.components, result.counts.scanned_samples * 8);
    assert_eq!(result.counts.excluded_samples, 0);
    assert!(result.complete_prediction_population && !result.partial_comparison);

    let first = full
        .units
        .iter()
        .find(|u| {
            matches!(
                u.unit.work,
                ComparisonWorkKind::Prediction { input_page: 0, .. }
            )
        })
        .unwrap();
    let mut req = full.context.request().unwrap();
    req.through_units = Some(first.unit.ordinal + 1);
    let partial = store.comparison_view(&req).await.unwrap();
    let first = page(&store, &reg, &partial, &models, 0).await;
    assert_eq!(first.next_input_page, None);
    let mut progress = ComparisonPageProgress::new(&partial, filter, 0).unwrap();
    progress.accept(&first, &|| Ok(())).unwrap();
    let result = progress.finish().unwrap();
    assert_eq!(result.counts.scanned_samples, 128);
    assert_eq!(result.registered_samples, full.original.counts.registered);
    assert!(!result.complete_prediction_population && result.partial_comparison);
    let mut req = full.context.request().unwrap();
    req.through_units = Some(full.units.len() - 1);
    let before_summary = store.comparison_view(&req).await.unwrap();
    let mut progress = ComparisonPageProgress::new(&before_summary, filter, 0).unwrap();
    for index in 0..2 {
        let page = page(&store, &reg, &before_summary, &models, index).await;
        progress.accept(&page, &|| Ok(())).unwrap();
    }
    let result = progress.finish().unwrap();
    assert!(result.complete_prediction_population && result.partial_comparison);
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        facts
    );
    // Keep the complete evaluation/read phase off this large fixture's poll stack.
    // Await the task so every original assertion still determines this test's result.
    tokio::spawn(async move {
        super::validation_evaluation::assert_complete_pages(&pool, &store, &reg, &full, &models)
            .await;
        tokio::spawn(async move {
            super::validation_threshold_statistics::assert_source(&pool, &store, &full).await;
            Box::pin(super::validation_input_reads::assert_complete(
                &pool, &store, &full,
            ))
            .await;
        })
        .await
        .unwrap();
    })
    .await
    .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_pages_reject_missing_reasons_context_end_and_cancel_without_progress(
    pool: PgPool,
) {
    let (store, reg, view, models) = ready(&pool, false).await;
    let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let mut page = page(&store, &reg, &view, &models, 0).await;
    let filter = ComparisonExclusionFilter::default();
    let excluded =
        ComparisonExclusionPage::from_predictions(&view, &page, filter, 0, &|| Ok(())).unwrap();
    assert!(!excluded.samples.is_empty());
    let mut progress = ComparisonPageProgress::new(&view, filter, 0).unwrap();
    let before = progress.counts().clone();
    let mut bad = excluded.clone();
    bad.samples[0].triggers.pop();
    assert_eq!(
        progress
            .accept_with_exclusions(&page, &bad, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    bad = excluded.clone();
    bad.samples.clear();
    assert!(
        progress
            .accept_with_exclusions(&page, &bad, &|| Ok(()))
            .is_err()
    );
    bad = excluded.clone();
    bad.scanned_samples = 0;
    assert!(
        progress
            .accept_with_exclusions(&page, &bad, &|| Ok(()))
            .is_err()
    );
    bad = excluded.clone();
    bad.filter.baseline = Some(ResearchBaseline::B0);
    assert!(
        progress
            .accept_with_exclusions(&page, &bad, &|| Ok(()))
            .is_err()
    );
    page.next_input_page = Some(1);
    assert!(progress.accept(&page, &|| Ok(())).is_err());
    page.next_input_page = None;
    page.input_page = usize::MAX;
    assert!(progress.accept(&page, &|| Ok(())).is_err());
    page.input_page = 0;
    let original = page.context.header_hash.clone();
    page.context.header_hash = "f".repeat(64);
    assert!(progress.accept(&page, &|| Ok(())).is_err());
    page.context.header_hash = original;
    let calls = AtomicUsize::new(0);
    let count = page.prediction.samples().len();
    assert!(count >= 2);
    assert_eq!(
        progress
            .accept(
                &page,
                &|| if calls.fetch_add(1, Ordering::SeqCst) >= count + 3 {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            )
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    assert!(calls.load(Ordering::SeqCst) > count + 3);
    assert_eq!(progress.counts(), &before);
    progress
        .accept_with_exclusions(&page, &excluded, &|| Ok(()))
        .unwrap();
    let done = progress.finish().unwrap();
    assert_eq!(done.counts.scanned_samples, count);
    assert!(done.counts.excluded_samples > 0);
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        facts
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_pages_shared_budget_and_empty_prefix(pool: PgPool) {
    let (store, reg, full, models) = ready(&pool, false).await;
    let (reg, models) =
        super::validation_attribution::assert_original_days(&pool, reg, &full, models).await;
    Box::pin(super::validation_dependency_graph::assert_nonempty_test_scope(&pool, &store, &reg))
        .await;
    let page = page(&store, &reg, &full, &models, 0).await;
    let max = full.configuration.rules.maximum_frozen_bytes;
    for reserved in [max, usize::MAX] {
        assert_eq!(
            page.validate_against(&full, reserved, &|| Ok(()))
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(
            ComparisonExclusionPage::from_predictions(
                &full,
                &page,
                ComparisonExclusionFilter::default(),
                reserved,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "capacity_exceeded"
        );
        assert!(
            ComparisonPageProgress::new(&full, ComparisonExclusionFilter::default(), reserved)
                .is_err()
        );
    }
    let reserve = max - 4 * serde_json::to_vec(&full).unwrap().len() - 1025;
    let mut small =
        ComparisonPageProgress::new(&full, ComparisonExclusionFilter::default(), reserve).unwrap();
    assert_eq!(
        small.accept(&page, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(small.counts(), &ComparisonPageCounts::default());
    let mut req = full.context.request().unwrap();
    req.through_units = Some(0);
    let prefix = store.comparison_view(&req).await.unwrap();
    let result = ComparisonPageProgress::new(&prefix, ComparisonExclusionFilter::default(), 0)
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(result.counts.scanned_samples, 0);
    assert_eq!(result.registered_samples, full.original.counts.registered);
    assert!(!result.complete_prediction_population && result.partial_comparison);
    drop(models);
    drop(page);
    tokio::spawn(async move {
        super::validation_input_reads::assert_boundaries(&pool, &store, &full).await;
    })
    .await
    .unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_pages_zero_population_keeps_summary_visibility_independent(pool: PgPool) {
    let p = pool.clone();
    let (empty_store, id) = tokio::spawn(async move {
        let (store, original) = super::comparison_model_persistence::empty_source(&p).await;
        let id = store
            .create_comparison_job(&super::comparison_samples::request(&original))
            .await
            .unwrap()
            .id;
        let (_sender, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        (store, id)
    })
    .await
    .unwrap();
    let empty = view(&empty_store, id).await;
    let (day_pool, day_store, day_view) = (pool.clone(), empty_store.clone(), empty.clone());
    // This independent read audit has its own poll stack; keep the original restoration
    // fixture's stack shape and assertions unchanged.
    tokio::spawn(async move {
        Box::pin(super::validation_attribution_input::assert_empty(
            &day_pool, &day_store, &day_view,
        ))
        .await;
    })
    .await
    .unwrap();
    let result = ComparisonPageProgress::new(&empty, ComparisonExclusionFilter::default(), 0)
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(result.counts, ComparisonPageCounts::default());
    assert_eq!(result.registered_samples, 0);
    assert!(result.complete_prediction_population && !result.partial_comparison);
    let mut req = empty.context.request().unwrap();
    req.through_units = Some(0);
    let prefix = empty_store.comparison_view(&req).await.unwrap();
    let result = ComparisonPageProgress::new(&prefix, ComparisonExclusionFilter::default(), 0)
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(result.registered_samples, 0);
    assert!(result.complete_prediction_population && result.partial_comparison);
    tokio::spawn(async move {
        super::validation_evaluation::assert_empty_source(&pool, &empty_store, &empty).await;
        tokio::spawn(async move {
            super::validation_threshold_statistics::assert_source(&pool, &empty_store, &empty)
                .await;
            Box::pin(super::validation_input_reads::assert_complete(
                &pool,
                &empty_store,
                &empty,
            ))
            .await;
        })
        .await
        .unwrap();
    })
    .await
    .unwrap();
}
