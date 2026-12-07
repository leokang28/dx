mod common;
use dx::{
    application::{
        datasets::{DatasetRepository, SealRequest},
        ingestion::ingest_one,
        theme_evidence::*,
    },
    domain::{
        daily_report::ReportReadContext,
        policy::{Frozen, content_hash},
        record::*,
        theme_evidence::*,
        time::*,
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use uuid::Uuid;

fn relation(key: &str, kind: RelationKind) -> NormalizedRecord {
    let mut r = common::news("1");
    r.source = "TEST.reference".into();
    r.logical_fact_id = format!("TEST.relation.{key}");
    r.fact = Payload::SecurityRelation(Relation {
        security_id: "TEST.000001.SZ".into(),
        target: format!("synthetic-target-{key}"),
        relation_type: kind,
        validity: Validity {
            valid_from: "2026-01-01T00:00:00Z".parse().unwrap(),
            valid_to: None,
        },
        evidence_revision_id: None,
        source_evidence: "synthetic business filing".into(),
    });
    r
}
fn report(context: &dx::domain::policy::ReadContext) -> ReportReadContext {
    ReportReadContext {
        as_of: context.as_of,
        mode: context.mode,
        input_manifest_id: Uuid::from_u128(1),
    }
}
fn seal_request() -> SealRequest {
    SealRequest {
        policies: common::policies(),
        provenance: Provenance::Synthetic,
        expected_members: None,
    }
}

#[sqlx::test]
async fn sealed_business_projection_filters_time_concepts_and_unavailable_evidence(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let valid = ingest_one(&store, relation("valid", RelationKind::Business))
        .await
        .unwrap();
    ingest_one(&store, relation("concept", RelationKind::Concept))
        .await
        .unwrap();
    let mut future_effective = relation("future-effective", RelationKind::Business);
    if let Payload::SecurityRelation(r) = &mut future_effective.fact {
        r.validity.valid_from = "2026-01-06T00:00:00Z".parse().unwrap();
    }
    ingest_one(&store, future_effective).await.unwrap();
    let mut expired = relation("expired", RelationKind::Business);
    if let Payload::SecurityRelation(r) = &mut expired.fact {
        r.validity.valid_to = Some("2026-01-05T01:15:00Z".parse().unwrap());
    }
    ingest_one(&store, expired).await.unwrap();
    let mut future_public = relation("future-public", RelationKind::Business);
    future_public.times.version_published_at = TimeEvidence::Trusted {
        at: "2026-01-05T02:00:00Z".parse().unwrap(),
        evidence: "synthetic".into(),
    };
    ingest_one(&store, future_public).await.unwrap();
    let mut news = common::news("1");
    news.times.version_published_at = TimeEvidence::Trusted {
        at: "2026-01-05T02:00:00Z".parse().unwrap(),
        evidence: "synthetic".into(),
    };
    let future_evidence = ingest_one(&store, news).await.unwrap();
    let mut linked = relation("linked", RelationKind::Business);
    if let Payload::SecurityRelation(r) = &mut linked.fact {
        r.evidence_revision_id = Some(future_evidence.revision_id);
    }
    ingest_one(&store, linked).await.unwrap();
    let sealed = store.seal(seal_request()).await.unwrap();
    let context = common::context(sealed.id, "2026-01-05T01:30:00Z");
    let output = read_business_evidence(&store, Some(context.clone()), &report(&context))
        .await
        .unwrap();
    assert_eq!(output.status, BusinessProjectionStatus::Complete);
    assert_eq!(output.links.len(), 1);
    assert_eq!(output.non_business_relations, 1);
    assert_eq!(output.excluded_relations, 3);
    assert_eq!(output.unavailable_evidence_relations, 1);
    assert_eq!(output.provenance, Some(Provenance::Synthetic));
    let link = &output.links[0];
    assert_eq!(link.provenance, Provenance::Synthetic);
    assert_eq!(link.link_kind, LinkKind::FundamentalLink);
    assert_eq!(
        link.evidence,
        ThemeEvidenceRef::BusinessFact {
            dataset_id: sealed.id,
            revision_id: valid.revision_id
        }
    );
    assert_eq!(
        link.observed_at,
        "2026-01-05T01:01:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap()
    );
    let before = content_hash(&output).unwrap();
    ingest_one(&store, relation("later", RelationKind::Business))
        .await
        .unwrap();
    assert_eq!(
        before,
        content_hash(
            &read_business_evidence(&store, Some(context.clone()), &report(&context))
                .await
                .unwrap()
        )
        .unwrap()
    );
    let new = store.seal(seal_request()).await.unwrap();
    let new_context = common::context(new.id, "2026-01-05T01:30:00Z");
    assert_eq!(
        read_business_evidence(&store, Some(new_context.clone()), &report(&new_context))
            .await
            .unwrap()
            .links
            .len(),
        2
    );
}

#[sqlx::test]
async fn frozen_delay_and_fixture_provenance_survive_projection(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    ingest_one(&store, relation("valid", RelationKind::Business))
        .await
        .unwrap();
    let mut request = seal_request();
    let mut availability = request.policies.availability.content.clone();
    availability
        .source_delays_seconds
        .insert("TEST.reference".into(), 3600);
    request.policies.availability = Frozen::new("a1".into(), availability).unwrap();
    let dataset = store.seal(request).await.unwrap();
    let mut context = common::context(dataset.id, "2026-01-05T01:30:00Z");
    context.mode = Mode::HistoricalPublic;
    assert!(
        read_business_evidence(&store, Some(context.clone()), &report(&context))
            .await
            .unwrap()
            .links
            .is_empty()
    );
    context.as_of = "2026-01-05T02:00:00Z".parse().unwrap();
    let output = read_business_evidence(&store, Some(context.clone()), &report(&context))
        .await
        .unwrap();
    assert_eq!(output.links.len(), 1);
    let mut link = output.links[0].clone();
    assert_eq!(link.source_delay_seconds, 3600);
    assert_eq!(
        link.available_at(Mode::HistoricalPublic).unwrap(),
        Some(context.as_of)
    );
    assert!(
        !link
            .visible_at(
                context.as_of - chrono::Duration::seconds(1),
                Mode::HistoricalPublic
            )
            .unwrap()
    );
    link.provenance = Provenance::Source;
    assert!(link.validate().is_err());
    link.provenance = Provenance::Synthetic;
    link.security_id = "000001.SZ".into();
    assert!(link.validate().is_err());
}

#[sqlx::test]
async fn no_dataset_is_unavailable_but_invalid_or_foreign_context_is_an_error(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let context = common::context(Uuid::from_u128(900), "2026-01-05T01:30:00Z");
    let empty = read_business_evidence(&store, None, &report(&context))
        .await
        .unwrap();
    assert_eq!(empty.status, BusinessProjectionStatus::Unavailable);
    assert!(empty.links.is_empty());
    assert_eq!(empty.limitations, ["no_business_source_dataset"]);
    assert_eq!(
        read_business_evidence(&store, Some(context.clone()), &report(&context))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    let mut foreign = report(&context);
    foreign.as_of += chrono::Duration::seconds(1);
    assert_eq!(
        read_business_evidence(&store, Some(context), &foreign)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}
