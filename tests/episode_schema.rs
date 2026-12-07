//! Additive episode schema checks run only in SQLx's disposable test databases.
use dx::infrastructure::database::MIGRATOR;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test]
async fn episode_schema_installs_and_repeats_without_replacing_prior_tables(pool: PgPool) {
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(database.starts_with("_sqlx_test_"));
    let before: Vec<(String, i64)> = sqlx::query_as(
        "SELECT c.relname,c.oid::bigint FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relname IN ('candidate_report','theme_evidence_run','theme_member_run') ORDER BY c.relname",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(before.len(), 3);
    MIGRATOR.run(&pool).await.unwrap();
    MIGRATOR.run(&pool).await.unwrap();
    let after: Vec<(String, i64)> = sqlx::query_as(
        "SELECT c.relname,c.oid::bigint FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relname IN ('candidate_report','theme_evidence_run','theme_member_run') ORDER BY c.relname",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(before, after);
    let tables: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.tables WHERE table_schema='public' AND table_name IN ('episode_intent','episode_run','episode_snapshot','episode_source_observation','episode_relation','episode_frontier','episode_expiry')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(tables, 7);
}

#[sqlx::test]
async fn episode_intent_without_sealed_source_is_rejected(pool: PgPool) {
    let result = sqlx::query(
        "INSERT INTO episode_intent(job_id,source_run_id,business_hash,payload,frozen_input,input_hash) VALUES($1,$2,repeat('a',64),'{}','{}',repeat('b',64))",
    )
    .bind(Uuid::from_u128(100))
    .bind(Uuid::from_u128(101))
    .execute(&pool)
    .await;
    let error = result.unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM episode_intent")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}
