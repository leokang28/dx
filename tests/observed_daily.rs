mod common;
use dx::{
    application::{
        datasets::*, ingestion::ingest_one, quality::quality_report, reading::InputRepository,
        snapshots::build_snapshot,
    },
    domain::{policy::*, quality::QualityState, record::*, time::Mode},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::collections::{BTreeMap, BTreeSet};

fn scope() -> ObservedDailyUniverse {
    ObservedDailyUniverse {
        source: "TEST.market".into(),
        observed_at: "2026-01-07T08:00:00Z".parse().unwrap(),
        days: BTreeMap::from([
            (
                "2026-01-05".parse().unwrap(),
                BTreeMap::from([(
                    "TEST.exchange".into(),
                    BTreeSet::from(["TEST.security".into(), "TEST.missing".into()]),
                )]),
            ),
            (
                "2026-01-06".parse().unwrap(),
                BTreeMap::from([(
                    "TEST.exchange".into(),
                    BTreeSet::from(["TEST.future".into()]),
                )]),
            ),
        ]),
    }
}

#[test]
fn old_universe_hash_is_unchanged_and_new_scope_is_exclusive_and_bounded() {
    let legacy = serde_json::json!({"securities": null, "evidence": "legacy scope"});
    let policy: UniversePolicy = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(serde_json::to_value(&policy).unwrap(), legacy);
    assert_eq!(
        content_hash(&policy).unwrap(),
        content_hash(&legacy).unwrap()
    );
    let mut policies = common::policies();
    let universe = UniversePolicy {
        securities: None,
        evidence: "independent complete source-day fixture".into(),
        observed_daily: Some(scope()),
    };
    policies.universe = Frozen::new("daily".into(), universe.clone()).unwrap();
    policies.validate().unwrap();
    let mut incompatible = universe.clone();
    incompatible.securities = Some(Default::default());
    policies.universe = Frozen::new("bad".into(), incompatible).unwrap();
    assert!(policies.validate().is_err());
    let mut too_many = universe;
    too_many
        .observed_daily
        .as_mut()
        .unwrap()
        .days
        .get_mut(&"2026-01-05".parse().unwrap())
        .unwrap()
        .insert(
            "TEST.exchange".into(),
            (0..10001).map(|i| format!("TEST.{i}")).collect(),
        );
    policies.universe = Frozen::new("bad".into(), too_many).unwrap();
    assert!(policies.validate().is_err());
}

#[sqlx::test]
async fn source_day_roster_is_independent_of_capture_and_never_backfills_security_state(
    pool: PgPool,
) {
    let store = PgStore::for_fixtures(pool);
    let mut policies = common::policies();
    let mut calendar_ids = BTreeSet::new();
    for date in ["2026-01-05", "2026-01-06", "2026-01-07"] {
        calendar_ids.insert(
            ingest_one(&store, common::calendar(date))
                .await
                .unwrap()
                .revision_id,
        );
    }
    policies.calendar = Frozen::new(
        "c1".into(),
        CalendarPolicy {
            revision_ids: calendar_ids,
        },
    )
    .unwrap();
    policies.universe = Frozen::new(
        "u1".into(),
        UniversePolicy {
            securities: None,
            evidence: "complete source-day fixture".into(),
            observed_daily: Some(scope()),
        },
    )
    .unwrap();
    policies.quality = Some(
        Frozen::new(
            "quality".into(),
            QualityPolicy {
                news_window_seconds: 86400,
                minimum_coverage_bps: 10000,
                news_sources: Default::default(),
                allow_title_only: false,
            },
        )
        .unwrap(),
    );
    ingest_one(&store, common::bar("2026-01-05")).await.unwrap();
    let request = SealRequest {
        policies,
        provenance: Provenance::Synthetic,
        expected_members: None,
    };
    let dataset = store.seal(request.clone()).await.unwrap();
    let mut context = common::context(dataset.id, "2026-01-05T08:00:00Z");
    context.mode = Mode::Exploratory;
    let input = store.load(context.clone()).await.unwrap();
    assert!(input.securities().is_empty());
    let original = build_snapshot(&input).unwrap();
    let quality = quality_report(&input);
    assert_eq!(
        (quality.market.covered, quality.market.expected),
        (1, Some(2))
    );
    assert_eq!(quality.market.missing, ["TEST.missing"]);
    assert!(quality.market.suspended.is_empty() && quality.market.inactive.is_empty());
    assert_eq!(quality.market.status, QualityState::Insufficient);
    assert!(quality.research_blocked);
    // A later observation date or future-day member is not projected backwards.
    for mode in [Mode::StrictLive, Mode::HistoricalPublic] {
        let mut strict = input.clone();
        strict.context.mode = mode;
        let q = quality_report(&strict);
        assert_eq!(q.market.expected, None);
        assert!(q.research_blocked);
    }
    let mut future = context.clone();
    future.as_of = "2026-01-06T08:00:00Z".parse().unwrap();
    let q = quality_report(&store.load(future.clone()).await.unwrap());
    assert_eq!((q.market.covered, q.market.expected), (0, Some(1)));
    assert_eq!(q.market.missing, ["TEST.future"]);
    future.as_of = "2026-01-07T08:00:00Z".parse().unwrap();
    let q = quality_report(&store.load(future).await.unwrap());
    assert_eq!(q.market.expected, None);
    assert!(
        q.market
            .reasons
            .contains(&"missing_observed_daily_scope".into())
    );
    // Supplement local capture after sealing; the denominator was already two.
    let mut missing = common::bar("2026-01-05");
    missing.logical_fact_id = "TEST.missing.daily".into();
    if let Payload::MarketBar(bar) = &mut missing.fact {
        bar.security_id = "TEST.missing".into();
    }
    ingest_one(&store, missing).await.unwrap();
    assert_eq!(
        build_snapshot(&store.load(context.clone()).await.unwrap()).unwrap(),
        original
    );
    let complete = store.seal(request.clone()).await.unwrap();
    context.data_version = complete.id;
    let q = quality_report(&store.load(context.clone()).await.unwrap());
    assert_eq!((q.market.covered, q.market.expected), (2, Some(2)));
    assert_eq!(q.market.status, QualityState::Complete);
    assert!(q.research_blocked);
    // A locally captured row outside the independent source roster is a conflict.
    let mut contradictory = common::bar("2026-01-05");
    contradictory.logical_fact_id = "TEST.contradiction.daily".into();
    if let Payload::MarketBar(bar) = &mut contradictory.fact {
        bar.security_id = "TEST.contradiction".into();
    }
    ingest_one(&store, contradictory).await.unwrap();
    context.data_version = store.seal(request).await.unwrap().id;
    let q = quality_report(&store.load(context).await.unwrap());
    assert_eq!(q.market.status, QualityState::Insufficient);
    assert!(
        q.market
            .reasons
            .contains(&"observed_daily_scope_conflict".into())
    );
}
