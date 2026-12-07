mod common;
use dx::{
    application::{datasets::*, ingestion::ingest_one, replay::JobRepository},
    domain::{policy::*, record::Provenance, replay::*},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::collections::BTreeSet;
#[sqlx::test]
async fn concurrent_creation_freezes_grid_build_and_idempotent_intent(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let calendar = ingest_one(&store, common::calendar("2026-01-05"))
        .await
        .unwrap();
    let mut policies = common::policies();
    policies.calendar = Frozen::new(
        "c1".into(),
        CalendarPolicy {
            revision_ids: BTreeSet::from([calendar.revision_id]),
        },
    )
    .unwrap();
    let dataset = store
        .seal(SealRequest {
            policies,
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    let request = JobRequest {
        idempotency_key: "test-run".into(),
        context: common::context(dataset.id, "2026-01-05T01:00:00Z"),
        range_start: "2026-01-05T01:00:00Z".parse().unwrap(),
        range_end: "2026-01-05T08:00:00Z".parse().unwrap(),
        retry: RetryPolicy::default(),
        expected_build: None,
    };
    let (a, b) = tokio::join!(
        store.create_job(request.clone()),
        store.create_job(request.clone())
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.id, b.id);
    assert_eq!(a.tick_count, 1);
    assert_eq!(a.frozen.build_fingerprint, dx::BUILD_FINGERPRINT);
    let mut conflicting = request;
    conflicting.range_end = "2026-01-05T09:00:00Z".parse().unwrap();
    assert_eq!(
        store.create_job(conflicting).await.unwrap_err().code(),
        "idempotency_conflict"
    );
    assert_eq!(
        store
            .job(a.id)
            .await
            .unwrap()
            .frozen
            .request
            .idempotency_key,
        "test-run"
    );
}
