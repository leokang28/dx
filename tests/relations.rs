mod common;
use dx::{application::ingestion::ingest_one, domain::record::*, infrastructure::facts::PgStore};
use sqlx::PgPool;
use uuid::Uuid;
#[sqlx::test]
async fn relation_kinds_and_evidence_are_explicit(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let evidence = ingest_one(&store, common::news("1")).await.unwrap();
    for (i, kind) in [
        RelationKind::Business,
        RelationKind::NewsMention,
        RelationKind::Concept,
    ]
    .into_iter()
    .enumerate()
    {
        let mut r = common::news("2");
        r.logical_fact_id = format!("TEST.relation.{i}");
        r.fact = Payload::SecurityRelation(Relation {
            security_id: "TEST.security".into(),
            target: "TEST.target".into(),
            relation_type: kind,
            validity: Validity {
                valid_from: "2026-02-01T00:00:00Z".parse().unwrap(),
                valid_to: None,
            },
            evidence_revision_id: Some(evidence.revision_id),
            source_evidence: "TEST.source-document-version".into(),
        });
        ingest_one(&store, r.clone()).await.unwrap();
        r.source_revision_key = "3".into();
        if let Payload::SecurityRelation(v) = &mut r.fact {
            v.evidence_revision_id = Some(Uuid::new_v4());
        }
        assert_eq!(
            ingest_one(&store, r).await.unwrap_err().code(),
            "invalid_schema"
        );
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(DISTINCT normalized_evidence#>>'{payload,relation_type}')
             FROM fact_version WHERE fact_kind='security_relation'",
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        3
    );
}
