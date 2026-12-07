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
async fn future_announced_sessions_plan_without_mutating_old_calendar(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let mut r = common::news("1");
    r.source = "TEST.reference".into();
    r.logical_fact_id = "TEST.calendar".into();
    r.fact = Payload::Calendar(Calendar {
        exchange: "TEST.exchange".into(),
        session_date: "2026-01-06".parse().unwrap(),
        timezone: "Asia/Shanghai".into(),
        is_open: true,
        sessions: vec![Session {
            start: "2026-01-06T01:30:00Z".parse().unwrap(),
            end: "2026-01-06T07:00:00Z".parse().unwrap(),
        }],
    });
    let first = ingest_one(&store, r.clone()).await.unwrap();
    let mut policies = common::policies();
    policies.calendar = Frozen::new(
        "c1".into(),
        CalendarPolicy {
            revision_ids: BTreeSet::from([first.revision_id]),
        },
    )
    .unwrap();
    let old = store
        .seal(SealRequest {
            policies,
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    let ctx = common::context(old.id, "2026-01-05T02:00:00Z");
    let input = store.load(ctx.clone()).await.unwrap();
    let from = "2026-01-06T00:00:00Z".parse().unwrap();
    let to = "2026-01-06T08:00:00Z".parse().unwrap();
    assert!(
        input
            .session_grid(ctx.as_of, "2026-01-07T00:00:00Z".parse().unwrap())
            .is_err()
    );
    let grid = input.session_grid(from, to).unwrap();
    assert_eq!(
        grid,
        vec![
            "2026-01-06T07:00:00Z"
                .parse::<chrono::DateTime<chrono::Utc>>()
                .unwrap()
        ]
    );
    r.source_revision_key = "2".into();
    r.source_order = Some(2);
    r.raw_payload.text = "closure".into();
    if let Payload::Calendar(v) = &mut r.fact {
        v.is_open = false;
        v.sessions.clear();
    }
    ingest_one(&store, r).await.unwrap();
    assert_eq!(
        store
            .load(ctx.clone())
            .await
            .unwrap()
            .session_grid(from, to)
            .unwrap(),
        grid
    );
}
