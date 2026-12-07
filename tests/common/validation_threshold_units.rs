//! One focused physical boundary test; numerical/error combinations stay in unit tests.
use super::*;
use dx::application::{
    comparison_queries::{ComparisonQueryRepository, ComparisonViewRequest},
    comparison_runs::ComparisonRepository,
};

#[sqlx::test(migrations = "./migrations")]
async fn threshold_preparation_zero_units_bind_actual_publication_and_release_failed_reads(
    pool: PgPool,
) {
    let owned = pool.clone();
    let (store, id) = tokio::spawn(async move {
        let (store, original) = super::comparison_model_persistence::empty_source(&owned).await;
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
    let view = store
        .comparison_view(&ComparisonViewRequest {
            job_id: id,
            read_as_of: chrono::DateTime::from_timestamp_micros(
                chrono::Utc::now().timestamp_micros(),
            )
            .unwrap(),
            through_units: None,
        })
        .await
        .unwrap();
    let mut request = super::validation_planning_inventory::protocol(
        &super::validation_threshold::manifest(&view),
    );
    request.intent_key = "synthetic-threshold-unit-preparation-zero".into();
    request.retry.unit_timeout_seconds = 300;
    request.retry.progress_timeout_seconds = 300;
    let request = request.normalized().unwrap();
    drop(view);
    Box::pin(super::validation_statistics_recovery::verify_threshold_units(&pool, &request)).await;
}
