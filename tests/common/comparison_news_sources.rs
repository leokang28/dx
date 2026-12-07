//! Synthetic stable news through the actual M1-M4 capture and publication path.
use super::{
    comparison_samples::{finish as finish_research, request},
    research_registration::{old_products, registered},
    research_sources::{domain, drive_to, view},
    *,
};
use dx::{
    application::{
        comparison_news_sources::ComparisonNewsRepository, history_runs::HistoryRepository,
        research_queries::ResearchView, research_runs::ResearchRepository,
    },
    domain::{
        comparison_features::ComparisonFeatureValue,
        comparison_news_facts::{
            ComparisonNewsDirection, ComparisonNewsFactInput, interpret_news_facts,
        },
        comparison_rules::ComparisonRules,
        history_request::HistoryRunRequest,
        news_result::CandidateContent,
        news_text::TextField,
        research_capabilities::ResearchFeatureFamily,
        theme_evidence::ThemeOrigin,
    },
};

async fn register_source(
    store: &PgStore,
    source: &EpisodeRunRequest,
    base: &DailyReportRequest,
    key: &str,
) -> ResearchView {
    let history: HistoryRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":format!("{key}-history"),"sources":[{"evidence_run_id":source.evidence_run_id,"as_of":source.context.as_of}],"calendar":base.calendar,
    })).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(store, parent, 1).await;
    let mut research =
        super::research_sources::request(&[view(store, parent, 0, base.as_of).await]);
    research.intent_key = format!("{key}-research");
    let job = store.create_research_job(&research).await.unwrap();
    finish_research(store, job.id).await
}

async fn recapture(
    store: &PgStore,
    sources: &DirectSources,
    base: &DailyReportRequest,
    key: &str,
) -> DailyReportRequest {
    let plan = store.manifest(base.input_manifest_id).await.unwrap().plan;
    let manifest = store
        .create_manifest(&format!("{key}-input"), &plan)
        .await
        .unwrap();
    for (ordinal, scope) in plan.units.iter().enumerate() {
        persist_unit(
            store,
            manifest.id,
            ordinal,
            &sources.capture(scope).await.unwrap(),
        )
        .await
        .unwrap();
    }
    store.seal_manifest(manifest.id).await.unwrap();
    let mut request = base.clone();
    request.intent_key = format!("{key}-report");
    request.input_manifest_id = manifest.id;
    request
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_news_sources_keep_all_original_observations_and_rejected_denominators_readonly(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let original = finish_research(&store, id).await;
    let req = request(&original);
    let before = old_products(&pool).await;
    let registration = store.research_registration(id).await.unwrap();
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let readonly = PgStore::new(single.clone());
    let mut hashes = Vec::new();
    for ordinal in 0..2 {
        let day = readonly.comparison_news_day(&req, ordinal).await.unwrap();
        assert_eq!(day.original(), &original.context);
        assert_eq!(day.ordinal(), ordinal);
        assert_eq!(
            day.candidate_day_hash(),
            registration.prepared.source.candidates[ordinal].original_content_hash
        );
        assert_eq!(
            day.candidates().len(),
            registration.prepared.source.candidates[ordinal]
                .samples
                .len()
        );
        assert_eq!(
            day.evidence().content_hash,
            registration.prepared.source.capabilities.days[ordinal].evidence_hashes
                [&ResearchFeatureFamily::News]
        );
        let window = day.window();
        assert_eq!(
            window.as_of,
            registration.prepared.source.day_sources[ordinal].as_of
        );
        assert_eq!(window.expected_articles, day.evidence().accepted_articles);
        assert_eq!(window.articles.len(), window.expected_articles);
        assert!(window.complete_scan);
        let reference = &day.sources()[&window.source];
        assert_eq!(reference.root_hash, day.evidence().news_hash);
        assert_eq!(reference.received_at, day.evidence().latest_received_at);
        assert!(reference.received_at > window.as_of);
        for candidate in day.candidates() {
            let snapshot = registration
                .prepared
                .source
                .lineage
                .snapshots
                .iter()
                .find(|s| s.snapshot_id == candidate.snapshot_id)
                .unwrap();
            assert_eq!(
                content_hash(&candidate.observation).unwrap(),
                content_hash(&snapshot.observation).unwrap()
            );
            let features = day.features(&candidate.sample_id).unwrap();
            assert_eq!(features.cells.len(), 9);
            assert!(
                features
                    .cells
                    .iter()
                    .all(|c| c.coverage.expected == Some(day.evidence().scanned_articles))
            );
            if day.evidence().rejected_articles > 0 {
                assert!(features.cells.iter().all(|c| matches!(&c.value, ComparisonFeatureValue::Missing { reason } if reason == "news_source_rows_rejected")));
            }
            assert_eq!(
                day.feature_input(&candidate.sample_id).unwrap().cells,
                features.cells
            );
        }
        assert!(day.news_input(&"f".repeat(64)).is_err());
        hashes.push(day.content_hash().to_owned());
    }
    // Frozen evidence remains readable after mutable source tables disappear.
    sqlx::raw_sql("DROP TABLE stock_daily; DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    for (ordinal, hash) in hashes.iter().enumerate() {
        assert_eq!(
            readonly
                .comparison_news_day(&req, ordinal)
                .await
                .unwrap()
                .content_hash(),
            hash
        );
    }
    assert!(readonly.comparison_news_day(&req, 2).await.is_err());
    assert_eq!(old_products(&pool).await, before);
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_news_sources_cross_pages_preserve_duplicate_groups_and_bind_nonanchor_metadata(
    pool: PgPool,
) {
    let (store, sources, base) = m1::fixture(&pool).await;
    sqlx::query("DELETE FROM news_article WHERE public_id='bad'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO news_article SELECT 'duplicate-'||lpad(n::text,4,'0'),source,'duplicate-'||n::text,published_at,title,content,source_url FROM news_article CROSS JOIN generate_series(1,1050) n WHERE public_id='anomaly'").execute(&pool).await.unwrap();
    let base = recapture(&store, &sources, &base, "synthetic-comparison-news-wide").await;
    let source = source(
        &store,
        &sources,
        &base,
        "synthetic-comparison-news-wide-source",
    )
    .await;
    let original = register_source(&store, &source, &base, "synthetic-comparison-news-wide").await;
    let req = request(&original);
    let before = old_products(&pool).await;
    let day = store.comparison_news_day(&req, 0).await.unwrap();
    assert_eq!(
        (
            day.evidence().scanned_articles,
            day.evidence().accepted_articles,
            day.evidence().rejected_articles
        ),
        (1055, 1055, 0)
    );
    let window = day.window();
    assert!(window.articles.iter().any(|a| a.member_ordinal >= 1024));
    let large = window
        .candidates
        .iter()
        .find(|c| c.article_ids.len() > 1024)
        .unwrap();
    assert_eq!(large.article_ids.len(), 1051);
    let ids:Vec<Uuid> = sqlx::query_scalar("SELECT evidence_id FROM news_candidate_evidence WHERE run_id=$1 AND ordinal=$2 ORDER BY evidence_id")
        .bind(window.news_run_id).bind(large.candidate.ordinal as i32).fetch_all(&pool).await.unwrap();
    assert_eq!(large.article_ids, ids);
    let target = day.candidates().iter().find(|c| matches!(&c.observation.origin, ThemeOrigin::NewsEvent { event_id } if event_id == &large.candidate.event_id)).unwrap();
    let features = day.features(&target.sample_id).unwrap();
    assert_eq!(
        (
            features.counts.related_events,
            features.counts.related_article_groups,
            features.counts.related_source_articles
        ),
        (1, 1, 1051)
    );
    // The unchanged fixture has both title and body facts. A positive body does not
    // erase the title's unknown direction under the registered conservative merge.
    let facts = interpret_news_facts(
        &ComparisonNewsFactInput {
            context: day.news_input(&target.sample_id).unwrap().context,
            report_id: window.report_id,
            report_as_of: window.as_of,
            candidate: large.candidate.clone(),
            projection: large.projection.clone(),
            source: day.sources()[&window.source].clone(),
        },
        &ComparisonRules::baseline(),
    )
    .unwrap();
    let security = &facts.securities[0];
    assert_eq!(security.direction, ComparisonNewsDirection::Unknown);
    assert!(
        security
            .facts
            .iter()
            .any(|f| f.quote_span.field == TextField::Body
                && f.direction == ComparisonNewsDirection::Positive)
    );
    assert!(security.facts.iter().any(|f| {
        f.quote_span.field == TextField::Title
            && f.reasons
                .iter()
                .any(|r| r == "title_is_not_complete_body_fact")
    }));
    for (cell, expected) in features
        .cells
        .iter()
        .zip(["1", "1", "1", "0", "0", "0", "1", "1", "21600"])
    {
        assert!(
            matches!(&cell.value, ComparisonFeatureValue::Observed { value } if value == expected),
            "{}: {:?}",
            cell.key,
            cell.value
        );
        assert_eq!(cell.coverage.expected, Some(1055));
        assert_eq!(cell.coverage.covered, 1055);
    }
    assert_eq!(
        day.content_hash(),
        store
            .comparison_news_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    assert_eq!(old_products(&pool).await, before);
    // This row has no effect on candidate facts, anchors or original M1 news root.
    // Only the registered complete article evidence hash catches its changed excerpt.
    let article = window
        .articles
        .iter()
        .find(|a| large.article_ids.contains(&a.id) && a.id != large.candidate.anchor.id)
        .unwrap();
    sqlx::query("ALTER TABLE article_evidence DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE article_evidence SET title_excerpt='synthetic changed nonanchor metadata' WHERE id=$1").bind(article.id).execute(&pool).await.unwrap();
    domain(
        store.comparison_news_day(&req, 0).await.unwrap_err(),
        "context_conflict",
        "comparison_news_original_evidence",
    );
    sqlx::query("UPDATE article_evidence SET title_excerpt=$2 WHERE id=$1")
        .bind(article.id)
        .bind(&article.title_excerpt)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        day.content_hash(),
        store
            .comparison_news_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    // Simulate storage corruption in this disposable DB, preserving dangling
    // references to prove that the reader checks the full original inventory.
    sqlx::query("ALTER TABLE news_run_article DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM news_run_article WHERE run_id=$1 AND evidence_id=$2")
        .bind(window.news_run_id)
        .bind(article.id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.comparison_news_day(&req, 0).await.is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_news_sources_reject_locally_rehashed_candidate_and_missing_original_mapping(
    pool: PgPool,
) {
    let (store, _, id) = registered(&pool).await;
    let original = finish_research(&store, id).await;
    let req = request(&original);
    let day = store.comparison_news_day(&req, 0).await.unwrap();
    let candidate = &day.window().candidates[0].candidate;
    let saved = serde_json::to_value(&candidate.content).unwrap();
    let mut changed: CandidateContent = candidate.content.clone();
    changed.business_signature.push_str("-changed");
    sqlx::query("ALTER TABLE news_run_candidate DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE news_run_candidate SET content=$3,content_hash=$4 WHERE run_id=$1 AND ordinal=$2",
    )
    .bind(day.window().news_run_id)
    .bind(candidate.ordinal as i32)
    .bind(serde_json::to_value(&changed).unwrap())
    .bind(content_hash(&changed).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    assert!(store.comparison_news_day(&req, 0).await.is_err());
    sqlx::query(
        "UPDATE news_run_candidate SET content=$3,content_hash=$4 WHERE run_id=$1 AND ordinal=$2",
    )
    .bind(day.window().news_run_id)
    .bind(candidate.ordinal as i32)
    .bind(saved)
    .bind(content_hash(&candidate.content).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        day.content_hash(),
        store
            .comparison_news_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    let registration = store.research_registration(id).await.unwrap();
    let evidence_run = registration.prepared.source.day_sources[0].evidence_run_id;
    // Deliberately bypass storage guards in this disposable table only. The
    // original M2/M3 references survive, so they cannot conceal a missing body.
    sqlx::query("ALTER TABLE theme_observation DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM theme_observation WHERE run_id=$1 AND id=$2")
        .bind(evidence_run)
        .bind(&day.evidence().candidates[0].observation_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.comparison_news_day(&req, 0).await.is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_news_sources_empty_scan_and_all_rejected_keep_business_target_and_different_values(
    pool: PgPool,
) {
    let (store, _, old_evidence) = super::research_lineage::business_fixture(&pool).await;
    let old_theme = store.theme_request(old_evidence).await.unwrap();
    let base = store.report_request(old_theme.report_id).await.unwrap();
    let sources = DirectSources {
        market: pool.clone(),
        news: pool.clone(),
    };
    for rejected_only in [true, false] {
        if rejected_only {
            sqlx::query("DELETE FROM news_article WHERE public_id<>'bad'")
                .execute(&pool)
                .await
                .unwrap();
        } else {
            sqlx::query("DELETE FROM news_article")
                .execute(&pool)
                .await
                .unwrap();
        }
        let key = if rejected_only {
            "synthetic-comparison-news-rejected"
        } else {
            "synthetic-comparison-news-empty"
        };
        let base = recapture(&store, &sources, &base, key).await;
        let mut episode = source(&store, &sources, &base, &format!("{key}-source")).await;
        let mut theme = store.theme_request(episode.evidence_run_id).await.unwrap();
        theme.intent_key = format!("{key}-business");
        theme.business_context = old_theme.business_context.clone();
        let job = store.create_theme_job(&theme).await.unwrap();
        finish(&store, &FrozenEvidenceOnly, job.id).await;
        episode.evidence_run_id = job.id;
        let original = register_source(&store, &episode, &base, key).await;
        let day = store
            .comparison_news_day(&request(&original), 0)
            .await
            .unwrap();
        assert!(day.window().articles.is_empty() && day.window().candidates.is_empty());
        assert_eq!(day.evidence().scanned_articles, usize::from(rejected_only));
        let candidate = day
            .candidates()
            .iter()
            .find(|c| matches!(c.observation.origin, ThemeOrigin::BusinessTarget { .. }))
            .unwrap();
        let features = day.features(&candidate.sample_id).unwrap();
        assert_eq!(features.counts.related_events, 0);
        if rejected_only {
            assert!(features.cells.iter().all(|c| matches!(&c.value, ComparisonFeatureValue::Missing { reason } if reason == "news_source_rows_rejected")));
        } else {
            for (index, cell) in features.cells.iter().enumerate() {
                if [0, 1, 7].contains(&index) {
                    assert!(matches!(
                        cell.value,
                        ComparisonFeatureValue::KnownAbsence { .. }
                    ));
                } else {
                    assert!(matches!(
                        cell.value,
                        ComparisonFeatureValue::NotApplicable { .. }
                    ));
                }
                assert_eq!(cell.coverage.expected, Some(0));
            }
        }
    }
}

pub(super) async fn assert_empty(store: &PgStore, original: &ResearchView) {
    let day = store
        .comparison_news_day(&request(original), 0)
        .await
        .unwrap();
    assert!(day.candidates().is_empty());
    assert!(day.window().articles.is_empty() && day.window().candidates.is_empty());
    assert!(day.window().complete_scan);
    assert_eq!(day.evidence().scanned_articles, 0);
}
