//! Complete actual publication reads in SQLx-owned databases, without source reloads.
use super::comparison_body_queries::{damage, readonly, ready, repair, view};
use super::*;
use dx::application::{
    comparison_page_queries::{
        ComparisonPageReader, read_comparison_exclusions, read_comparison_prediction,
    },
    comparison_pages::*,
    comparison_queries::{ComparisonQueryRepository, ComparisonViewRequest},
    comparison_runs::ComparisonRepository,
    comparison_work_plan::ComparisonWorkKind,
    error::AppError,
};
use dx::domain::research_capabilities::ResearchBaseline;
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};

fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_page_query_complete_frozen_original_and_single_readonly_repeat(pool: PgPool) {
    let (_, reg, full) = ready(&pool).await;
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let old = super::research_registration::old_products(&pool).await;
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let single = readonly(&pool).await;
    let store = PgStore::new(single.clone());
    let reader = ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(reader.view(), &full);
    let page = reader.prediction_page(0, 0, &|| Ok(())).await.unwrap();
    let expected: Value = sqlx::query_scalar(
        "SELECT content FROM comparison_prediction_batch WHERE job_id=$1 AND input_page=0",
    )
    .bind(reg.job_id())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(value(&page.prediction), expected);
    let bytes = serde_json::to_vec(&page).unwrap();
    let mut progress = ComparisonPageProgress::new(
        reader.view(),
        ComparisonExclusionFilter::default(),
        reader.retained_bytes().unwrap(),
    )
    .unwrap();
    progress.accept(&page, &|| Ok(())).unwrap();
    let scanned = progress.finish().unwrap();
    assert_eq!(
        scanned.counts.scanned_samples,
        full.original.counts.registered
    );
    assert!(scanned.complete_prediction_population && !scanned.partial_comparison);
    drop((page, expected));
    for axis in [
        None,
        Some(ComparisonExclusionAxis::PredictionInput),
        Some(ComparisonExclusionAxis::LabelUse),
        Some(ComparisonExclusionAxis::PredictionOutput),
        Some(ComparisonExclusionAxis::OutcomeEvaluation),
    ] {
        let filter = ComparisonExclusionFilter {
            baseline: None,
            axis,
        };
        let excluded = reader
            .exclusions(0, filter, bytes.len(), &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(excluded.scanned_samples, full.original.counts.registered);
        assert!(
            excluded
                .samples
                .iter()
                .flat_map(|s| &s.triggers)
                .all(|r| filter.includes(r))
        );
        assert_eq!(excluded.next_input_page, None);
    }
    let again = reader
        .prediction_page(0, bytes.len(), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(serde_json::to_vec(&again).unwrap(), bytes);
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    drop(reader);
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_page_query_fixed_prefix_hides_later_pages_and_rejects_mixed_context(
    pool: PgPool,
) {
    let (store, reg, full) = ready(&pool).await;
    let first = full
        .units
        .iter()
        .find(|u| matches!(u.unit.work, ComparisonWorkKind::Prediction { .. }))
        .unwrap();
    let mut req = full.context.request().unwrap();
    req.through_units = Some(first.unit.ordinal);
    let prefix = store.comparison_view(&req).await.unwrap();
    let reader = ComparisonPageReader::open(&store, &prefix.context, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(reader.view(), &prefix);
    assert_eq!(
        reader
            .prediction_page(0, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    let scan = ComparisonPageProgress::new(
        reader.view(),
        ComparisonExclusionFilter::default(),
        reader.retained_bytes().unwrap(),
    )
    .unwrap()
    .finish()
    .unwrap();
    assert_eq!(scan.counts.scanned_samples, 0);
    assert_eq!(scan.registered_samples, full.original.counts.registered);
    assert!(!scan.complete_prediction_population && scan.partial_comparison);
    let mut mixed = full.context.clone();
    mixed.header_hash = "f".repeat(64);
    assert_eq!(
        ComparisonPageReader::open(&store, &mixed, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let request = ComparisonPageRequest {
        context: full.context.clone(),
        input_page: usize::MAX,
    };
    assert_eq!(
        read_comparison_prediction(&store, &request, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let request = ComparisonPageRequest {
        context: prefix.context,
        input_page: 0,
    };
    assert_eq!(
        read_comparison_exclusions(
            &store,
            &request,
            ComparisonExclusionFilter::default(),
            &|| Ok(())
        )
        .await
        .unwrap_err()
        .code(),
        "not_found"
    );
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_page_query_cancelled_original_publication_stays_readable(pool: PgPool) {
    let p = pool.clone();
    let (store, reg, models, prepared) =
        tokio::spawn(async move { super::comparison_prediction_publication::published(&p).await })
            .await
            .unwrap();
    let expected = value(&prepared);
    drop((models, prepared));
    let full = view(&store, reg.job_id()).await;
    assert!(full.partial && full.published_prediction_samples > 0);
    store.cancel_m1(reg.job_id()).await.unwrap();
    assert_eq!(store.m1_job(reg.job_id()).await.unwrap().state, "cancelled");
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let single = readonly(&pool).await;
    let store = PgStore::new(single.clone());
    let request = ComparisonPageRequest {
        context: full.context,
        input_page: 0,
    };
    let actual = read_comparison_prediction(&store, &request, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(value(&actual.prediction), expected);
    let excluded = read_comparison_exclusions(
        &store,
        &request,
        ComparisonExclusionFilter::default(),
        &|| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(excluded.scanned_samples, actual.prediction.samples().len());
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_page_query_cancellation_shared_budget_and_retry_leave_facts_unchanged(
    pool: PgPool,
) {
    let (store, reg, full) = ready(&pool).await;
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    assert_eq!(
        ComparisonPageReader::open(&store, &full.context, &|| Err(AppError::WorkTimeout))
            .await
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    let reader = ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    for reserve in [full.configuration.rules.maximum_frozen_bytes, usize::MAX] {
        assert_eq!(
            reader
                .prediction_page(0, reserve, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(
            reader
                .exclusions(0, ComparisonExclusionFilter::default(), reserve, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let calls = AtomicUsize::new(0);
    assert_eq!(
        reader
            .prediction_page(0, 0, &|| if calls.fetch_add(1, Ordering::SeqCst) > 4 {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            })
            .await
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    assert!(calls.load(Ordering::SeqCst) > 5);
    reader.prediction_page(0, 0, &|| Ok(())).await.unwrap();
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_page_query_rechecks_actual_prediction_body_and_physical_references(
    pool: PgPool,
) {
    let (store, reg, full) = ready(&pool).await;
    let reader = ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    let ordinal = full
        .units
        .iter()
        .find(|u| matches!(u.unit.work, ComparisonWorkKind::Prediction { .. }))
        .unwrap()
        .unit
        .ordinal;
    let receipt = format!("AND ordinal={ordinal}");
    // Scalar/body identity has a CHECK constraint even when mutation triggers
    // are disabled. Preserve that rejection before testing readable corruption.
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    let error = sqlx::query("UPDATE comparison_prediction_batch SET content=jsonb_set(content,'{registered_samples}','0') WHERE job_id=$1 AND input_page=0")
        .bind(reg.job_id()).execute(&mut *tx).await.unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    tx.rollback().await.unwrap();
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
    for (table, condition, set) in [
        (
            "comparison_prediction_batch",
            "AND input_page=0",
            "content=jsonb_set(content,'{samples,0,triggers,0,components,0,score}',to_jsonb('123.45'::text))",
        ),
        (
            "comparison_prediction_batch",
            "AND input_page=0",
            "canonical_bytes=canonical_bytes+1",
        ),
        (
            "comparison_prediction_model",
            "AND baseline='B0'",
            "model_hash=repeat('f',64)",
        ),
        ("comparison_prediction_model", "AND baseline='B0'", ""),
        (
            "m1_committed_unit",
            receipt.as_str(),
            "committed_at=committed_at+interval '1 microsecond'",
        ),
        ("comparison_prediction_batch", "AND input_page=0", ""),
    ] {
        let original = damage(&pool, reg.job_id(), table, condition, set).await;
        let damaged = super::comparison_worker::facts(&pool, reg.job_id()).await;
        let error = reader.prediction_page(0, 0, &|| Ok(())).await.unwrap_err();
        assert!(
            matches!(error.code(), "context_conflict" | "not_found"),
            "{table}: {error:?}"
        );
        assert_eq!(
            super::comparison_worker::facts(&pool, reg.job_id()).await,
            damaged
        );
        repair(&pool, reg.job_id(), table, condition, original).await;
        reader.prediction_page(0, 0, &|| Ok(())).await.unwrap();
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_page_query_rechecks_models_training_and_original_frozen_input(pool: PgPool) {
    let (store, reg, full) = ready(&pool).await;
    let reader = ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    for (table, condition) in [
        ("comparison_training", ""),
        ("comparison_model", "AND baseline='B6'"),
        ("comparison_input", "AND ordinal=0"),
    ] {
        let original = damage(
            &pool,
            reg.job_id(),
            table,
            condition,
            "content=content||'{\"unexpected\":true}'::jsonb",
        )
        .await;
        let damaged = super::comparison_worker::facts(&pool, reg.job_id()).await;
        assert_eq!(
            reader
                .prediction_page(0, 0, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict",
            "{table}"
        );
        assert_eq!(
            super::comparison_worker::facts(&pool, reg.job_id()).await,
            damaged
        );
        repair(&pool, reg.job_id(), table, condition, original).await;
    }
    let original = damage(
        &pool,
        reg.job_id(),
        "comparison_statistics_batch",
        "AND ordinal=0",
        "content=content||'{\"unexpected\":true}'::jsonb",
    )
    .await;
    assert_eq!(
        ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    repair(
        &pool,
        reg.job_id(),
        "comparison_statistics_batch",
        "AND ordinal=0",
        original,
    )
    .await;
    reader.prediction_page(0, 0, &|| Ok(())).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_page_query_zero_population_preserves_empty_and_partial_meanings(pool: PgPool) {
    let p = pool.clone();
    let (store, id) = tokio::spawn(async move {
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
    let full = view(&store, id).await;
    for through_units in [None, Some(0)] {
        let actual = store
            .comparison_view(&ComparisonViewRequest {
                job_id: id,
                read_as_of: full.context.read_as_of,
                through_units,
            })
            .await
            .unwrap();
        let reader = ComparisonPageReader::open(&store, &actual.context, &|| Ok(()))
            .await
            .unwrap();
        let scan = ComparisonPageProgress::new(
            reader.view(),
            ComparisonExclusionFilter {
                baseline: Some(ResearchBaseline::B0),
                axis: None,
            },
            reader.retained_bytes().unwrap(),
        )
        .unwrap()
        .finish()
        .unwrap();
        assert_eq!(scan.counts, ComparisonPageCounts::default());
        assert!(scan.complete_prediction_population);
        assert_eq!(scan.partial_comparison, through_units.is_some());
        assert_eq!(
            reader
                .prediction_page(0, 0, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "not_found"
        );
    }
}
