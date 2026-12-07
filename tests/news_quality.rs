mod common;
use dx::{
    application::{datasets::*, ingestion::*, quality::news_quality, reading::InputRepository},
    domain::{policy::*, quality::*, record::Provenance},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::collections::BTreeSet;
#[sqlx::test]
async fn confirmed_empty_failed_and_uncollected_are_distinct(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let at = "2026-01-05T08:00:00Z";
    let mut policies = common::policies();
    policies.quality = Some(
        Frozen::new(
            "q1".into(),
            QualityPolicy {
                news_window_seconds: 3600,
                minimum_coverage_bps: 9000,
                news_sources: BTreeSet::from(["TEST.news".into()]),
                allow_title_only: false,
            },
        )
        .unwrap(),
    );
    let request = SealRequest {
        policies,
        provenance: Provenance::Synthetic,
        expected_members: None,
    };
    let none = store.seal(request.clone()).await.unwrap();
    assert_eq!(
        news_quality(&store.load(common::context(none.id, at)).await.unwrap()).sources[0]
            .collection,
        CollectionState::NotCollected
    );
    let mut page = ImportPage {
        coverage_limitation: None,
        observed_at: Some(at.parse().unwrap()),
        collection_error: None,
        source: "TEST.news".into(),
        cursor: None,
        next_cursor: None,
        exhausted: true,
        coverage_start: "2026-01-05T07:00:00Z".parse().unwrap(),
        coverage_end: at.parse().unwrap(),
        records: vec![],
    };
    ingest_page(&store, page.clone()).await.unwrap();
    let empty = store.seal(request.clone()).await.unwrap();
    let report = news_quality(&store.load(common::context(empty.id, at)).await.unwrap());
    assert_eq!(report.sources[0].collection, CollectionState::Empty);
    assert_eq!(report.status, QualityState::Complete);
    page.collection_error = Some("transport".into());
    page.observed_at = Some("2026-01-05T08:00:01Z".parse().unwrap());
    page.coverage_end = page.observed_at.unwrap();
    ingest_page(&store, page).await.unwrap();
    let failed = store.seal(request.clone()).await.unwrap();
    let report = news_quality(
        &store
            .load(common::context(failed.id, "2026-01-05T08:00:01Z"))
            .await
            .unwrap(),
    );
    assert_eq!(report.sources[0].collection, CollectionState::Failed);
    assert_eq!(report.status, QualityState::Insufficient);

    // Multi-page traversal (page 1 starts traversal, page 2 exhausts) must be Complete/Empty, not Partial.
    let mut p1 = ImportPage {
        coverage_limitation: None,
        observed_at: Some("2026-01-05T08:00:02Z".parse().unwrap()),
        collection_error: None,
        source: "TEST.news".into(),
        cursor: None,
        next_cursor: Some(Cursor {
            sequence: 1,
            key: "k1".into(),
        }),
        exhausted: false,
        coverage_start: "2026-01-05T07:00:00Z".parse().unwrap(),
        coverage_end: "2026-01-05T08:00:05Z".parse().unwrap(),
        records: vec![],
    };
    ingest_page(&store, p1.clone()).await.unwrap();
    p1.observed_at = Some("2026-01-05T08:00:03Z".parse().unwrap());
    p1.cursor = p1.next_cursor.clone();
    p1.next_cursor = None;
    p1.exhausted = true;
    ingest_page(&store, p1).await.unwrap();
    let multi = store.seal(request).await.unwrap();
    let report = news_quality(
        &store
            .load(common::context(multi.id, "2026-01-05T08:00:05Z"))
            .await
            .unwrap(),
    );
    assert_eq!(report.sources[0].collection, CollectionState::Empty);
    assert_eq!(report.status, QualityState::Complete);
}
