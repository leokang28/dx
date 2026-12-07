//! Synthetic actual M0-M4 publications and real comparison input storage.
use super::*;
use dx::{
    application::{
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_training::{ComparisonTrainingScale, prepare_comparison_training},
    },
    domain::{comparison_scaling::ComparisonScaleStatus, research_capabilities::ResearchBaseline},
};
use std::sync::atomic::{AtomicUsize, Ordering};

async fn ready(pool: &PgPool) -> (PgStore, ComparisonRegistration) {
    let (store, request) = super::comparison_registration::ready(pool).await;
    let job = store.create_comparison_job(&request).await.unwrap();
    let reg = store.comparison_registration(job.id).await.unwrap();
    (store, reg)
}
async fn rows(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar("SELECT v FROM (SELECT 'intent|'||job_id||'|'||to_jsonb(r)::text AS v FROM comparison_intent r UNION ALL SELECT 'input|'||job_id||'|'||ordinal||'|'||to_jsonb(r)::text FROM comparison_input r UNION ALL SELECT 'job|'||id||'|'||to_jsonb(r)::text FROM m1_job r WHERE kind='research_comparison' UNION ALL SELECT 'original|'||job_id||'|'||to_jsonb(r)::text FROM research_result r) x ORDER BY v")
        .fetch_all(pool).await.unwrap()
}
pub(super) async fn assert_empty(store: &PgStore, reg: &ComparisonRegistration) {
    let result = prepare_comparison_training(store, reg, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(result.registered_samples(), 0);
    assert_eq!(
        dx::application::comparison_statistics_preparation::prepare_comparison_statistics(
            store,
            reg,
            &result,
            0,
            &|| Ok(())
        )
        .await
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    assert_eq!(
        result.scales().keys().copied().collect::<Vec<_>>(),
        ResearchBaseline::ALL[1..]
    );
    for scale in result.scales().values() {
        let ComparisonTrainingScale::Calculated { scaler } = scale else {
            panic!("empty is not a numeric failure")
        };
        assert_eq!(scaler.training_samples(), 0);
        assert!(matches!(
            scaler.status(),
            ComparisonScaleStatus::NoTrainingData | ComparisonScaleStatus::Unsupported
        ));
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_training_actual_frozen_pages_repeat_and_bind_original_registration(
    pool: PgPool,
) {
    let (store, reg) = ready(&pool).await;
    let before = rows(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let a = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    a.validate_registration(&reg).unwrap();
    assert_eq!(
        a.registered_samples(),
        reg.header().original().counts.registered
    );
    assert!(a.registered_samples() > 0);
    assert_eq!(
        a.scales().keys().copied().collect::<Vec<_>>(),
        ResearchBaseline::ALL[1..]
    );
    let b = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&a).unwrap(),
        serde_json::to_vec(&b).unwrap()
    );
    assert_eq!(rows(&pool).await, before);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    let mut other = reg.request().clone();
    other.intent_key = "synthetic-other-training-context".into();
    let job = store.create_comparison_job(&other).await.unwrap();
    let other = store.comparison_registration(job.id).await.unwrap();
    assert_eq!(
        a.validate_registration(&other).unwrap_err().code(),
        "context_conflict"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_training_shared_read_reservation_and_mid_preparation_cancel_keep_rows(
    pool: PgPool,
) {
    let (store, reg) = ready(&pool).await;
    let before = rows(&pool).await;
    let maximum = reg.request().rules.maximum_frozen_bytes;
    for reserved in [maximum, usize::MAX] {
        assert_eq!(
            store
                .comparison_input_page_reserved(&reg, 0, reserved)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let plain = store.comparison_input_page(&reg, 0).await.unwrap();
    let held = store
        .comparison_input_page_reserved(&reg, 0, 1024)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&plain).unwrap(),
        serde_json::to_vec(&held).unwrap()
    );
    let calls = AtomicUsize::new(0);
    assert_eq!(
        prepare_comparison_training(&store, &reg, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) >= 7 {
                Err(dx::application::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .await
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert!(calls.load(Ordering::SeqCst) > 7);
    assert_eq!(
        prepare_comparison_training(&store, &reg, &|| Err(
            dx::application::error::AppError::WorkTimeout
        ))
        .await
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert_eq!(rows(&pool).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_training_missing_frozen_page_cannot_return_partial_scales(pool: PgPool) {
    let (store, reg) = ready(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    sqlx::query("ALTER TABLE comparison_input DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM comparison_input WHERE job_id=$1 AND ordinal=0")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        prepare_comparison_training(&store, &reg, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT checkpoint FROM m1_job WHERE id=$1")
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}
