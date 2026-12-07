mod common;
use dx::{
    application::{datasets::*, ingestion::ingest_one, reading::InputRepository},
    domain::{record::*, time::TimeEvidence},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
#[sqlx::test]
async fn future_later_known_and_revised_relationships_never_fall_back(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let mut r = common::news("1");
    r.logical_fact_id = "TEST.relation".into();
    r.fact = Payload::SecurityRelation(Relation {
        security_id: "TEST.security".into(),
        target: "TEST.target".into(),
        relation_type: RelationKind::Business,
        validity: Validity {
            valid_from: "2026-01-05T02:00:00Z".parse().unwrap(),
            valid_to: None,
        },
        evidence_revision_id: None,
        source_evidence: "fixture".into(),
    });
    ingest_one(&store, r.clone()).await.unwrap();
    r.source_revision_key = "2".into();
    r.source_order = Some(2);
    r.raw_payload.text = "corrected effective date".into();
    r.times.version_published_at = TimeEvidence::Trusted {
        at: "2026-01-05T03:00:00Z".parse().unwrap(),
        evidence: "fixture".into(),
    };
    if let Payload::SecurityRelation(v) = &mut r.fact {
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
    for (time, count) in [
        ("2026-01-04T00:00:00Z", 0),
        ("2026-01-05T01:30:00Z", 0),
        ("2026-01-05T02:00:00Z", 1),
        ("2026-01-05T03:00:00Z", 0),
        ("2026-02-01T00:00:00Z", 1),
    ] {
        assert_eq!(
            store
                .load(common::context(dataset.id, time))
                .await
                .unwrap()
                .relations()
                .len(),
            count,
            "{time}"
        );
    }
}
