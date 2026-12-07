mod common;
use dx::{
    application::{datasets::*, ingestion::ingest_one, reading::InputRepository},
    domain::{record::*, time::TimeEvidence},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
#[sqlx::test]
async fn later_known_and_changed_validity_never_rewrite_past_or_resurrect_old_state(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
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
    ingest_one(&store, r.clone()).await.unwrap();
    r.source_revision_key = "2".into();
    r.source_order = Some(2);
    r.raw_payload.text = "revised interval".into();
    r.times.version_published_at = TimeEvidence::Trusted {
        at: "2026-01-05T03:00:00Z".parse().unwrap(),
        evidence: "fixture".into(),
    };
    if let Payload::Security(v) = &mut r.fact {
        v.validity.valid_from = "2026-02-01T00:00:00Z".parse().unwrap();
    }
    ingest_one(&store, r).await.unwrap();
    let dataset = store
        .seal(SealRequest {
            policies: common::policies(),
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    assert!(
        store
            .load(common::context(dataset.id, "2026-01-04T00:00:00Z"))
            .await
            .unwrap()
            .securities()
            .is_empty()
    );
    assert_eq!(
        store
            .load(common::context(dataset.id, "2026-01-05T02:00:00Z"))
            .await
            .unwrap()
            .securities()
            .len(),
        1
    );
    assert!(
        store
            .load(common::context(dataset.id, "2026-01-05T03:00:00Z"))
            .await
            .unwrap()
            .securities()
            .is_empty()
    );
    assert_eq!(
        store
            .load(common::context(dataset.id, "2026-02-01T00:00:00Z"))
            .await
            .unwrap()
            .securities()
            .len(),
        1
    );
}

#[sqlx::test]
async fn independent_effective_periods_do_not_create_a_false_entity_conflict(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    for (key, from, to, st) in [
        (
            "old",
            "2026-01-01T00:00:00Z",
            Some("2026-02-01T00:00:00Z"),
            false,
        ),
        ("new", "2026-02-01T00:00:00Z", None, true),
    ] {
        let mut r = common::news("1");
        r.logical_fact_id = format!("TEST.security.period.{key}");
        r.raw_payload.text = key.into();
        r.fact = Payload::Security(Security {
            security_id: "TEST.security".into(),
            code: "TEST.code".into(),
            exchange: "TEST.exchange".into(),
            security_type: "stock".into(),
            board: None,
            listed: Some(true),
            st: Some(st),
            suspended: Some(false),
            regime_reference: None,
            validity: Validity {
                valid_from: from.parse().unwrap(),
                valid_to: to.map(|v| v.parse().unwrap()),
            },
        });
        ingest_one(&store, r).await.unwrap();
    }
    let dataset = store
        .seal(SealRequest {
            policies: common::policies(),
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    for (at, expected) in [
        ("2026-01-06T00:00:00Z", false),
        ("2026-02-01T00:00:00Z", true),
    ] {
        let input = store.load(common::context(dataset.id, at)).await.unwrap();
        assert!(input.selection.conflicts.is_empty());
        assert_eq!(input.securities().len(), 1);
        let Payload::Security(v) = &input.securities()[0].record.fact else {
            panic!("security")
        };
        assert_eq!(v.st, Some(expected));
    }
}
