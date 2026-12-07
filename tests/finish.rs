mod common;
use dx::{application::replay::*, infrastructure::facts::PgStore};
use sqlx::PgPool;
#[sqlx::test]
async fn successful_empty_input_and_unknown_quality_are_not_execution_failure(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "empty-success").await;
    let lease = store.claim().await.unwrap().unwrap();
    assert_eq!(
        store.finish(&lease).await.unwrap_err().code(),
        "invalid_checkpoint"
    );
    process_tick(&store, &lease).await.unwrap();
    let finished = store.finish(&lease).await.unwrap();
    assert_eq!(finished.state, "succeeded");
    assert_eq!(finished.empty_result, Some(true));
    assert_eq!(finished.quality_summary.unwrap()["quality"]["unknown"], 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='input_snapshot'",
        )
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    assert_eq!(
        store.cancel(job.id, lease.generation).await.unwrap().state,
        "succeeded"
    );
}
#[sqlx::test]
async fn cancel_and_finalization_have_one_terminal_outcome(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "finish-cancel-race").await;
    let lease = store.claim().await.unwrap().unwrap();
    process_tick(&store, &lease).await.unwrap();
    let (cancel, finish) =
        tokio::join!(store.cancel(job.id, lease.generation), store.finish(&lease));
    let cancel = cancel.unwrap();
    let persisted = store.job(job.id).await.unwrap();
    assert_eq!(cancel.state, persisted.state);
    assert!(matches!(
        persisted.state.as_str(),
        "succeeded" | "cancelled"
    ));
    assert_eq!(finish.is_ok(), persisted.state == "succeeded");
    let outcome: String = sqlx::query_scalar("SELECT outcome FROM job_attempt WHERE job_id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(outcome, persisted.state);
}
