mod common;
use dx::{application::ingestion::ingest_one, domain::record::*, infrastructure::facts::PgStore};
use sqlx::PgPool;
#[sqlx::test]
async fn unknown_states_and_corrected_interval_preserve_original(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let mut r = common::news("1");
    r.fact = Payload::Security(Security {
        security_id: "TEST.security".into(),
        code: "TEST.code".into(),
        exchange: "TEST.exchange".into(),
        security_type: "stock".into(),
        board: None,
        listed: Some(true),
        st: None,
        suspended: None,
        regime_reference: None,
        validity: Validity {
            valid_from: "2026-01-01T00:00:00Z".parse().unwrap(),
            valid_to: None,
        },
    });
    let old = ingest_one(&store, r.clone()).await.unwrap();
    r.source_revision_key = "2".into();
    r.raw_payload.text = "new interval".into();
    r.source_order = Some(2);
    if let Payload::Security(v) = &mut r.fact {
        v.validity.valid_to = Some("2026-02-01T00:00:00Z".parse().unwrap());
        v.st = Some(false);
    }
    ingest_one(&store, r).await.unwrap();
    let (st, suspended, open): (Option<bool>, Option<bool>, bool) = sqlx::query_as(
        "SELECT (normalized_evidence#>>'{payload,st}')::boolean,
                (normalized_evidence#>>'{payload,suspended}')::boolean,
                (normalized_evidence#>>'{payload,validity,valid_to}') IS NULL
         FROM fact_version WHERE id=$1",
    )
    .bind(old.revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((st, suspended, open), (None, None, true));
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM fact_version WHERE fact_kind='security'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        2
    );
}
