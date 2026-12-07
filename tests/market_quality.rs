mod common;
use dx::{
    application::{
        datasets::*, ingestion::ingest_one, quality::market_quality, reading::InputRepository,
    },
    domain::{policy::*, quality::QualityState, record::*},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::collections::BTreeSet;
#[sqlx::test]
async fn denominator_comes_from_frozen_universe_and_suspension_is_separate(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let calendar = ingest_one(&store, common::calendar("2026-01-05"))
        .await
        .unwrap();
    ingest_one(&store, common::bar("2026-01-05")).await.unwrap();
    for (id, suspended) in [
        ("TEST.security", false),
        ("TEST.suspended", true),
        ("TEST.missing", false),
    ] {
        let mut r = common::news("1");
        r.source = "TEST.reference".into();
        r.logical_fact_id = id.into();
        r.fact = Payload::Security(Security {
            security_id: id.into(),
            code: id.into(),
            exchange: "TEST.exchange".into(),
            security_type: "stock".into(),
            board: None,
            listed: Some(true),
            st: None,
            suspended: Some(suspended),
            regime_reference: None,
            validity: Validity {
                valid_from: "2026-01-01T00:00:00Z".parse().unwrap(),
                valid_to: None,
            },
        });
        ingest_one(&store, r).await.unwrap();
    }
    let mut policies = common::policies();
    policies.calendar = Frozen::new(
        "c1".into(),
        CalendarPolicy {
            revision_ids: BTreeSet::from([calendar.revision_id]),
        },
    )
    .unwrap();
    policies.quality = Some(
        Frozen::new(
            "q1".into(),
            QualityPolicy {
                news_window_seconds: 3600,
                minimum_coverage_bps: 9000,
                news_sources: BTreeSet::new(),
                allow_title_only: false,
            },
        )
        .unwrap(),
    );
    let unknown = store
        .seal(SealRequest {
            policies: policies.clone(),
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    let report = market_quality(
        &store
            .load(common::context(unknown.id, "2026-01-05T08:00:00Z"))
            .await
            .unwrap(),
    );
    assert_eq!(report.expected, None);
    assert_eq!(report.status, QualityState::Unknown);
    policies.universe = Frozen::new(
        "u2".into(),
        UniversePolicy {
            observed_daily: None,
            securities: Some(
                ["TEST.security", "TEST.suspended", "TEST.missing"]
                    .into_iter()
                    .map(String::from)
                    .collect(),
            ),
            evidence: "fixture".into(),
        },
    )
    .unwrap();
    let known = store
        .seal(SealRequest {
            policies,
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    let mut ctx = common::context(known.id, "2026-01-05T08:00:00Z");
    ctx.universe_version = "u2".into();
    let report = market_quality(&store.load(ctx).await.unwrap());
    assert_eq!((report.covered, report.expected), (1, Some(2)));
    assert_eq!(report.suspended, vec!["TEST.suspended"]);
    assert_eq!(report.missing, vec!["TEST.missing"]);
    assert_eq!(report.status, QualityState::Insufficient);
}
