mod common;
use dx::{
    application::{datasets::*, quality::quality_report, reading::InputRepository},
    domain::{quality::QualityState, record::Provenance},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
#[sqlx::test]
async fn absent_policy_blocks_research_without_inventing_market_judgment(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let dataset = store
        .seal(SealRequest {
            policies: common::policies(),
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    let input = store
        .load(common::context(dataset.id, "2026-01-05T08:00:00Z"))
        .await
        .unwrap();
    let report = quality_report(&input);
    assert_eq!(report.status, QualityState::Unknown);
    assert!(report.research_blocked);
    assert!(report.reasons.contains(&"missing_quality_policy".into()));
    assert!(report.reasons.contains(&"synthetic_input".into()));
    assert_eq!(report.market.expected, None);
}

#[test]
fn exploratory_never_grants_research_even_when_data_quality_is_complete() {
    use dx::{
        application::reading::CapturedInput,
        domain::{policy::*, selection::Selection, time::Mode},
    };
    let mut policies = common::policies();
    policies.universe = Frozen::new(
        "known-empty".into(),
        UniversePolicy {
            observed_daily: None,
            securities: Some(Default::default()),
            evidence: "explicit empty verification scope".into(),
        },
    )
    .unwrap();
    policies.quality = Some(
        Frozen::new(
            "exact-coverage".into(),
            QualityPolicy {
                news_window_seconds: 86400,
                minimum_coverage_bps: 10000,
                news_sources: Default::default(),
                allow_title_only: false,
            },
        )
        .unwrap(),
    );
    let mut input = CapturedInput {
        provenance: Provenance::Source,
        dataset_hash: "verification".into(),
        context: common::context(uuid::Uuid::new_v4(), "2026-11-16T07:00:00Z"),
        policies,
        selection: Selection::default(),
        batches: vec![],
    };
    // No synthetic-provenance or missing-policy guard may mask the mode boundary.
    let strict = quality_report(&input);
    assert_eq!(strict.status, QualityState::Complete);
    assert!(!strict.research_blocked);
    input.context.mode = Mode::Exploratory;
    let exploratory = quality_report(&input);
    assert_eq!(exploratory.status, QualityState::Complete);
    assert!(exploratory.research_blocked);
    assert!(exploratory.reasons.contains(&"exploratory_mode".into()));
}
