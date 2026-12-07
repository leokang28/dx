mod common;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use dx::{
    api::router,
    application::{datasets::*, ingestion::ingest_one, queries::SnapshotPage, replay::*},
    domain::{policy::*, record::Provenance, replay::*},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use tower::ServiceExt;
#[sqlx::test]
async fn historical_pages_pin_version_time_and_committed_set(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let mut policies = common::policies();
    for date in ["2026-01-05", "2026-01-06", "2026-01-07"] {
        let r = ingest_one(&store, common::calendar(date)).await.unwrap();
        policies.calendar.content.revision_ids.insert(r.revision_id);
    }
    policies.calendar = Frozen::new("c1".into(), policies.calendar.content).unwrap();
    let dataset = store
        .seal(SealRequest {
            policies,
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    let job = store
        .create_job(JobRequest {
            idempotency_key: "pages".into(),
            context: common::context(dataset.id, "2026-01-05T01:00:00Z"),
            range_start: "2026-01-05T01:00:00Z".parse().unwrap(),
            range_end: "2026-01-07T08:00:00Z".parse().unwrap(),
            retry: RetryPolicy::default(),
            expected_build: None,
        })
        .await
        .unwrap();
    let mut lease = store.claim().await.unwrap().unwrap();
    for _ in 0..2 {
        lease.job = process_tick(&store, &lease).await.unwrap();
    }
    let app = router(store.clone());
    let request = |query: &str| {
        Request::builder()
            .uri(format!("/replay/jobs/{}/snapshots{query}", job.id))
            .body(Body::empty())
            .unwrap()
    };
    let response = app
        .clone()
        .oneshot(request("?as_of=2026-01-07T08:00:00Z&limit=1"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let page: SnapshotPage =
        serde_json::from_slice(&to_bytes(response.into_body(), 1048576).await.unwrap()).unwrap();
    assert_eq!(page.items.len(), 1);
    let cursor = page.next_cursor.unwrap();
    lease.job = process_tick(&store, &lease).await.unwrap();
    let query = format!("?as_of=2026-01-07T08:00:00Z&limit=1&cursor={cursor}");
    let response = app.clone().oneshot(request(&query)).await.unwrap();
    let page: SnapshotPage =
        serde_json::from_slice(&to_bytes(response.into_body(), 1048576).await.unwrap()).unwrap();
    assert_eq!(
        page.items[0].as_of,
        "2026-01-06T07:00:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap()
    );
    assert!(page.next_cursor.is_none()); // newly committed Jan 7 is outside this traversal
    let repeat = app.clone().oneshot(request(&query)).await.unwrap();
    let repeat: SnapshotPage =
        serde_json::from_slice(&to_bytes(repeat.into_body(), 1048576).await.unwrap()).unwrap();
    assert_eq!(repeat.items[0].content_hash, page.items[0].content_hash);
    let response = app
        .clone()
        .oneshot(request("?as_of=2026-01-05T08:00:00Z"))
        .await
        .unwrap();
    let past: SnapshotPage =
        serde_json::from_slice(&to_bytes(response.into_body(), 1048576).await.unwrap()).unwrap();
    assert_eq!(past.items.len(), 1);
    assert_eq!(
        app.clone().oneshot(request("")).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.clone()
            .oneshot(request(&format!(
                "?as_of=2026-01-05T08:00:00Z&cursor={cursor}"
            )))
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.oneshot(request(&format!(
            "?as_of=2026-01-05T08:00:00Z&data_version={}",
            uuid::Uuid::new_v4()
        )))
        .await
        .unwrap()
        .status(),
        StatusCode::CONFLICT
    );
}
