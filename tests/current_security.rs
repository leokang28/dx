mod common;
use dx::{
    application::ingestion::ingest_one,
    domain::{policy::content_hash, record::*},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
#[sqlx::test]
async fn source_current_state_anchors_to_one_capture_under_concurrent_retries(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let mut r = common::news("1");
    r.source = "security.provider".into();
    r.logical_fact_id = "000001.SZ".into();
    r.provenance_kind = Provenance::Source;
    r.validity_from_capture = true;
    r.fact = Payload::Security(Security {
        security_id: "000001.SZ".into(),
        code: "000001.SZ".into(),
        exchange: "SZSE".into(),
        security_type: "stock".into(),
        board: None,
        listed: Some(true),
        st: None,
        suspended: None,
        regime_reference: None,
        validity: Validity {
            valid_from: "1991-04-03T00:00:00Z".parse().unwrap(),
            valid_to: None,
        },
    });
    let before: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let (a, b) = tokio::join!(ingest_one(&store, r.clone()), ingest_one(&store, r.clone()));
    let a = a.unwrap();
    let b = b.unwrap();
    assert_eq!(a.revision_id, b.revision_id);
    let times:(chrono::DateTime<chrono::Utc>,chrono::DateTime<chrono::Utc>)=sqlx::query_as("SELECT s.ingested_at,v.valid_from FROM source_fact_version s JOIN fact_revision r ON r.source_version_id=s.id JOIN security_version v ON v.revision_id=r.id WHERE r.id=$1").bind(a.revision_id).fetch_one(&pool).await.unwrap();
    assert!(times.0 >= before);
    assert_eq!(times.0, times.1);
    assert!(ingest_one(&store, r).await.unwrap().duplicate);
}
#[test]
fn optional_capture_marker_preserves_existing_evidence_hash() {
    let old = serde_json::to_value(common::news("1")).unwrap();
    assert!(old.get("validity_from_capture").is_none());
    let read: NormalizedRecord = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(content_hash(&read).unwrap(), content_hash(&old).unwrap());
    let mut bad = read;
    bad.validity_from_capture = true;
    assert!(bad.validate().is_err());
}
