//! Synthetic actual publications and SQL-owned immutable input pages.
use super::*;
use dx::application::{
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_statistics_preparation::{
        PreparedComparisonModelStatistics, prepare_comparison_statistics,
    },
    comparison_training::prepare_comparison_training,
    comparison_work_plan::ComparisonWorkKind,
    error::AppError,
};
use dx::domain::{
    comparison_scaling::ComparisonScaleStatus, research_capabilities::ResearchBaseline,
};
use std::sync::atomic::{AtomicUsize, Ordering};

async fn rows(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT v FROM (SELECT 'intent|'||job_id||'|'||to_jsonb(r)::text AS v FROM comparison_intent r UNION ALL SELECT 'input|'||job_id||'|'||ordinal||'|'||to_jsonb(r)::text FROM comparison_input r UNION ALL SELECT 'job|'||id||'|'||to_jsonb(r)::text FROM m1_job r WHERE kind='research_comparison' UNION ALL SELECT 'original|'||job_id||'|'||to_jsonb(r)::text FROM research_result r) x ORDER BY v")
        .fetch_all(pool).await.unwrap()
}
async fn ready(pool: &PgPool) -> (PgStore, ComparisonRegistration) {
    let (store, request) = super::comparison_registration::ready(pool).await;
    let job = store.create_comparison_job(&request).await.unwrap();
    let reg = store.comparison_registration(job.id).await.unwrap();
    (store, reg)
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_preparation_actual_readonly_repeat_context_and_non_statistics_unit(
    pool: PgPool,
) {
    let (store, reg) = ready(&pool).await;
    let before = rows(&pool).await;
    let legacy = super::research_registration::old_products(&pool).await;
    let training = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    let reader = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let read_store = PgStore::new(reader.clone());
    let mut count = 0;
    for unit in reg.header().plan().units() {
        if let ComparisonWorkKind::Statistics { .. } = &unit.work {
            let a =
                prepare_comparison_statistics(&read_store, &reg, &training, unit.ordinal, &|| {
                    Ok(())
                })
                .await
                .unwrap();
            let b =
                prepare_comparison_statistics(&read_store, &reg, &training, unit.ordinal, &|| {
                    Ok(())
                })
                .await
                .unwrap();
            a.validate_context(&reg, &training).unwrap();
            assert_eq!(a.unit(), unit);
            assert_eq!(
                serde_json::to_vec(&a).unwrap(),
                serde_json::to_vec(&b).unwrap()
            );
            assert_eq!(
                a.models().keys().copied().collect::<Vec<_>>(),
                ResearchBaseline::ALL[1..]
            );
            for result in a.models().values() {
                let PreparedComparisonModelStatistics::Calculated {
                    scale_status,
                    statistics,
                } = result
                else {
                    panic!("empty training is not numeric failure")
                };
                assert!(matches!(
                    scale_status,
                    ComparisonScaleStatus::NoTrainingData | ComparisonScaleStatus::Unsupported
                ));
                assert_eq!(statistics.training().sample_count, 0);
            }
            count += a.samples();
        } else {
            assert_eq!(
                prepare_comparison_statistics(&read_store, &reg, &training, unit.ordinal, &|| Ok(
                    ()
                ))
                .await
                .unwrap_err()
                .code(),
                "context_conflict"
            );
        }
    }
    assert_eq!(count, reg.header().original().counts.registered);
    assert!(count > 0);
    assert_eq!(rows(&pool).await, before);
    assert_eq!(
        super::research_registration::old_products(&pool).await,
        legacy
    );
    let mut request = reg.request().clone();
    request.intent_key = "synthetic-wrong-statistics-train".into();
    let other = store.create_comparison_job(&request).await.unwrap();
    let other = store.comparison_registration(other.id).await.unwrap();
    assert_eq!(
        prepare_comparison_statistics(&store, &other, &training, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    reader.close().await;
}
#[sqlx::test(migrations = "./migrations")]
async fn comparison_statistics_preparation_cancel_and_missing_body_do_not_write_progress(
    pool: PgPool,
) {
    let (store, reg) = ready(&pool).await;
    let training = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    let before = rows(&pool).await;
    for after in [0, 5] {
        let count = AtomicUsize::new(0);
        assert_eq!(
            prepare_comparison_statistics(&store, &reg, &training, 0, &|| {
                if count.fetch_add(1, Ordering::SeqCst) >= after {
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
        assert!(count.load(Ordering::SeqCst) > after);
    }
    assert_eq!(rows(&pool).await, before);
    sqlx::query("ALTER TABLE comparison_input DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM comparison_input WHERE job_id=$1 AND ordinal=0")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    let damaged = rows(&pool).await;
    assert_eq!(
        prepare_comparison_statistics(&store, &reg, &training, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(rows(&pool).await, damaged);
}

// Reuses the original >128-row fixture; never fabricates authoritative page objects.
pub(super) async fn assert_two_pages(
    pool: &PgPool,
    store: &PgStore,
    request: &dx::application::comparison_request::ComparisonRequest,
) {
    let job = store.create_comparison_job(request).await.unwrap();
    let reg = store.comparison_registration(job.id).await.unwrap();
    assert!(reg.header().original().counts.registered > 128);
    let training = prepare_comparison_training(store, &reg, &|| Ok(()))
        .await
        .unwrap();
    let before = rows(pool).await;
    let b0 =
        dx::application::comparison_b0_preparation::prepare_comparison_b0(store, &reg, 0, &|| {
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(
        b0.model().registered_samples(),
        reg.header().original().counts.registered
    );
    assert_eq!(
        serde_json::to_vec(&b0).unwrap(),
        serde_json::to_vec(
            &dx::application::comparison_b0_preparation::prepare_comparison_b0(
                store,
                &reg,
                0,
                &|| Ok(())
            )
            .await
            .unwrap()
        )
        .unwrap()
    );
    let a = prepare_comparison_statistics(store, &reg, &training, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        a.samples(),
        reg.header().original().counts.registered.min(256)
    );
    let b = prepare_comparison_statistics(store, &reg, &training, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&a).unwrap(),
        serde_json::to_vec(&b).unwrap()
    );
    assert_eq!(rows(pool).await, before);
    sqlx::query("ALTER TABLE comparison_input DISABLE TRIGGER USER")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM comparison_input WHERE job_id=$1 AND ordinal=1")
        .bind(reg.job_id())
        .execute(pool)
        .await
        .unwrap();
    let damaged = rows(pool).await;
    assert_eq!(
        dx::application::comparison_b0_preparation::prepare_comparison_b0(store, &reg, 0, &|| Ok(
            ()
        ))
        .await
        .unwrap_err()
        .code(),
        "not_found"
    );
    assert_eq!(
        prepare_comparison_statistics(store, &reg, &training, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(rows(pool).await, damaged);
}
