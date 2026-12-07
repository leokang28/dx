mod common;
use dx::{application::ingestion::*, infrastructure::facts::PgStore};
use sqlx::PgPool;
fn page() -> ImportPage {
    ImportPage {
        coverage_limitation: None,
        observed_at: Some("2026-01-06T00:00:00Z".parse().unwrap()),
        collection_error: None,
        source: "TEST.news".into(),
        cursor: None,
        next_cursor: None,
        exhausted: true,
        coverage_start: "2026-01-01T00:00:00Z".parse().unwrap(),
        coverage_end: "2026-01-06T00:00:00Z".parse().unwrap(),
        records: vec![serde_json::to_value(common::news("1")).unwrap()],
    }
}

#[sqlx::test]
async fn malformed_precision_and_naive_time_are_quarantined_with_field_codes(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let mut p = page();
    p.source = "TEST.market".into();
    let mut numeric = serde_json::to_value(common::bar("2026-01-05")).unwrap();
    numeric["payload"]["open"] = "0.00000000001".into();
    let mut time = serde_json::to_value(common::bar("2026-01-05")).unwrap();
    time["payload"]["interval_start"] = "2026-01-05T09:30:00".into();
    p.records = vec![numeric, time];
    let result = ingest_page(&store, p).await.unwrap();
    assert_eq!(result.quarantined, 2);
    assert_eq!(result.accepted, 0);
    assert_eq!(result.errors[0].code, "invalid_decimal");
    assert_eq!(result.errors[0].field, "/payload/open");
    assert_eq!(result.errors[1].code, "invalid_timestamp");
    assert_eq!(result.status, "partial");
}
#[sqlx::test]
async fn duplicate_partial_and_cursor_audit(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    assert_eq!(ingest_page(&store, page()).await.unwrap().accepted, 1);
    assert_eq!(ingest_page(&store, page()).await.unwrap().duplicate, 1);
    let mut p = page();
    p.records.push(serde_json::json!({"broken":true}));
    let result = ingest_page(&store, p).await.unwrap();
    assert_eq!(result.status, "partial");
    assert_eq!(result.quarantined, 1);
    assert_eq!(result.duplicate, 1);
    let mut p = page();
    p.cursor = Some(Cursor {
        sequence: 1,
        key: "x".into(),
    });
    p.next_cursor = p.cursor.clone();
    p.exhausted = false;
    let result = ingest_page(&store, p).await.unwrap();
    assert_eq!(result.status, "failed");
    assert_eq!(result.errors[0].code, "non_advancing_cursor");
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT coalesce(sum(cardinality(revision_ids)),0) FROM ingestion_batch"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        3
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT coalesce(sum(jsonb_array_length(quarantine_items)),0) FROM ingestion_batch"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    assert_eq!(
        ingest_page(&PgStore::new(pool), page())
            .await
            .unwrap()
            .quarantined,
        1
    );
}
