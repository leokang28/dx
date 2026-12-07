mod common;
use dx::{
    application::ingestion::ingest_one, domain::record::Operation, infrastructure::facts::PgStore,
};
use sqlx::PgPool;
#[sqlx::test]
async fn corrections_and_retraction_keep_original_body(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let original = ingest_one(&store, common::news("1")).await.unwrap();
    ingest_one(&store, common::news("2")).await.unwrap();
    let mut retract = common::news("3");
    retract.operation = Operation::Retract;
    retract.retraction_reason = Some("TEST.retraction evidence".into());
    ingest_one(&store, retract).await.unwrap();
    let body: String = sqlx::query_scalar(
        "SELECT normalized_evidence#>>'{payload,body}' FROM fact_version WHERE id=$1",
    )
    .bind(original.revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(body, "body 1");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM fact_version WHERE fact_kind='news'")
            .fetch_one(&pool)
            .await
            .unwrap(),
        3
    );
    assert!(
        sqlx::query("UPDATE fact_version SET raw_payload='changed'")
            .execute(&pool)
            .await
            .is_err()
    );
}
