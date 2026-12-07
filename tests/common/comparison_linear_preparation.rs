//! Synthetic M0-M4 publications in disposable databases; no fabricated authority.
use super::*;
use dx::{
    application::{
        comparison_linear_preparation::{ComparisonCandidateResult, prepare_comparison_candidates},
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_statistics_persistence::ComparisonStatisticsRepository,
        comparison_statistics_preparation::{
            PreparedComparisonModelStatistics, PreparedComparisonStatistics,
        },
        comparison_training::{ComparisonTraining, ComparisonTrainingScale},
        error::AppError,
    },
    domain::{
        comparison_linear::{
            ComparisonCandidateSelection, fit_b1_candidates, fit_b2_candidates, fit_b3_candidates,
            fit_b4_candidates, fit_b5_candidates, fit_b6_candidates,
        },
        comparison_models::comparison_model_schema,
        comparison_statistics::{ComparisonStatisticsBuilder, ComparisonStatisticsContext},
        research_capabilities::ResearchBaseline,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn bytes(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}
pub(super) async fn facts(pool: &PgPool, id: Uuid) -> Vec<String> {
    sqlx::query_scalar("SELECT v FROM (SELECT 'job|'||to_jsonb(j)::text AS v FROM m1_job j WHERE id=$1 UNION ALL SELECT 'attempt|'||to_jsonb(a)::text FROM m1_attempt a WHERE job_id=$1 UNION ALL SELECT 'input|'||to_jsonb(i)::text FROM comparison_input i WHERE job_id=$1 UNION ALL SELECT 'train|'||to_jsonb(t)::text FROM comparison_training t WHERE job_id=$1 UNION ALL SELECT 'batch|'||to_jsonb(b)::text FROM comparison_statistics_batch b WHERE job_id=$1 UNION ALL SELECT 'receipt|'||to_jsonb(u)::text FROM m1_committed_unit u WHERE job_id=$1) x ORDER BY v")
        .bind(id).fetch_all(pool).await.unwrap()
}
pub(super) async fn publish(
    store: &PgStore,
    reg: &ComparisonRegistration,
    training: &ComparisonTraining,
    statistics: &PreparedComparisonStatistics,
) {
    let lease = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    store
        .commit_comparison_statistics(&lease, reg, training, statistics)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
}
fn reference(
    reg: &ComparisonRegistration,
    training: &ComparisonTraining,
    statistics: &PreparedComparisonStatistics,
    baseline: ResearchBaseline,
) -> ComparisonCandidateResult {
    let original = reg.header().original();
    let schema = comparison_model_schema(&original.capabilities, &reg.request().rules).unwrap();
    let ComparisonTrainingScale::Calculated { scaler } = &training.scales()[&baseline] else {
        panic!("fixture requires calculated original scaling")
    };
    let context = ComparisonStatisticsContext {
        schema: &schema,
        scaler,
        target: &original.configuration.target,
        expected_samples: original.counts.registered,
        rules: &reg.request().rules,
    };
    let mut aggregate = ComparisonStatisticsBuilder::new(context).unwrap();
    let PreparedComparisonModelStatistics::Calculated { statistics, .. } =
        &statistics.models()[&baseline]
    else {
        panic!("fixture requires complete original statistics")
    };
    aggregate.accept(statistics).unwrap();
    let statistics = aggregate.finish().unwrap();
    let candidates = match baseline {
        ResearchBaseline::B1 => fit_b1_candidates(&original.capabilities, context, &statistics),
        ResearchBaseline::B2 => fit_b2_candidates(&original.capabilities, context, &statistics),
        ResearchBaseline::B3 => fit_b3_candidates(&original.capabilities, context, &statistics),
        ResearchBaseline::B4 => fit_b4_candidates(&original.capabilities, context, &statistics),
        ResearchBaseline::B5 => fit_b5_candidates(&original.capabilities, context, &statistics),
        ResearchBaseline::B6 => fit_b6_candidates(&original.capabilities, context, &statistics),
        ResearchBaseline::B0 => unreachable!(),
    }
    .unwrap();
    ComparisonCandidateResult::Calculated {
        statistics: Box::new(statistics),
        candidates: Box::new(candidates),
    }
}

pub(super) async fn assert_empty(store: &PgStore, reg: &ComparisonRegistration) {
    for baseline in ResearchBaseline::ALL[1..].iter().copied() {
        let prepared = prepare_comparison_candidates(store, reg, baseline, 0, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(prepared.registered_samples(), 0);
        assert!(prepared.batches().is_empty());
        assert!(serde_json::to_value(&prepared).unwrap()["training_publication"].is_null());
        let ComparisonCandidateResult::Calculated {
            statistics,
            candidates,
        } = prepared.result()
        else {
            panic!("empty input is not numerical failure")
        };
        assert_eq!(candidates.registered_samples(), 0);
        assert_eq!(candidates.candidates().len(), 3);
        assert_eq!(
            candidates.selection(),
            ComparisonCandidateSelection::NotSelected
        );
        assert_eq!(statistics.training().sample_count, 0);
        assert_eq!(statistics.tuning().sample_count, 0);
        prepared.validate_registration(reg).unwrap();
        super::comparison_tuning_preparation::assert_empty(store, reg, &prepared).await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_linear_preparation_full_original_candidates_repeat_readonly_after_cancel(
    pool: PgPool,
) {
    let (store, reg, training, statistics) =
        super::comparison_statistics_persistence::ready(&pool).await;
    publish(&store, &reg, &training, &statistics).await;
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
    let mut complete = Vec::new();
    for baseline in ResearchBaseline::ALL[1..].iter().copied() {
        let prepared = prepare_comparison_candidates(&reader, &reg, baseline, 1024, &|| Ok(()))
            .await
            .unwrap();
        prepared.validate_registration(&reg).unwrap();
        assert_eq!(
            bytes(prepared.result()),
            bytes(&reference(&reg, &training, &statistics, baseline))
        );
        assert_eq!(
            prepared.registered_samples(),
            reg.header().original().counts.registered
        );
        assert!(prepared.registered_samples() > 0);
        assert_eq!(prepared.batches().len(), 1);
        assert_eq!(prepared.batches()[0].samples, prepared.registered_samples());
        assert_eq!(prepared.batches()[0].publication.generation(), 1);
        assert_eq!(prepared.training_hash(), training.content_hash());
        complete.push(bytes(&prepared));
    }
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let cancelled = facts(&pool, reg.job_id()).await;
    for (baseline, original) in ResearchBaseline::ALL[1..].iter().copied().zip(complete) {
        let repeated = prepare_comparison_candidates(&reader, &reg, baseline, 0, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(bytes(&repeated), original);
    }
    assert_eq!(facts(&pool, reg.job_id()).await, cancelled);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    connection.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_linear_preparation_unpublished_and_damaged_other_model_are_not_empty(
    pool: PgPool,
) {
    let (store, reg, training, statistics) =
        super::comparison_statistics_persistence::ready(&pool).await;
    let before = facts(&pool, reg.job_id()).await;
    assert_eq!(
        prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    publish(&store, &reg, &training, &statistics).await;
    sqlx::query("ALTER TABLE comparison_statistics_batch DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    // Selected B1 must still verify the complete physical six-model publication.
    sqlx::query("UPDATE comparison_statistics_batch SET content=jsonb_set(content,'{models,B6,statistics,training,sum_y}', '\"9\"'::jsonb) WHERE job_id=$1").bind(reg.job_id()).execute(&pool).await.unwrap();
    let damaged = facts(&pool, reg.job_id()).await;
    assert_eq!(
        prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, 0, &|| Ok(()))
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
        prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, missing);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_linear_preparation_budget_cancellation_and_foreign_registration_keep_facts(
    pool: PgPool,
) {
    let (store, reg, training, statistics) =
        super::comparison_statistics_persistence::ready(&pool).await;
    publish(&store, &reg, &training, &statistics).await;
    let before = facts(&pool, reg.job_id()).await;
    let calls = AtomicUsize::new(0);
    let prepared = prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, 0, &|| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })
    .await
    .unwrap();
    let full_calls = calls.load(Ordering::Relaxed);
    assert!(full_calls >= 2);
    // Cancel halfway and at the last cooperative check; the number of checks
    // itself is not a business contract and depends on original input size.
    for stop in [full_calls / 2, full_calls - 1] {
        calls.store(0, Ordering::Relaxed);
        assert_eq!(
            prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, 0, &|| {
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
    for reserve in [reg.request().rules.maximum_frozen_bytes - 1024, usize::MAX] {
        assert_eq!(
            prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, reserve, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    assert_eq!(
        prepare_comparison_candidates(&store, &reg, ResearchBaseline::B0, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    // Train alone fits, but adding aggregate/solver workspace must share the
    // same bound rather than acquiring an independent full-size allowance.
    let reserve = reg.request().rules.maximum_frozen_bytes - 8 * 1024 * 1024;
    dx::application::comparison_statistics_restoration::restore_comparison_training(
        &store,
        &reg,
        reserve,
        &|| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(
        prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, reserve, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    let mut other = reg.request().clone();
    other.intent_key = "synthetic-linear-other".into();
    let other_job = store.create_comparison_job(&other).await.unwrap();
    let other_reg = store.comparison_registration(other_job.id).await.unwrap();
    assert_eq!(
        prepared
            .validate_registration(&other_reg)
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}
