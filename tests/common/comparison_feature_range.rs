//! Synthetic full-range numeric assembly over actual immutable PG publications.
use super::{
    comparison_samples::{finish, request},
    research_registration::old_products,
    *,
};
use dx::{
    application::{
        comparison_cohorts::ComparisonCohortBuilder,
        comparison_feature_range::{ComparisonFeatureRange, ComparisonFeatureRangeRepository},
        comparison_feature_sources::ComparisonFeatureRepository,
        comparison_link_sources::ComparisonLinkRepository,
        research_pages::{ResearchPageRepository, ResearchPageRequest, ResearchSamplePage},
        research_queries::ResearchView,
        research_runs::ResearchRepository,
    },
    domain::research_request::ResearchTrack,
};
use std::collections::BTreeMap;

pub(super) async fn assert_pages(
    store: &PgStore,
    view: &ResearchView,
    pages: &[ResearchSamplePage],
) -> ComparisonFeatureRange {
    let req = request(view);
    if std::env::var_os("DX_COMPARISON_TRACE").is_some() {
        let _ = tracing_subscriber::fmt()
            .with_env_filter("dx::comparison=debug")
            .with_ansi(false)
            .try_init();
        eprintln!(
            "comparison_range_start job={} read_as_of={} rows={}",
            view.context.job_id, view.context.read_as_of, view.counts.registered
        );
    }
    let range = store.comparison_feature_range(&req).await.unwrap();
    assert_eq!(range.features().original, view.context);
    assert_eq!(range.features().counts, view.counts);
    assert_eq!(range.features().samples.len(), view.counts.registered);
    assert_eq!(
        range.features().content_hash,
        range.features().fingerprint().unwrap()
    );
    assert_eq!(
        range.cohorts().content_hash,
        range.cohorts().fingerprint().unwrap()
    );
    assert_eq!(range.days().len(), view.capabilities.sources.len());
    assert_eq!(
        range.days().iter().map(|d| d.candidates).sum::<usize>(),
        view.counts.registered
    );
    let mut selected =
        ComparisonCohortBuilder::new(&req, view, range.features(), dx::BUILD_FINGERPRINT).unwrap();
    for page in pages {
        for original in &page.batch.samples {
            let row = &range.features().samples[original.ordinal];
            row.validate_against(
                original,
                &range.features().schema_hash,
                range.schema().definitions(),
                &range.features().sources,
                &req.rules,
            )
            .unwrap();
            assert_eq!(row.original.outcome, original.outcome);
            assert_eq!(row.original.isolation, original.isolation);
            assert_eq!(row.original.dependency, original.dependency);
            assert_eq!(
                row.original.member_count,
                original.candidate.snapshot.observation.members.len()
            );
        }
        selected.accept(page).unwrap();
    }
    assert_eq!(range.cohorts(), &selected.finish().unwrap());
    assert_eq!(range.cohorts().summary.models.len(), 7);
    super::comparison_work_plan::assert_plan(&req, &range, pages);
    range
}

async fn pages(store: &PgStore, view: &ResearchView) -> Vec<ResearchSamplePage> {
    let mut pages = vec![];
    for batch in &view.batches {
        pages.push(
            store
                .research_sample_page(&ResearchPageRequest {
                    context: view.context.clone(),
                    batch: batch.plan.ordinal,
                })
                .await
                .unwrap(),
        );
    }
    pages
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_feature_range_preserves_original_order_actual_cells_and_both_tracks_readonly(
    pool: PgPool,
) {
    let copy = pool.clone();
    let (store, mut original, id) =
        tokio::spawn(async move { super::research_registration::registered(&copy).await })
            .await
            .unwrap();
    let common = finish(&store, id).await;
    original.intent_key = "synthetic-actual-range-detector".into();
    original.track = ResearchTrack::Detector;
    let id = store.create_research_job(&original).await.unwrap().id;
    let detector = finish(&store, id).await;
    let before = old_products(&pool).await;
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(one.clone());
    let mut previous = None;
    for view in [&common, &detector] {
        let pages = pages(&reader, view).await;
        let range = assert_pages(&reader, view, &pages).await;
        assert_eq!(range.days().len(), 2);
        assert!(
            range
                .features()
                .counts
                .stages
                .values()
                .any(|c| c.unknown_labels > 0)
        );
        let mut actual = BTreeMap::new();
        let mut daily_order = vec![];
        for receipt in range.days() {
            let day = reader
                .comparison_feature_day(&request(view), receipt.ordinal)
                .await
                .unwrap();
            assert_eq!(receipt.content_hash, day.content_hash());
            assert_eq!(
                &receipt.source_material_hashes,
                day.source_material_hashes()
            );
            for sample in day.samples() {
                daily_order.push(sample.sample_id.clone());
                assert!(
                    actual
                        .insert(sample.sample_id.clone(), sample.cells.clone())
                        .is_none()
                );
            }
        }
        let global_order: Vec<_> = range
            .features()
            .samples
            .iter()
            .map(|s| s.original.sample_id.clone())
            .collect();
        // Source run IDs are random, so their hashes can legitimately group dates.
        // Fixed interleaving is covered by comparison_feature_range_tests; here
        // assert the exact physical original order and all original day contents.
        let original_order: Vec<_> = pages
            .iter()
            .flat_map(|p| {
                p.batch
                    .samples
                    .iter()
                    .map(|s| s.candidate.sample_id.clone())
            })
            .collect();
        assert_eq!(global_order, original_order);
        daily_order.sort();
        assert_eq!(daily_order, global_order);
        for row in &range.features().samples {
            assert_eq!(row.cells, actual[&row.original.sample_id]);
        }
        let again = reader
            .comparison_feature_range(&request(view))
            .await
            .unwrap();
        assert_eq!(range.content_hash(), again.content_hash());
        assert_eq!(content_hash(&range).unwrap(), content_hash(&again).unwrap());
        super::comparison_frozen_inputs::assert_freeze(&request(view), view, again, &pages);
        if let Some(other) = previous.as_ref() {
            super::comparison_work_plan::assert_foreign_range(&request(view), &range, other);
        }
        previous = Some(range);
    }
    assert_eq!(before, old_products(&pool).await);
    one.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_feature_range_rejects_corruption_on_later_original_day(pool: PgPool) {
    let copy = pool.clone();
    let (store, _, id) =
        tokio::spawn(async move { super::research_registration::registered(&copy).await })
            .await
            .unwrap();
    let view = finish(&store, id).await;
    let req = request(&view);
    let expected = store.comparison_feature_range(&req).await.unwrap();
    let later = store.comparison_link_day(&req, 1).await.unwrap();
    let link = &later.window().links[0];
    sqlx::query("ALTER TABLE theme_link DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE theme_link SET known_at=known_at-interval '1 second' WHERE run_id=$1 AND id=$2",
    )
    .bind(later.window().run.id)
    .bind(&link.id)
    .execute(&pool)
    .await
    .unwrap();
    store.comparison_feature_day(&req, 0).await.unwrap();
    assert_eq!(
        store
            .comparison_feature_range(&req)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE theme_link SET known_at=$3 WHERE run_id=$1 AND id=$2")
        .bind(later.window().run.id)
        .bind(&link.id)
        .bind(link.evidence.known_at.at())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        expected.content_hash(),
        store
            .comparison_feature_range(&req)
            .await
            .unwrap()
            .content_hash()
    );
}

pub(super) async fn assert_empty(store: &PgStore, view: &ResearchView) {
    let range = assert_pages(store, view, &[]).await;
    assert!(range.features().samples.is_empty() && range.cohorts().samples.is_empty());
    assert!(!range.days().is_empty());
    assert!(
        range
            .days()
            .iter()
            .all(|d| d.candidates == 0 && d.source_material_hashes.len() == 7)
    );
    assert_eq!(
        range.content_hash(),
        store
            .comparison_feature_range(&request(view))
            .await
            .unwrap()
            .content_hash()
    );
    super::comparison_frozen_inputs::assert_freeze(&request(view), view, range, &[]);
}
