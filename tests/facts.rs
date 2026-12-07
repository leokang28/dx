mod common;
use dx::{application::ingestion::ingest_one, infrastructure::facts::PgStore};
use sqlx::PgPool;

#[sqlx::test]
async fn concurrent_duplicate_and_parser_upgrade_preserve_original(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let (a, b) = tokio::join!(
        ingest_one(&store, common::news("1")),
        ingest_one(&store, common::news("1"))
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.revision_id, b.revision_id);
    assert_ne!(a.duplicate, b.duplicate);
    let mut next = common::news("1");
    next.parser_version = "test-v2".into();
    assert_ne!(
        ingest_one(&store, next).await.unwrap().revision_id,
        a.revision_id
    );
    let mut conflict = common::news("1");
    conflict.raw_payload.text = "different".into();
    conflict.parser_version = "test-v3".into();
    assert_eq!(
        ingest_one(&store, conflict).await.unwrap_err().code(),
        "revision_conflict"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(DISTINCT source_version_id) FROM fact_version")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM fact_version")
            .fetch_one(&pool)
            .await
            .unwrap(),
        2
    );
    assert!(
        sqlx::query("DELETE FROM fact_version")
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("UPDATE fact_version SET raw_payload='overwritten'")
            .execute(&pool)
            .await
            .is_err()
    );
}
