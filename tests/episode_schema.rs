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
        "SELECT count(*) FROM information_schema.tables WHERE table_schema='public' AND table_name IN ('episode_run','episode_snapshot','episode_relation')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(tables, 3);
}

#[sqlx::test]
async fn episode_intent_without_sealed_source_is_rejected(pool: PgPool) {
    let result = sqlx::query(
        "INSERT INTO episode_run(id,chain_id,source_run_id,input_manifest_id,as_of,session_date,sequence,policy_hash,build_fingerprint,rule_hash,input_hash,prepared_hash,expected_snapshots,expected_relations,expected_frontier,expected_expiries) VALUES($1,repeat('a',64),$2,$2,'2026-10-08T08:00:00Z','2026-10-08',0,repeat('b',64),repeat('c',64),repeat('d',64),repeat('e',64),repeat('f',64),0,0,0,0)",
    )
    .bind(Uuid::from_u128(100))
    .bind(Uuid::from_u128(101))
    .execute(&pool)
    .await;
    let error = result.unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23503")
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM episode_run")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}
