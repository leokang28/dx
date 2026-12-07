use dx::{
    domain::news_input::*,
    infrastructure::{direct_news::*, source_database::connect_readonly},
};
use sqlx::PgPool;
use std::time::Duration;

fn request() -> NewsReadRequest {
    NewsReadRequest {
        from: "2026-11-16T00:00:00Z".parse().unwrap(),
        to: "2026-11-17T00:00:00Z".parse().unwrap(),
        as_of: "2026-11-17T00:00:00Z".parse().unwrap(),
    }
}
async fn fixture(pool: &PgPool) {
    sqlx::raw_sql("CREATE TABLE news_article(public_id text PRIMARY KEY,source text,source_item_id text,published_at timestamptz,title text,content text,source_url text,score integer,updated_at timestamptz); INSERT INTO news_article(public_id,source,source_item_id,published_at,title,content) VALUES ('a','provider','a','2026-11-16 01:00Z','订单1亿元','不是2亿元'),('b','provider','b','2026-11-16 01:00Z','无正文',NULL),('c','provider','c','2026-11-16 02:00Z',NULL,'缺标题'),('outside','provider','o','2026-11-17 00:00Z','边界之外','正文')").execute(pool).await.unwrap();
}
#[sqlx::test]
async fn final_business_projection_pages_quality_and_metadata_independence(pool: PgPool) {
    fixture(&pool).await;
    let source = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    assert!(
        sqlx::query("DELETE FROM news_article")
            .execute(&source)
            .await
            .is_err()
    );
    let before = chrono::Utc::now();
    let read = read_with_budget(
        &source,
        &request(),
        NewsBudget {
            page_size: 1,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        (
            read.summary.scanned,
            read.summary.accepted,
            read.summary.rejected,
            read.summary.title_only,
            read.summary.pages
        ),
        (3, 2, 1, 1, 4)
    );
    assert!(read.summary.first_read_at.timestamp_micros() >= before.timestamp_micros());
    assert_eq!(read.rejected[0].error.field, "title");
    sqlx::query("UPDATE news_article SET score=99,updated_at=clock_timestamp()")
        .execute(&pool)
        .await
        .unwrap();
    let repeated = read_window(&source, &request()).await.unwrap();
    assert_eq!(read.summary.content_hash, repeated.summary.content_hash);
    sqlx::query("UPDATE news_article SET content='不是3亿元' WHERE public_id='a'")
        .execute(&pool)
        .await
        .unwrap();
    assert_ne!(
        read.summary.content_hash,
        read_window(&source, &request())
            .await
            .unwrap()
            .summary
            .content_hash
    );
    let mut empty = request();
    empty.to = empty.from + chrono::Duration::minutes(1);
    assert_eq!(
        read_window(&source, &empty).await.unwrap().summary.scanned,
        0
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM source_fact_version")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    source.close().await;
}
#[sqlx::test]
async fn limits_identity_and_source_failure_never_return_empty_success(pool: PgPool) {
    fixture(&pool).await;
    for budget in [
        NewsBudget {
            max_rows: 2,
            ..Default::default()
        },
        NewsBudget {
            max_bytes: 1,
            ..Default::default()
        },
    ] {
        assert_eq!(
            read_with_budget(&pool, &request(), budget)
                .await
                .err()
                .unwrap()
                .code(),
            "capacity_exceeded"
        );
    }
    assert_eq!(
        read_with_budget(
            &pool,
            &request(),
            NewsBudget {
                timeout: Duration::from_nanos(1),
                ..Default::default()
            }
        )
        .await
        .err()
        .unwrap()
        .code(),
        "work_timeout"
    );
    sqlx::query("UPDATE news_article SET content=repeat('X',1048577) WHERE public_id='a'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        read_window(&pool, &request()).await.err().unwrap().code(),
        "capacity_exceeded"
    );
    sqlx::raw_sql("DELETE FROM news_article WHERE public_id='a'; UPDATE news_article SET public_id='' WHERE public_id='b'").execute(&pool).await.unwrap();
    assert_eq!(
        read_window(&pool, &request()).await.err().unwrap().code(),
        "invalid_schema"
    );
    sqlx::query("DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        read_window(&pool, &request()).await.err().unwrap().code(),
        "storage_unavailable"
    );
}
#[sqlx::test]
async fn news_snapshot_excludes_late_insert_across_pages(pool: PgPool) {
    fixture(&pool).await;
    sqlx::raw_sql("ALTER TABLE news_article RENAME TO source_articles; CREATE FUNCTION guarded_title(value text) RETURNS text LANGUAGE plpgsql VOLATILE AS $$ BEGIN PERFORM pg_advisory_xact_lock(71422); RETURN value; END $$; CREATE VIEW news_article AS SELECT public_id,source,source_item_id,published_at,CASE WHEN public_id='b' THEN guarded_title(title) ELSE title END AS title,content,source_url FROM source_articles").execute(&pool).await.unwrap();
    let mut writer = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(71422)")
        .execute(&mut *writer)
        .await
        .unwrap();
    let source = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    let reader = tokio::spawn(async move {
        let result = read_with_budget(
            &source,
            &request(),
            NewsBudget {
                page_size: 1,
                ..Default::default()
            },
        )
        .await;
        source.close().await;
        result
    });
    tokio::time::timeout(Duration::from_secs(3),async {loop {let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_locks WHERE locktype='advisory' AND objid=71422 AND NOT granted AND database=(SELECT oid FROM pg_database WHERE datname=current_database()))").fetch_one(&pool).await.unwrap();if waiting {break;}tokio::time::sleep(Duration::from_millis(5)).await;}}).await.unwrap();
    sqlx::query("INSERT INTO source_articles(public_id,source,source_item_id,published_at,title) VALUES ('late','provider','late','2026-11-16 03:00Z','后来文章')").execute(&mut *writer).await.unwrap();
    writer.commit().await.unwrap();
    assert_eq!(reader.await.unwrap().unwrap().summary.scanned, 3);
    assert_eq!(
        read_window(&pool, &request())
            .await
            .unwrap()
            .summary
            .scanned,
        4
    );
}
