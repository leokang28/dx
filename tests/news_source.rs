use dx::{
    application::ingestion::ingest_page,
    infrastructure::{facts::PgStore, news_source::*, source_database::connect_readonly},
};
use sqlx::PgPool;

#[sqlx::test]
async fn final_contract_appends_parser_interpretation_and_preserves_first_capture(pool: PgPool) {
    use dx::{
        application::ingestion::ingest_one,
        domain::{record::Payload, time::TimeEvidence},
    };
    let raw=serde_json::json!({"id":1,"public_id":"TEST.final","source":"TEST.provider","source_item_id":"TEST.final","title":"Final fixture","content":"Final body","source_url":null,"published_at":"2020-01-01T00:00:00Z","source_modified_at":null,"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z","content_hash":"fixture","change_sequence":1,"first_sequence":1}).to_string();
    let final_record = normalize_current(&raw, "2026-01-01T00:00:00Z".parse().unwrap()).unwrap();
    let mut legacy = final_record.clone();
    legacy.parser_version = "news-current-row-v1".into();
    legacy.times.version_published_at = TimeEvidence::Unverified {
        at: "2020-01-01T00:00:00Z".parse().unwrap(),
        reason: "legacy unverified publication".into(),
    };
    let Payload::News(news) = &mut legacy.fact else {
        panic!()
    };
    news.original_published_at = legacy.times.version_published_at.clone();
    let store = PgStore::new(pool.clone());
    let old = ingest_one(&store, legacy).await.unwrap();
    let before: (String, serde_json::Value, chrono::DateTime<chrono::Utc>) = sqlx::query_as(
        "SELECT content_hash,normalized_evidence,ingested_at FROM fact_version WHERE id=$1",
    )
    .bind(old.revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let new = ingest_one(&store, final_record.clone()).await.unwrap();
    assert_ne!(new.revision_id, old.revision_id);
    assert!(ingest_one(&store, final_record).await.unwrap().duplicate);
    let after: (String, serde_json::Value, chrono::DateTime<chrono::Utc>) = sqlx::query_as(
        "SELECT content_hash,normalized_evidence,ingested_at FROM fact_version WHERE id=$1",
    )
    .bind(old.revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(before, after);
    let new_time: (bool, chrono::DateTime<chrono::Utc>) =
        sqlx::query_as("SELECT publication_trusted,ingested_at FROM fact_version WHERE id=$1")
            .bind(new.revision_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(new_time.0);
    assert_eq!(new_time.1, before.2);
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
}

#[sqlx::test]
async fn final_news_is_readonly_resumable_and_late_articles_are_found_by_window_rescan(
    pool: PgPool,
) {
    sqlx::raw_sql("CREATE TABLE news_article(id bigint PRIMARY KEY, public_id text NOT NULL, source text NOT NULL, source_item_id text NOT NULL,title text NOT NULL,content text,source_url text,published_at timestamptz NOT NULL,source_modified_at timestamptz,created_at timestamptz NOT NULL,updated_at timestamptz NOT NULL,content_hash text NOT NULL,change_sequence bigint NOT NULL,first_sequence bigint NOT NULL); INSERT INTO news_article VALUES (1,'a','TEST.provider','TEST.a','Synthetic title','Synthetic body',NULL,'2026-01-05 01:00Z',NULL,'2026-01-06 01:00Z','2026-01-06 01:00Z','fixture-hash-a',5,5),(2,'b','TEST.provider','TEST.b','Synthetic second','Synthetic body',NULL,'2026-01-05 01:00Z',NULL,'2026-01-06 01:00Z','2026-01-06 01:00Z','fixture-hash-b',5,5);").execute(&pool).await.unwrap();
    let source = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SHOW default_transaction_read_only")
            .fetch_one(&source)
            .await
            .unwrap(),
        "on"
    );
    assert!(
        sqlx::query("DELETE FROM news_article")
            .execute(&source)
            .await
            .is_err()
    );
    let window = NewsWindow {
        start: "2026-01-05T00:00:00Z".parse().unwrap(),
        end: "2026-01-06T00:00:00Z".parse().unwrap(),
        limit: 1,
        after: None,
    };
    let page = fetch_page(&source, &window).await.unwrap();
    assert!(!page.exhausted);
    assert_eq!(page.next_cursor.as_ref().unwrap().key, "a");
    let store = PgStore::new(pool.clone());
    let first = ingest_page(&store, page).await.unwrap();
    let duplicate = ingest_page(&store, fetch_page(&source, &window).await.unwrap())
        .await
        .unwrap();
    assert_eq!(first.accepted, 1);
    let publication: (
        bool,
        bool,
        chrono::DateTime<chrono::Utc>,
        chrono::DateTime<chrono::Utc>,
    ) = sqlx::query_as(
        "SELECT publication_trusted,first_seen_trusted,version_published_at,ingested_at
             FROM fact_version WHERE id=$1",
    )
    .bind(first.revision_ids[0])
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(publication.0);
    assert!(!publication.1);
    assert_eq!(publication.2, window.start + chrono::Duration::hours(1));
    assert!(publication.3 > publication.2);
    assert_eq!(duplicate.duplicate, 1);
    assert_eq!(duplicate.revision_ids, first.revision_ids);
    let mut next = window.clone();
    next.after = resume_cursor(&store, first.batch_id, &next).await.unwrap();
    let second = fetch_page(&source, &next).await.unwrap();
    assert!(second.exhausted);
    assert_eq!(second.next_cursor.as_ref().unwrap().key, "b");
    let second = ingest_page(&store, second).await.unwrap();
    assert_eq!(second.status, "partial");
    assert_eq!(
        second.coverage_limitation.as_deref(),
        Some(COVERAGE_LIMITATION)
    );
    let mut empty = window.clone();
    empty.start = window.end;
    empty.end = "2026-01-07T00:00:00Z".parse().unwrap();
    assert!(resume_cursor(&store, first.batch_id, &empty).await.is_err());
    let empty = ingest_page(&store, fetch_page(&source, &empty).await.unwrap())
        .await
        .unwrap();
    assert_eq!(empty.accepted, 0);
    assert_eq!(empty.status, "partial");
    assert!(empty.exhausted);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM news_article")
            .fetch_one(&pool)
            .await
            .unwrap(),
        2
    );
    source.close().await;
    assert_eq!(
        fetch_page(&source, &window).await.unwrap_err().code(),
        "storage_unavailable"
    );
    // A failed fetch cannot advance the durable cursor. Reopen the connection
    // and resume from its batch, as a restarted CLI process does.
    let mut failed_page = next.empty_page();
    failed_page.collection_error = Some("transport".into());
    let failed = ingest_page(&store, failed_page).await.unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.checkpoint, next.after);
    next.after = resume_cursor(&store, failed.batch_id, &next).await.unwrap();
    let reopened = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    let resumed = ingest_page(&store, fetch_page(&reopened, &next).await.unwrap())
        .await
        .unwrap();
    assert_eq!(resumed.duplicate, 1);
    assert_eq!(resumed.revision_ids, second.revision_ids);
    // Final articles may be backfilled with an earlier publication time.
    // Re-scan the declared window without a cursor; existing rows remain deduped.
    sqlx::query("INSERT INTO news_article VALUES (3,'late','TEST.provider','TEST.late','Synthetic late article','Final body',NULL,'2026-01-05 00:30Z',NULL,'2026-01-07 01:00Z','2026-01-07 01:00Z','late-hash',6,6)").execute(&pool).await.unwrap();
    let late = ingest_page(&store, fetch_page(&reopened, &window).await.unwrap())
        .await
        .unwrap();
    assert_eq!(late.accepted, 1);
    assert_eq!(late.checkpoint.as_ref().unwrap().key, "late");
    let mut rescan = window.clone();
    rescan.after = resume_cursor(&store, late.batch_id, &rescan).await.unwrap();
    let reused = ingest_page(&store, fetch_page(&reopened, &rescan).await.unwrap())
        .await
        .unwrap();
    assert_eq!(reused.duplicate, 1);
    assert_eq!(reused.revision_ids, first.revision_ids);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(DISTINCT source_version_id) FROM fact_version WHERE source='news.postgres'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        3
    );
    reopened.close().await;
}
