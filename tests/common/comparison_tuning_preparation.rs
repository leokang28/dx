//! Real frozen pages/publications in disposable synthetic PostgreSQL fixtures.
use super::comparison_linear_preparation::{facts, publish};
use super::*;
use dx::{
    application::{
        comparison_linear_preparation::{
            ComparisonCandidateResult, PreparedComparisonCandidates, prepare_comparison_candidates,
        },
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_statistics_preparation::{
            PreparedComparisonModelStatistics, PreparedComparisonStatistics,
        },
        comparison_tuning_preparation::{ComparisonTuningResult, prepare_comparison_tuning},
        error::AppError,
    },
    domain::{
        comparison_cohorts::ComparisonCohortInput,
        comparison_models::comparison_model_schema,
        comparison_scaling::ComparisonScalingInput,
        comparison_statistics::{ComparisonStatisticsContext, ComparisonStatisticsInput},
        comparison_tuning::ComparisonTuningBuilder,
        research_capabilities::ResearchBaseline,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};
fn bytes(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

// The reference deliberately uses the old complete-batch algorithm. Product
// preparation must consume these same actual pages one at a time.
async fn reference(
    store: &PgStore,
    reg: &ComparisonRegistration,
    prepared: &PreparedComparisonCandidates,
    batch: &PreparedComparisonStatistics,
) -> Vec<u8> {
    let ComparisonCandidateResult::Calculated {
        statistics,
        candidates,
    } = prepared.result()
    else {
        panic!("fixture has no numerical failure")
    };
    let original = reg.header().original();
    let schema = comparison_model_schema(&original.capabilities, &reg.request().rules).unwrap();
    let context = ComparisonStatisticsContext {
        schema: &schema,
        scaler: candidates.scaler(),
        target: &original.configuration.target,
        expected_samples: original.counts.registered,
        rules: &reg.request().rules,
    };
    let mut tuner = ComparisonTuningBuilder::new(candidates, context, statistics).unwrap();
    let header = reg.header();
    let value = serde_json::to_value(header).unwrap();
    let sources = serde_json::from_value(value["sources"].clone()).unwrap();
    let checked = header
        .validate(
            reg.request(),
            original,
            header.content_hash(),
            value["plan"]["build_fingerprint"].as_str().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
    let mut pages = vec![];
    for page in header.plan().input_pages() {
        pages.push(
            store
                .comparison_input_page(reg, page.ordinal)
                .await
                .unwrap(),
        );
    }
    let pages = pages
        .iter()
        .map(|p| {
            checked
                .validate_page(p.frozen(), p.original(), &|| Ok(()))
                .unwrap()
        })
        .collect::<Vec<_>>();
    let rows = pages
        .iter()
        .flat_map(|p| p.features().iter().zip(p.cohorts()))
        .map(|(f, c)| ComparisonStatisticsInput {
            sample: ComparisonScalingInput {
                ordinal: f.original.ordinal,
                row: ComparisonCohortInput {
                    context: &f.original.context,
                    cells: &f.cells,
                    isolation: &f.original.isolation,
                    label: f.original.outcome.label.as_ref(),
                },
            },
            dependency: &c.original_dependency,
        })
        .collect::<Vec<_>>();
    let PreparedComparisonModelStatistics::Calculated { statistics, .. } =
        &batch.models()[&candidates.scaler().baseline()]
    else {
        panic!("fixture has complete original statistics")
    };
    tuner.accept(statistics, &rows, &sources).unwrap();
    bytes(&tuner.finish().unwrap())
}

pub(super) async fn assert_empty(
    store: &PgStore,
    reg: &ComparisonRegistration,
    candidates: &PreparedComparisonCandidates,
) {
    let before = bytes(candidates);
    let a = prepare_comparison_tuning(store, reg, candidates, 1024, &|| Ok(()))
        .await
        .unwrap();
    let b = prepare_comparison_tuning(store, reg, candidates, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(bytes(&a), bytes(&b));
    a.validate_context(reg, candidates).unwrap();
    assert_eq!(a.registered_samples(), 0);
    assert!(a.input_page_hashes().is_empty());
    let ComparisonTuningResult::Calculated { selection } = a.result() else {
        panic!("empty is not numerical failure")
    };
    assert!(selection.selected_penalty().is_none());
    assert_eq!(selection.registered_samples(), 0);
    assert_eq!(selection.losses().len(), 3);
    assert_eq!(bytes(candidates), before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_tuning_preparation_six_models_original_selection_readonly_repeat_cancel(
    pool: PgPool,
) {
    let (store, reg, training, batch) =
        super::comparison_statistics_persistence::ready(&pool).await;
    publish(&store, &reg, &training, &batch).await;
    let before = facts(&pool, reg.job_id()).await;
    let old = super::research_registration::old_products(&pool).await;
    let connection = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(connection.clone());
    let mut complete = vec![];
    for baseline in ResearchBaseline::ALL[1..].iter().copied() {
        let prepared = prepare_comparison_candidates(&reader, &reg, baseline, 0, &|| Ok(()))
            .await
            .unwrap();
        let candidate_bytes = bytes(&prepared);
        let a = prepare_comparison_tuning(&reader, &reg, &prepared, 1024, &|| Ok(()))
            .await
            .unwrap();
        a.validate_context(&reg, &prepared).unwrap();
        let ComparisonTuningResult::Calculated { selection } = a.result() else {
            panic!("fixture has no numeric failure")
        };
        assert_eq!(
            bytes(selection),
            reference(&reader, &reg, &prepared, &batch).await
        );
        assert!(a.registered_samples() > 0);
        assert_eq!(a.registered_samples(), prepared.registered_samples());
        assert_eq!(
            a.input_page_hashes().len(),
            reg.header().plan().input_pages().len()
        );
        assert_eq!(bytes(&prepared), candidate_bytes);
        complete.push((prepared, bytes(&a)));
    }
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let cancelled = facts(&pool, reg.job_id()).await;
    for (prepared, original) in complete {
        let repeated = prepare_comparison_tuning(&reader, &reg, &prepared, 0, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(bytes(&repeated), original);
    }
    assert_eq!(facts(&pool, reg.job_id()).await, cancelled);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    connection.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_tuning_preparation_changed_train_origin_rejects_old_candidate(pool: PgPool) {
    let (store, reg, training, batch) =
        super::comparison_statistics_persistence::ready(&pool).await;
    publish(&store, &reg, &training, &batch).await;
    let prepared = prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, 0, &|| Ok(()))
        .await
        .unwrap();
    sqlx::query("ALTER TABLE comparison_training DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_training SET committed_at=committed_at+interval '1 microsecond' WHERE job_id=$1").bind(reg.job_id()).execute(&pool).await.unwrap();
    let refreshed =
        dx::application::comparison_statistics_restoration::restore_comparison_training(
            &store,
            &reg,
            0,
            &|| Ok(()),
        )
        .await
        .unwrap();
    assert_eq!(bytes(refreshed.training()), bytes(&training));
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        prepare_comparison_tuning(&store, &reg, &prepared, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_tuning_preparation_damaged_other_model_missing_batch_and_page_reject(
    pool: PgPool,
) {
    let (store, reg, training, batch) =
        super::comparison_statistics_persistence::ready(&pool).await;
    publish(&store, &reg, &training, &batch).await;
    let prepared = prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, 0, &|| Ok(()))
        .await
        .unwrap();
    sqlx::query("ALTER TABLE comparison_statistics_batch DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_statistics_batch SET content=jsonb_set(content,'{models,B6,statistics,training,sum_y}', '\"9\"'::jsonb) WHERE job_id=$1").bind(reg.job_id()).execute(&pool).await.unwrap();
    let damaged = facts(&pool, reg.job_id()).await;
    assert_eq!(
        prepare_comparison_tuning(&store, &reg, &prepared, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, damaged);
    sqlx::query("DELETE FROM comparison_statistics_batch WHERE job_id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    let missing = facts(&pool, reg.job_id()).await;
    assert_eq!(
        prepare_comparison_tuning(&store, &reg, &prepared, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, missing);
    sqlx::query("ALTER TABLE comparison_input DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM comparison_input WHERE job_id=$1 AND ordinal=0")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    let no_page = facts(&pool, reg.job_id()).await;
    assert_eq!(
        prepare_comparison_tuning(&store, &reg, &prepared, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, no_page);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_tuning_preparation_shared_budget_cancellation_and_foreign_candidate(
    pool: PgPool,
) {
    let (store, reg, training, batch) =
        super::comparison_statistics_persistence::ready(&pool).await;
    publish(&store, &reg, &training, &batch).await;
    let prepared = prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, 0, &|| Ok(()))
        .await
        .unwrap();
    let before = facts(&pool, reg.job_id()).await;
    let calls = AtomicUsize::new(0);
    let original = prepare_comparison_tuning(&store, &reg, &prepared, 0, &|| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })
    .await
    .unwrap();
    let full_calls = calls.load(Ordering::Relaxed);
    assert!(full_calls >= 2);
    for stop in [full_calls / 2, full_calls - 1] {
        calls.store(0, Ordering::Relaxed);
        assert_eq!(
            prepare_comparison_tuning(&store, &reg, &prepared, 0, &|| {
                if calls.fetch_add(1, Ordering::Relaxed) >= stop {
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
        assert_eq!(calls.load(Ordering::Relaxed), stop + 1);
    }
    for reserve in [
        reg.request().rules.maximum_frozen_bytes - 1024,
        usize::MAX,
        reg.request().rules.maximum_frozen_bytes - 4 * 1024 * 1024,
    ] {
        assert_eq!(
            prepare_comparison_tuning(&store, &reg, &prepared, reserve, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    dx::application::comparison_statistics_restoration::restore_comparison_training(
        &store,
        &reg,
        reg.request().rules.maximum_frozen_bytes - 4 * 1024 * 1024,
        &|| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    let mut request = reg.request().clone();
    request.intent_key = "synthetic-tuning-foreign".into();
    let other = store.create_comparison_job(&request).await.unwrap();
    let other = store.comparison_registration(other.id).await.unwrap();
    assert_eq!(
        prepare_comparison_tuning(&store, &other, &prepared, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        original
            .validate_context(&other, &prepared)
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_tuning_preparation_changed_statistics_origin_rejects_old_candidate(
    pool: PgPool,
) {
    use dx::application::comparison_statistics_restoration::{
        restore_comparison_statistics, restore_comparison_training,
    };
    let (store, reg, training, batch) =
        super::comparison_statistics_persistence::ready(&pool).await;
    publish(&store, &reg, &training, &batch).await;
    let prepared = prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, 0, &|| Ok(()))
        .await
        .unwrap();
    let train = restore_comparison_training(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    sqlx::query("ALTER TABLE comparison_statistics_batch DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_statistics_batch SET committed_at=committed_at+interval '1 microsecond' WHERE job_id=$1").bind(reg.job_id()).execute(&pool).await.unwrap();
    let refreshed = restore_comparison_statistics(&store, &reg, &train, 0, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(bytes(refreshed.statistics()), bytes(&batch));
    assert_ne!(refreshed.publication(), &prepared.batches()[0].publication);
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        prepare_comparison_tuning(&store, &reg, &prepared, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
}
