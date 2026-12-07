//! Synthetic original sources through real M0-M4 storage; no claim to market validity.
use super::{
    comparison_samples::{finish, request},
    research_groups::{Case, fixture},
    research_registration::old_products,
    *,
};
use dx::{
    application::{
        comparison_link_sources::{ComparisonLinkDay, ComparisonLinkRepository},
        research_queries::ResearchView,
        research_runs::ResearchRepository,
    },
    domain::{
        comparison_features::ComparisonFeatureValue,
        record::{NormalizedRecord, Payload},
        research_capabilities::ResearchFeatureFamily,
        research_request::ResearchRunRequest,
        theme_business::BusinessProjectionStatus,
        theme_evidence::{EvidenceQuality, LinkKind, ThemeEvidenceRef, ThemeOrigin},
        theme_result::{ThemeLinkRow, ThemeObservationRow},
    },
};

pub(super) async fn register(store: &PgStore, original: &ResearchRunRequest) -> ResearchView {
    let id = store.create_research_job(original).await.unwrap().id;
    finish(store, id).await
}

fn value(day: &ComparisonLinkDay, sample: &str, index: usize, expected: &str) {
    let features = day.features(sample).unwrap();
    assert!(
        matches!(&features.cells[index].value, ComparisonFeatureValue::Observed { value } if value == expected),
        "{:?}",
        features.cells[index]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_link_sources_full_typed_cross_page_original_roots_values_and_readonly_repeat(
    pool: PgPool,
) {
    let (store, original) = fixture(&pool, Case::Passed, true).await;
    let original = register(&store, &original).await;
    let req = request(&original);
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
    let day = reader.comparison_link_day(&req, 0).await.unwrap();
    let registration = store
        .research_registration(original.context.job_id)
        .await
        .unwrap();
    let source = &registration.prepared.source;
    assert_eq!(day.original(), &original.context);
    assert_eq!(day.ordinal(), 0);
    assert_eq!(
        day.candidate_day_hash(),
        source.candidates[0].original_content_hash
    );
    assert_eq!(day.candidates().len(), source.candidates[0].samples.len());
    assert_eq!(
        day.evidence().content_hash,
        source.capabilities.days[0].evidence_hashes[&ResearchFeatureFamily::DynamicLinks]
    );
    assert_eq!(
        day.window().business_hash,
        source.day_sources[0].evidence_business_hash
    );
    assert!(day.window().links.len() > 128);
    let physical: Vec<(String, String)> =
        sqlx::query_as("SELECT id,content_hash FROM theme_link WHERE run_id=$1 ORDER BY id")
            .bind(day.window().run.id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        physical,
        day.window()
            .links
            .iter()
            .map(|l| (l.id.clone(), content_hash(&l.evidence).unwrap()))
            .collect::<Vec<_>>()
    );
    let observations: Vec<(String, String)> =
        sqlx::query_as("SELECT id,content_hash FROM theme_observation WHERE run_id=$1 ORDER BY id")
            .bind(day.window().run.id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        observations,
        day.window()
            .observations
            .iter()
            .map(|o| (o.id.clone(), content_hash(&o.content).unwrap()))
            .collect::<Vec<_>>()
    );
    let reference = &day.sources()[&day.window().source];
    assert_eq!(
        reference.content_hash,
        day.window().material_hash().unwrap()
    );
    assert_eq!(reference.root_hash, source.day_sources[0].evidence_hash);
    assert!(reference.received_at > reference.source_as_of);
    for link in &day.window().links {
        assert!(link.evidence.observed_at <= reference.received_at);
        assert!(
            link.evidence
                .visible_at(reference.source_as_of, day.window().run.context.mode)
                .unwrap()
        );
    }
    for candidate in day.candidates() {
        let result = day.features(&candidate.sample_id).unwrap();
        assert_eq!(result.original_members, candidate.observation.members.len());
        assert_eq!(result.cells.len(), 9);
        assert_eq!(
            day.feature_input(&candidate.sample_id).unwrap().sample_id,
            candidate.sample_id
        );
    }
    let group = day
        .candidates()
        .iter()
        .find(|c| matches!(c.observation.origin, ThemeOrigin::MarketGroup { .. }))
        .unwrap();
    assert_eq!(group.observation.members.len(), 158);
    value(&day, &group.sample_id, 1, "158");
    value(&day, &group.sample_id, 7, "1");
    let features = day.features(&group.sample_id).unwrap();
    assert_eq!(features.types[1].pairs, 158);
    assert_eq!(features.types[1].passed_group_pairs, 158);
    assert_eq!(features.types[2].observed_source_rows, None);
    let news = day
        .candidates()
        .iter()
        .find(|c| {
            matches!(c.observation.origin, ThemeOrigin::NewsEvent { .. })
                && c.observation.members == ["000001.SZ"]
        })
        .unwrap();
    for (index, expected) in [
        (0, "1"),
        (1, "1"),
        (3, "1"),
        (4, "1"),
        (5, "0"),
        (6, "0"),
        (7, "1"),
    ] {
        value(&day, &news.sample_id, index, expected);
    }
    let news_features = day.features(&news.sample_id).unwrap();
    assert!(news_features.types[0].qualified_rows > news_features.types[0].pairs);
    assert_eq!(news_features.types[0].polarities.supports, 1);
    assert_eq!(news_features.types[0].polarities.uncertain, 0);
    assert!(
        matches!(&features.cells[2].value,ComparisonFeatureValue::Missing {reason} if reason=="original_business_links_unavailable")
    );
    let mut all = Vec::new();
    for c in day.candidates() {
        all.push(day.features(&c.sample_id).unwrap().content_hash);
    }
    sqlx::query("DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DROP TABLE stock_daily")
        .execute(&pool)
        .await
        .unwrap();
    let repeated = reader.comparison_link_day(&req, 0).await.unwrap();
    assert_eq!(day.content_hash(), repeated.content_hash());
    assert_eq!(
        all,
        repeated
            .candidates()
            .iter()
            .map(|c| repeated.features(&c.sample_id).unwrap().content_hash)
            .collect::<Vec<_>>()
    );
    assert_eq!(before, old_products(&pool).await);
    assert!(reader.comparison_link_day(&req, 1).await.is_err());
    assert!(day.feature_input("missing-sample").is_err());
    one.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_link_sources_actual_business_m0_receipt_population_and_local_forgery(
    pool: PgPool,
) {
    let (store, original, _) = super::research_lineage::business_fixture(&pool).await;
    let original = register(&store, &original).await;
    let req = request(&original);
    let day = store.comparison_link_day(&req, 0).await.unwrap();
    assert_eq!(
        day.evidence().business.status,
        BusinessProjectionStatus::Complete
    );
    assert_eq!(day.evidence().observed_business_links, Some(1));
    let candidate = day
        .candidates()
        .iter()
        .find(|c| matches!(c.observation.origin, ThemeOrigin::BusinessTarget { .. }))
        .unwrap();
    assert!(!candidate.population_member);
    assert_eq!(candidate.observation.members, ["000001.SZ"]);
    value(&day, &candidate.sample_id, 2, "1");
    value(&day, &candidate.sample_id, 8, "1");
    let link = day
        .window()
        .links
        .iter()
        .find(|l| l.evidence.link_kind == LinkKind::FundamentalLink)
        .unwrap();
    assert_eq!(link.evidence.quality, EvidenceQuality::BusinessSourceFact);
    let ThemeEvidenceRef::BusinessFact {
        dataset_id,
        revision_id,
    } = link.evidence.evidence
    else {
        panic!("business source");
    };
    assert_eq!(Some(dataset_id), day.window().run.dataset_id);
    let (body,received):(serde_json::Value,chrono::DateTime<chrono::Utc>) = sqlx::query_as("SELECT r.normalized_evidence,s.ingested_at FROM fact_revision r JOIN source_fact_version s ON s.id=r.source_version_id WHERE r.id=$1")
        .bind(revision_id).fetch_one(&pool).await.unwrap();
    let original_record: NormalizedRecord = serde_json::from_value(body).unwrap();
    assert_eq!(link.evidence.observed_at, received);
    assert_eq!(
        link.evidence.known_at,
        original_record.times.version_published_at
    );
    assert!(received > day.window().run.context.as_of);
    let mut changed = original_record.clone();
    changed
        .raw_payload
        .text
        .push_str(" locally rehashed corruption");
    sqlx::query("ALTER TABLE fact_revision DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE fact_revision SET normalized_evidence=$2,content_hash=$3 WHERE id=$1")
        .bind(revision_id)
        .bind(serde_json::to_value(&changed).unwrap())
        .bind(content_hash(&changed).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.comparison_link_day(&req, 0).await.is_err());
    sqlx::query("UPDATE fact_revision SET normalized_evidence=$2,content_hash=$3 WHERE id=$1")
        .bind(revision_id)
        .bind(serde_json::to_value(&original_record).unwrap())
        .bind(content_hash(&original_record).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        day.content_hash(),
        store
            .comparison_link_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_link_sources_complete_business_exclusion_is_known_zero(pool: PgPool) {
    let (store, original, _) =
        super::research_lineage::business_fixture_with_record(&pool, |record| {
            let Payload::SecurityRelation(relation) = &mut record.fact else {
                panic!("relation");
            };
            // Exactly at valid_to the original fact is no longer effective.
            relation.validity.valid_to = Some(record.times.ingested_at);
        })
        .await;
    let original = register(&store, &original).await;
    let day = store
        .comparison_link_day(&request(&original), 0)
        .await
        .unwrap();
    assert_eq!(
        day.evidence().business.status,
        BusinessProjectionStatus::Complete
    );
    assert_eq!(day.evidence().business.excluded_relations, 1);
    assert_eq!(day.evidence().observed_business_links, Some(0));
    let candidate = day
        .candidates()
        .iter()
        .find(|c| !c.observation.members.is_empty())
        .unwrap();
    let features = day.features(&candidate.sample_id).unwrap();
    for index in [2, 8] {
        assert!(matches!(
            features.cells[index].value,
            ComparisonFeatureValue::KnownAbsence { .. }
        ));
        assert_eq!(features.cells[index].coverage.expected, Some(0));
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_link_sources_untested_trading_retains_quality_and_full_member_denominator(
    pool: PgPool,
) {
    let (store, original) = fixture(&pool, Case::PartialGroup, false).await;
    let original = register(&store, &original).await;
    let day = store
        .comparison_link_day(&request(&original), 0)
        .await
        .unwrap();
    let candidate = day
        .candidates()
        .iter()
        .find(|c| matches!(c.observation.origin, ThemeOrigin::MarketGroup { .. }))
        .unwrap();
    let features = day.features(&candidate.sample_id).unwrap();
    assert_eq!(features.types[1].pairs, candidate.observation.members.len());
    assert_eq!(features.types[1].passed_group_pairs, 0);
    assert_eq!(
        features.types[1].original_quality_rows["unvalidated_group"],
        candidate.observation.members.len()
    );
    value(&day, &candidate.sample_id, 7, "0");
    assert_eq!(
        features
            .window
            .as_ref()
            .unwrap()
            .original_summary
            .market
            .null_status,
        "null_unavailable"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_link_sources_unavailable_trading_is_missing_not_empty(pool: PgPool) {
    let (store, original) = fixture(&pool, Case::Unavailable, false).await;
    let original = register(&store, &original).await;
    let day = store
        .comparison_link_day(&request(&original), 0)
        .await
        .unwrap();
    assert_eq!(day.evidence().observed_trading_links, None);
    let candidate = day
        .candidates()
        .iter()
        .find(|c| !c.observation.members.is_empty())
        .unwrap();
    let features = day.features(&candidate.sample_id).unwrap();
    for index in [1, 7] {
        assert!(
            matches!(&features.cells[index].value,ComparisonFeatureValue::Missing {reason} if reason=="original_trading_links_unavailable")
        );
        assert_eq!(features.cells[index].coverage.expected, None);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_link_sources_complete_empty_trading_and_missing_physical_link_are_distinct(
    pool: PgPool,
) {
    let (store, original) = fixture(&pool, Case::Empty, false).await;
    let original = register(&store, &original).await;
    let req = request(&original);
    let day = store.comparison_link_day(&req, 0).await.unwrap();
    assert_eq!(day.evidence().observed_trading_links, Some(0));
    let candidate = day
        .candidates()
        .iter()
        .find(|c| !c.observation.members.is_empty())
        .unwrap();
    let features = day.features(&candidate.sample_id).unwrap();
    assert!(matches!(
        features.cells[1].value,
        ComparisonFeatureValue::KnownAbsence { .. }
    ));
    assert!(matches!(
        features.cells[7].value,
        ComparisonFeatureValue::NotApplicable { .. }
    ));
    assert_eq!(features.types[1].coverage.expected, Some(0));
    let link = &day.window().links[0];
    sqlx::query("ALTER TABLE theme_link DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM theme_link WHERE run_id=$1 AND id=$2")
        .bind(day.window().run.id)
        .bind(&link.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.comparison_link_day(&req, 0).await.is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_link_sources_reject_physical_time_body_and_missing_observation(pool: PgPool) {
    let (store, original) = fixture(&pool, Case::Unvalidated, false).await;
    let original = register(&store, &original).await;
    let req = request(&original);
    let day = store.comparison_link_day(&req, 0).await.unwrap();
    let link = &day.window().links[0];
    sqlx::query("ALTER TABLE theme_link DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE theme_link SET known_at=known_at-interval '1 second' WHERE run_id=$1 AND id=$2",
    )
    .bind(day.window().run.id)
    .bind(&link.id)
    .execute(&pool)
    .await
    .unwrap();
    assert!(store.comparison_link_day(&req, 0).await.is_err());
    sqlx::query("UPDATE theme_link SET known_at=$3 WHERE run_id=$1 AND id=$2")
        .bind(day.window().run.id)
        .bind(&link.id)
        .bind(link.evidence.known_at.at())
        .execute(&pool)
        .await
        .unwrap();
    let mut changed: ThemeLinkRow = link.clone();
    changed
        .evidence
        .limitations
        .push("locally_rehashed_forgery".into());
    sqlx::query("UPDATE theme_link SET content=$3,content_hash=$4 WHERE run_id=$1 AND id=$2")
        .bind(day.window().run.id)
        .bind(&link.id)
        .bind(serde_json::to_value(&changed.evidence).unwrap())
        .bind(content_hash(&changed.evidence).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.comparison_link_day(&req, 0).await.is_err());
    sqlx::query("UPDATE theme_link SET content=$3,content_hash=$4 WHERE run_id=$1 AND id=$2")
        .bind(day.window().run.id)
        .bind(&link.id)
        .bind(serde_json::to_value(&link.evidence).unwrap())
        .bind(content_hash(&link.evidence).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        day.content_hash(),
        store
            .comparison_link_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    // A missing observation is protected by a real FK. Simulate storage loss only
    // after explicitly disabling its constraints inside this disposable test DB.
    let observation: &ThemeObservationRow = &day.window().observations[0];
    sqlx::query("ALTER TABLE theme_observation DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM theme_observation WHERE run_id=$1 AND id=$2")
        .bind(day.window().run.id)
        .bind(&observation.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.comparison_link_day(&req, 0).await.is_err());
}

pub(super) async fn assert_empty(store: &PgStore, original: &ResearchView) {
    let day = store
        .comparison_link_day(&request(original), 0)
        .await
        .unwrap();
    assert!(
        day.candidates().is_empty()
            && day.window().observations.is_empty()
            && day.window().links.is_empty()
    );
    assert_eq!(day.evidence().observed_news_links, Some(0));
    assert_eq!(day.evidence().observed_trading_links, Some(0));
    assert_eq!(day.evidence().observed_business_links, None);
}
