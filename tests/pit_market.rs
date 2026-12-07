mod common;
use dx::{
    application::{datasets::*, ingestion::ingest_one, reading::InputRepository},
    domain::{
        policy::{CalendarPolicy, Frozen},
        record::*,
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::collections::BTreeSet;

#[sqlx::test]
async fn real_regular_session_mapping_guards_daily_close_boundary(pool: PgPool) {
    use dx::infrastructure::calendar_source::normalize_day;
    let mut mapped = normalize_day(
        r#"{"days":"2026-11-16","tradingdays":"2026-11-16","updated_at":null}"#,
        "SSE",
        "2026-11-01T00:00:00Z".parse().unwrap(),
    )
    .unwrap();
    // Explicit synthetic wrapper tests real session mapping with a historical
    // fixture clock, without claiming this fixture is actual source evidence.
    mapped.source = "TEST.reference".into();
    mapped.logical_fact_id = "TEST.calendar.2026-11-16".into();
    mapped.provenance_kind = Provenance::Synthetic;
    mapped.parser_version = "test-v1".into();
    let mut bar = common::bar("2026-11-16");
    if let Payload::MarketBar(v) = &mut bar.fact {
        v.exchange = "SSE".into();
        v.interval_start = "2026-11-16T01:15:00Z".parse().unwrap();
    }
    let store = PgStore::for_fixtures(pool);
    let calendar = ingest_one(&store, mapped).await.unwrap();
    let bar = ingest_one(&store, bar).await.unwrap();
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
    let before = store
        .load(common::context(dataset.id, "2026-11-16T06:59:59Z"))
        .await
        .unwrap();
    assert!(before.market().0.is_empty());
    let closed = store
        .load(common::context(dataset.id, "2026-11-16T07:00:00Z"))
        .await
        .unwrap();
    assert_eq!(closed.market().0.len(), 1);
    assert_eq!(closed.market().0[0].id, bar.revision_id);
}
#[sqlx::test]
async fn future_calendar_does_not_expose_daily_or_late_market_data(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let cal = ingest_one(&store, common::calendar("2026-01-05"))
        .await
        .unwrap();
    let a = ingest_one(&store, common::bar("2026-01-05")).await.unwrap();
    let mut late = common::bar("2026-01-05");
    late.logical_fact_id = "TEST.minute".into();
    late.times.ingested_at = "2026-01-05T07:10:00Z".parse().unwrap();
    if let Payload::MarketBar(v) = &mut late.fact {
        v.interval_kind = IntervalKind::Minute;
        v.interval_start = "2026-01-05T06:59:00Z".parse().unwrap();
    }
    ingest_one(&store, late).await.unwrap();
    let mut policies = common::policies();
    policies.calendar = Frozen::new(
        "c1".into(),
        CalendarPolicy {
            revision_ids: BTreeSet::from([cal.revision_id]),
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
    let morning = store
        .load(common::context(dataset.id, "2026-01-05T02:00:00Z"))
        .await
        .unwrap();
    assert_eq!(morning.calendars().len(), 1);
    assert!(morning.market().0.is_empty());
    let close = store
        .load(common::context(dataset.id, "2026-01-05T07:00:00Z"))
        .await
        .unwrap();
    assert_eq!(close.market().0.len(), 1);
    assert_eq!(close.market().0[0].id, a.revision_id);
    assert_eq!(
        store
            .load(common::context(dataset.id, "2026-01-05T07:10:00Z"))
            .await
            .unwrap()
            .market()
            .0
            .len(),
        2
    );
}
