use dx::{
    application::ingestion::ingest_page,
    domain::record::{NormalizedRecord, Payload},
    infrastructure::{facts::PgStore, security_source::*, source_database::connect_readonly},
};
use sqlx::PgPool;

#[sqlx::test]
async fn current_security_source_keeps_unknowns_and_resumes_without_backdating(pool: PgPool) {
    sqlx::raw_sql("CREATE TABLE stock_info(code text PRIMARY KEY,name text,symbol text,exchange text,type text,industry text,status text,list_date date,delist_date date,updated_at timestamptz); INSERT INTO stock_info VALUES ('000001.SZ','Synthetic','test','SZ','Stock','test','在市','1991-04-03',NULL,'2026-01-01Z'),('600000.SH','Synthetic','test','SH','Stock','test','*ST','1999-11-10',NULL,'2026-01-01Z')")
        .execute(&pool).await.unwrap();
    let source = connect_readonly((*pool.connect_options()).clone())
        .await
        .unwrap();
    assert!(
        sqlx::query("DELETE FROM stock_info")
            .execute(&source)
            .await
            .is_err()
    );
    let mut request = SecurityPage {
        limit: 1,
        after: None,
        capture_day: chrono::Utc::now().date_naive(),
    };
    let page = fetch_page(&source, &request).await.unwrap();
    assert!(!page.exhausted);
    let record: NormalizedRecord = serde_json::from_value(page.records[0].clone()).unwrap();
    assert!(record.validity_from_capture);
    let Payload::Security(security) = record.fact else {
        panic!()
    };
    assert_eq!(security.listed, Some(true));
    assert_eq!(security.st, None);
    assert_eq!(security.suspended, None);
    let store = PgStore::new(pool.clone());
    let first = ingest_page(&store, page).await.unwrap();
    assert_eq!(first.accepted, 1);
    assert_eq!(first.status, "partial");
    let duplicate = ingest_page(&store, fetch_page(&source, &request).await.unwrap())
        .await
        .unwrap();
    assert_eq!(duplicate.duplicate, 1);
    assert_eq!(duplicate.revision_ids, first.revision_ids);
    resume(&store, first.batch_id, &mut request).await.unwrap();
    let next = fetch_page(&source, &request).await.unwrap();
    assert!(next.exhausted);
    let record: NormalizedRecord = serde_json::from_value(next.records[0].clone()).unwrap();
    let Payload::Security(security) = record.fact else {
        panic!()
    };
    assert_eq!(security.exchange, "SSE");
    assert_eq!(security.st, Some(true));
    let next = ingest_page(&store, next).await.unwrap();
    assert_eq!(next.status, "partial");
    assert_eq!(
        next.coverage_limitation.as_deref(),
        Some(COVERAGE_LIMITATION)
    );
    sqlx::query("UPDATE stock_info SET status='ST' WHERE code='000001.SZ'")
        .execute(&pool)
        .await
        .unwrap();
    request.after = None;
    let changed = ingest_page(&store, fetch_page(&source, &request).await.unwrap())
        .await
        .unwrap();
    assert_eq!(changed.accepted, 1);
    assert_ne!(changed.revision_ids, first.revision_ids);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(DISTINCT source_version_id) FROM fact_version WHERE source='security.postgres'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        3
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM fact_version
             WHERE fact_kind='security'
               AND (normalized_evidence#>>'{payload,validity,valid_from}')::timestamptz=ingested_at"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        3
    );
    source.close().await;
}

#[test]
fn identity_is_explicit_and_unknown_status_is_never_false() {
    assert_eq!(exchange_for_code("920002.BJ").unwrap(), "BSE");
    assert!(exchange_for_code("000001.SH;DELETE").is_err());
    let mut row =
        serde_json::json!({"code":"920002.BJ","exchange":"BJ","type":"Stock","status":null});
    let record = normalize_current(&row.to_string(), chrono::Utc::now()).unwrap();
    let Payload::Security(security) = record.fact else {
        panic!()
    };
    assert_eq!(security.listed, None);
    assert_eq!(security.st, None);
    row["exchange"] = "SH".into();
    assert!(normalize_current(&row.to_string(), chrono::Utc::now()).is_err());
}
