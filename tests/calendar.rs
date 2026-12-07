mod common;
use dx::{application::ingestion::ingest_one, domain::record::*, infrastructure::facts::PgStore};
use sqlx::PgPool;
#[sqlx::test]
async fn explicit_sessions_and_later_closure_are_immutable(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let mut r = common::news("1");
    r.fact = Payload::Calendar(Calendar {
        exchange: "TEST.exchange".into(),
        session_date: "2026-01-05".parse().unwrap(),
        timezone: "Asia/Shanghai".into(),
        is_open: true,
        sessions: vec![Session {
            start: "2026-01-05T01:30:00Z".parse().unwrap(),
            end: "2026-01-05T07:00:00Z".parse().unwrap(),
        }],
    });
    let old = ingest_one(&store, r.clone()).await.unwrap();
    if let Payload::Calendar(v) = &mut r.fact {
        v.is_open = false;
    }
    assert!(ingest_one(&store, r.clone()).await.is_err());
    if let Payload::Calendar(v) = &mut r.fact {
        v.sessions.clear();
    }
    r.source_revision_key = "2".into();
    r.source_order = Some(2);
    r.raw_payload.text = "closure notice".into();
    ingest_one(&store, r).await.unwrap();
    assert!(
        sqlx::query_scalar::<_, bool>(
            "SELECT (normalized_evidence#>>'{payload,is_open}')::boolean FROM fact_version WHERE id=$1",
        )
        .bind(old.revision_id)
        .fetch_one(&pool)
        .await
        .unwrap()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT coalesce(sum(jsonb_array_length(normalized_evidence#>'{payload,sessions}')),0)
             FROM fact_version WHERE fact_kind='calendar'",
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
}
