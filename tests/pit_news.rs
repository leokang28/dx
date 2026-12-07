mod common;
use dx::{
    application::{datasets::*, ingestion::ingest_one, reading::InputRepository},
    domain::{
        record::{Operation, Provenance},
        time::{Mode, TimeEvidence},
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
#[sqlx::test]
async fn news_revisions_retraction_and_backfill_obey_each_clock(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let a = ingest_one(&store, common::news("1")).await.unwrap();
    let mut b = common::news("2");
    b.times.version_published_at = TimeEvidence::Trusted {
        at: "2026-01-05T02:00:00Z".parse().unwrap(),
        evidence: "fixture".into(),
    };
    b.times.ingested_at = "2026-01-06T00:00:00Z".parse().unwrap();
    let second = ingest_one(&store, b).await.unwrap();
    let mut retract = common::news("3");
    retract.operation = Operation::Retract;
    retract.retraction_reason = Some("fixture".into());
    retract.times.version_published_at = TimeEvidence::Trusted {
        at: "2026-01-07T00:00:00Z".parse().unwrap(),
        evidence: "fixture".into(),
    };
    ingest_one(&store, retract).await.unwrap();
    let dataset = store
        .seal(SealRequest {
            policies: common::policies(),
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    let mut ctx = common::context(dataset.id, "2026-01-05T03:00:00Z");
    assert_eq!(
        store.load(ctx.clone()).await.unwrap().news()[0].id,
        a.revision_id
    );
    ctx.mode = Mode::HistoricalPublic;
    assert_eq!(
        store.load(ctx.clone()).await.unwrap().news()[0].id,
        second.revision_id
    );
    ctx.as_of = "2026-01-07T00:00:00Z".parse().unwrap();
    let input = store.load(ctx).await.unwrap();
    assert!(input.news().is_empty());
    assert_eq!(input.selection.retracted.len(), 1);
}
