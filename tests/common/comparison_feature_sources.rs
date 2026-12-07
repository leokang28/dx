//! Full-day assembly over explicitly synthetic, immutable M0-M4 products in real PG.
use super::{
    comparison_link_sources::register, comparison_samples::request,
    research_registration::old_products, *,
};
use dx::{
    application::{
        comparison_feature_sources::{
            ComparisonFeatureDay, ComparisonFeatureRepository, ComparisonMaterialKind,
        },
        comparison_group_sources::ComparisonGroupRepository,
        comparison_link_sources::ComparisonLinkRepository,
        comparison_market_sources::ComparisonMarketRepository,
        comparison_member_sources::ComparisonMemberRepository,
        comparison_news_sources::ComparisonNewsRepository,
        comparison_price_sources::ComparisonPriceRepository,
        comparison_state_sources::ComparisonStateRepository,
        research_queries::ResearchView,
    },
    domain::{
        comparison_concept_features::{ComparisonConceptInput, concept_features},
        comparison_features::{
            ComparisonFeatureCell, ComparisonFeatureValue, ComparisonSourceReference,
        },
        comparison_rules::ComparisonRules,
    },
};
use std::collections::BTreeMap;

pub(super) async fn assert_price_market(store: &PgStore, original: &ResearchView, ordinal: usize) {
    let req = request(original);
    let combined = store.comparison_feature_day(&req, ordinal).await.unwrap();
    let price = store.comparison_price_day(&req, ordinal).await.unwrap();
    let market = store.comparison_market_day(&req, ordinal).await.unwrap();
    assert_eq!(
        combined.source_material_hashes()[&ComparisonMaterialKind::Price],
        price.content_hash()
    );
    assert_eq!(
        combined.source_material_hashes()[&ComparisonMaterialKind::Market],
        market.content_hash()
    );
    assert_eq!(combined.samples().len(), price.candidates().len());
    for sample in combined.samples() {
        let mut cells = price.features(&sample.sample_id).unwrap().cells;
        cells.extend(market.features().unwrap().cells);
        assert_eq!(&sample.cells[..7], &cells);
    }
}

/// Every original reader is independently bound to the original publication. Compare
/// the complete ordered numerical cells and source roots, not just the combined hash.
async fn contract(reader: &PgStore, original: &ResearchView, day: &ComparisonFeatureDay) {
    let req = request(original);
    let ordinal = day.ordinal();
    let price = reader.comparison_price_day(&req, ordinal).await.unwrap();
    assert_eq!(day.original(), &original.context);
    assert_eq!(day.candidate_day_hash(), price.candidate_day_hash());
    assert_eq!(
        content_hash(&day.candidates()).unwrap(),
        content_hash(&price.candidates()).unwrap()
    );
    let mut expected: BTreeMap<String, Vec<ComparisonFeatureCell>> = price
        .candidates()
        .iter()
        .map(|c| {
            (
                c.sample_id.clone(),
                price.features(&c.sample_id).unwrap().cells,
            )
        })
        .collect();
    let mut sources: BTreeMap<String, ComparisonSourceReference> = BTreeMap::new();
    macro_rules! root {
        ($kind:ident, $day:ident) => {{
            assert_eq!(
                day.source_material_hashes()[&ComparisonMaterialKind::$kind],
                $day.content_hash()
            );
            for (id, source) in $day.sources() {
                if let Some(previous) = sources.insert(id.clone(), source.clone()) {
                    assert_eq!(
                        content_hash(&previous).unwrap(),
                        content_hash(source).unwrap()
                    );
                }
            }
        }};
    }
    root!(Price, price);
    drop(price);
    {
        let market = reader.comparison_market_day(&req, ordinal).await.unwrap();
        root!(Market, market);
        let cells = market.features().unwrap().cells;
        for candidate in day.candidates() {
            let row = expected.get_mut(&candidate.sample_id).unwrap();
            row.extend(cells.clone());
            row.extend(
                concept_features(
                    &ComparisonConceptInput {
                        context: day.context().clone(),
                        members: candidate.members.clone(),
                        snapshot: None,
                    },
                    &BTreeMap::new(),
                    &ComparisonRules::baseline(),
                )
                .unwrap(),
            );
        }
    }
    macro_rules! family {
        ($kind:ident, $method:ident) => {{
            let material = reader.$method(&req, ordinal).await.unwrap();
            root!($kind, material);
            for candidate in day.candidates() {
                expected
                    .get_mut(&candidate.sample_id)
                    .unwrap()
                    .extend(material.feature_input(&candidate.sample_id).unwrap().cells);
            }
        }};
    }
    family!(News, comparison_news_day);
    family!(Groups, comparison_group_day);
    family!(Links, comparison_link_day);
    family!(Members, comparison_member_day);
    family!(States, comparison_state_day);
    assert_eq!(day.source_material_hashes().len(), 7);
    assert_eq!(
        content_hash(day.sources()).unwrap(),
        content_hash(&sources).unwrap()
    );
    assert_eq!(day.samples().len(), day.candidates().len());
    for (sample, candidate) in day.samples().iter().zip(day.candidates()) {
        assert_eq!(sample.sample_id, candidate.sample_id);
        assert_eq!(sample.cells, expected[&sample.sample_id]);
        assert_eq!(sample.cells.len(), day.schema().definitions().len());
        for (cell, definition) in sample.cells.iter().zip(day.schema().definitions()) {
            assert_eq!(cell.key, definition.key);
            cell.validate(
                definition,
                day.sources(),
                day.context(),
                &ComparisonRules::baseline(),
            )
            .unwrap();
        }
        // Historical concept material is absent; neither the union nor B3 drops its columns.
        assert!(
            sample.cells[7..11]
                .iter()
                .all(|cell| matches!(cell.value, ComparisonFeatureValue::Missing { .. }))
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_feature_sources_full_union_matches_seven_readers_one_connection_and_repeat(
    pool: PgPool,
) {
    let copy = pool.clone();
    let (_store, original) = tokio::spawn(async move {
        super::comparison_group_sources::fixture(
            &copy,
            super::research_groups::Case::Passed,
            true,
            false,
        )
        .await
    })
    .await
    .unwrap();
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
    let req = request(&original);
    let day = reader.comparison_feature_day(&req, 0).await.unwrap();
    assert_eq!(day.schema().definitions().len(), 51);
    assert!(day.candidates().iter().any(|c| c.members.len() == 158));
    assert!(
        day.samples()
            .iter()
            .flat_map(|s| &s.cells)
            .any(|c| matches!(c.value, ComparisonFeatureValue::Observed { .. }))
    );
    contract(&reader, &original, &day).await;
    sqlx::raw_sql("DROP TABLE stock_daily; DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    let again = reader.comparison_feature_day(&req, 0).await.unwrap();
    assert_eq!(day.content_hash(), again.content_hash());
    assert_eq!(content_hash(&day).unwrap(), content_hash(&again).unwrap());
    assert!(reader.comparison_feature_day(&req, 1).await.is_err());
    assert_eq!(before, old_products(&pool).await);
    one.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_feature_sources_independent_member_and_state_columns_keep_original_values(
    pool: PgPool,
) {
    let copy = pool.clone();
    let (store, source) = tokio::spawn(async move {
        super::research_member_response::state_independent_label_fixture(&copy).await
    })
    .await
    .unwrap();
    let original = register(&store, &source).await;
    let before = old_products(&pool).await;
    let day = store
        .comparison_feature_day(&request(&original), 0)
        .await
        .unwrap();
    assert_eq!(day.schema().definitions().len(), 52);
    contract(&store, &original, &day).await;
    let selected = day
        .samples()
        .iter()
        .find(|s| {
            s.cells.iter().any(|c| {
                c.key == "state_is_emerging"
                    && c.value == ComparisonFeatureValue::Observed { value: "1".into() }
            })
        })
        .expect("original independently confirmed four-member state must survive assembly");
    let labels: Vec<_> = selected
        .cells
        .iter()
        .filter(|c| c.key.starts_with("state_is_"))
        .collect();
    assert_eq!(labels.len(), 10);
    for c in labels {
        assert_eq!(c.coverage.expected, Some(4));
        assert_eq!(
            c.value,
            ComparisonFeatureValue::Observed {
                value: if c.key == "state_is_emerging" {
                    "1"
                } else {
                    "0"
                }
                .into()
            }
        );
    }
    assert_eq!(before, old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_feature_sources_original_days_remain_distinct_after_later_read(pool: PgPool) {
    let copy = pool.clone();
    let (store, original) = tokio::spawn(async move {
        let (store, history, parent) = super::research_sources::setup(&copy).await;
        super::research_sources::drive_to(&store, parent, 2).await;
        let source = super::research_sources::request(&[super::research_sources::view(
            &store,
            parent,
            1,
            history.sources[1].as_of,
        )
        .await]);
        let original = register(&store, &source).await;
        (store, original)
    })
    .await
    .unwrap();
    let before = old_products(&pool).await;
    let req = request(&original);
    let early = store.comparison_feature_day(&req, 0).await.unwrap();
    let later = store.comparison_feature_day(&req, 1).await.unwrap();
    assert!(early.context().trigger_at < later.context().trigger_at);
    assert_ne!(early.candidate_day_hash(), later.candidate_day_hash());
    assert_ne!(
        early.source_material_hashes(),
        later.source_material_hashes()
    );
    contract(&store, &original, &early).await;
    contract(&store, &original, &later).await;
    assert_eq!(
        early.content_hash(),
        store
            .comparison_feature_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    assert_eq!(before, old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_feature_sources_reject_later_family_corruption_without_partial_output(
    pool: PgPool,
) {
    let copy = pool.clone();
    let (store, original) = tokio::spawn(async move {
        super::comparison_group_sources::fixture(
            &copy,
            super::research_groups::Case::Unvalidated,
            false,
            false,
        )
        .await
    })
    .await
    .unwrap();
    let req = request(&original);
    let day = store.comparison_feature_day(&req, 0).await.unwrap();
    let links = store.comparison_link_day(&req, 0).await.unwrap();
    let link = &links.window().links[0];
    sqlx::query("ALTER TABLE theme_link DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE theme_link SET known_at=known_at-interval '1 second' WHERE run_id=$1 AND id=$2",
    )
    .bind(links.window().run.id)
    .bind(&link.id)
    .execute(&pool)
    .await
    .unwrap();
    store.comparison_price_day(&req, 0).await.unwrap();
    store.comparison_news_day(&req, 0).await.unwrap();
    assert_eq!(
        store
            .comparison_feature_day(&req, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE theme_link SET known_at=$3 WHERE run_id=$1 AND id=$2")
        .bind(links.window().run.id)
        .bind(&link.id)
        .bind(link.evidence.known_at.at())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        day.content_hash(),
        store
            .comparison_feature_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_feature_sources_preserves_original_group_body_rejection(pool: PgPool) {
    let (store, source) = tokio::spawn(async move {
        // This older source-capability fixture prescribes a graph whose edge count
        // and density are inconsistent. It cannot authorize numerical group cells.
        super::research_groups::fixture(&pool, super::research_groups::Case::Unvalidated, false)
            .await
    })
    .await
    .unwrap();
    let original = register(&store, &source).await;
    let req = request(&original);
    let group = store.comparison_group_day(&req, 0).await.unwrap();
    let candidate = &group.candidates()[0];
    let original_error = group.feature_input(&candidate.sample_id).unwrap_err();
    let combined_error = store.comparison_feature_day(&req, 0).await.unwrap_err();
    for error in [original_error, combined_error] {
        super::research_sources::domain(error, "context_conflict", "comparison_group_body");
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_feature_sources_reads_all_families_from_one_repeatable_snapshot(pool: PgPool) {
    let copy = pool.clone();
    let (store, original) = tokio::spawn(async move {
        super::comparison_group_sources::fixture(
            &copy,
            super::research_groups::Case::Unvalidated,
            false,
            false,
        )
        .await
    })
    .await
    .unwrap();
    let req = request(&original);
    let expected = store.comparison_feature_day(&req, 0).await.unwrap();
    let links = store.comparison_link_day(&req, 0).await.unwrap();
    let link = &links.window().links[0];
    sqlx::query("ALTER TABLE theme_link DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&one)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE daily_security_feature IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let reader = PgStore::new(one.clone());
    let copy_request = req.clone();
    let pending =
        tokio::spawn(async move { reader.comparison_feature_day(&copy_request, 0).await });
    // Observe the actual first family's SQL lock wait, after its transaction's
    // original published-batch read established the snapshot. No guessed delay.
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            let blocked: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_locks WHERE pid=$1 AND relation='daily_security_feature'::regclass AND NOT granted)")
                .bind(pid).fetch_one(&pool).await.unwrap();
            if blocked { break; }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }).await.expect("first family must reach the controlled physical read");
    sqlx::query(
        "UPDATE theme_link SET known_at=known_at-interval '1 second' WHERE run_id=$1 AND id=$2",
    )
    .bind(links.window().run.id)
    .bind(&link.id)
    .execute(&pool)
    .await
    .unwrap();
    lock.commit().await.unwrap();
    let same_snapshot = pending.await.unwrap().unwrap();
    assert_eq!(expected.content_hash(), same_snapshot.content_hash());
    assert!(store.comparison_feature_day(&req, 0).await.is_err());
    one.close().await;
}

pub(super) async fn assert_empty(store: &PgStore, original: &ResearchView) {
    let req = request(original);
    let day = store.comparison_feature_day(&req, 0).await.unwrap();
    assert!(day.samples().is_empty() && day.candidates().is_empty());
    assert_eq!(day.schema().definitions().len(), 51);
    contract(store, original, &day).await;
    assert_eq!(
        day.content_hash(),
        store
            .comparison_feature_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
}
