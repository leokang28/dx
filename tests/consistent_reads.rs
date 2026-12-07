mod common;
use dx::{
    application::{datasets::*, ingestion::ingest_one, reading::InputRepository},
    domain::{
        policy::{CalendarPolicy, Frozen, content_hash},
        record::*,
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::collections::BTreeSet;
#[sqlx::test]
async fn multi_page_multi_type_reads_stay_fixed_during_concurrent_import(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    let cal = ingest_one(&store, common::calendar("2026-01-05"))
        .await
        .unwrap();
    ingest_one(&store, common::bar("2026-01-05")).await.unwrap();
    for i in 1..=260 {
        let mut r = common::news("1");
        r.logical_fact_id = format!("TEST.article.{i}");
        ingest_one(&store, r).await.unwrap();
    }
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
    let ctx = common::context(dataset.id, "2026-01-05T08:00:00Z");
    let baseline = store.load(ctx.clone()).await.unwrap().revision_ids();
    assert_eq!(baseline.len(), 262);
    let (read, write) = tokio::join!(
        async {
            for _ in 0..3 {
                let input = store.load(ctx.clone()).await.unwrap();
                assert_eq!(input.revision_ids(), baseline);
                assert_eq!(input.news().len(), 260);
                assert_eq!(input.market().0.len(), 1);
            }
        },
        async {
            for i in 261..=270 {
                let mut r = common::news("1");
                r.logical_fact_id = format!("TEST.article.{i}");
                ingest_one(&store, r).await.unwrap();
            }
            let mut bar = common::bar("2026-01-05");
            bar.source_revision_key = "2".into();
            bar.source_order = Some(2);
            bar.raw_payload.text = "new bar".into();
            ingest_one(&store, bar).await.unwrap();
        }
    );
    let _ = (read, write);
    assert_eq!(
        content_hash(&store.load(ctx).await.unwrap().revision_ids()).unwrap(),
        content_hash(&baseline).unwrap()
    );
}
