//! Actual sealed SQL research pages with explicitly synthetic numeric cells, not feature extraction.
use super::{
    comparison_samples::{finish, request},
    research_registration::old_products,
    *,
};
use dx::{
    application::{
        comparison_cohorts::{
            ComparisonCohortBuilder, ComparisonCohortLedger, ComparisonScopeCounts,
        },
        comparison_samples::{
            ComparisonFeatureInput, ComparisonFeatureLedger, ComparisonLedgerBuilder,
        },
        research_pages::{ResearchPageRepository, ResearchPageRequest, ResearchSamplePage},
        research_queries::{ResearchQueryRepository, ResearchView, ResearchViewRequest},
        research_runs::ResearchRepository,
    },
    domain::{
        comparison_features::{
            ComparisonFeatureCell, ComparisonFeatureCoverage, ComparisonFeatureValue,
            ComparisonSourceReference,
        },
        comparison_models::comparison_model_schema,
        policy::content_hash,
        research_capabilities::{
            ResearchBaseline, ResearchCapabilityStatus, ResearchFeatureFamily,
        },
        research_labels::ResearchLabelValue,
        research_partitions::ResearchStage,
        research_request::ResearchTrack,
        time::TimeEvidence,
    },
};
use std::collections::BTreeMap;

pub(super) async fn pages(store: &PgStore, view: &ResearchView) -> Vec<ResearchSamplePage> {
    let mut result = Vec::new();
    for batch in &view.batches {
        result.push(
            store
                .research_sample_page(&ResearchPageRequest {
                    context: view.context.clone(),
                    batch: batch.plan.ordinal,
                })
                .await
                .unwrap(),
        );
    }
    result
}

pub(super) fn feature_ledger(
    view: &ResearchView,
    pages: &[ResearchSamplePage],
    missing_first_news: bool,
) -> ComparisonFeatureLedger {
    let request = request(view);
    let schema = comparison_model_schema(&view.capabilities, &request.rules).unwrap();
    let mut sources = BTreeMap::new();
    let mut inputs = Vec::new();
    for page in pages {
        let batch = page
            .batch
            .samples
            .iter()
            .map(|sample| {
                let at = sample.candidate.snapshot.context.as_of;
                let cells = schema
                    .definitions()
                    .iter()
                    .map(|definition| {
                        let source = ComparisonSourceReference {
                            family: definition.family,
                            source_key: format!(
                                "synthetic-cohort-numeric:{:?}:{at}",
                                definition.family
                            ),
                            root_hash: "a".repeat(64),
                            content_hash: "b".repeat(64),
                            source_as_of: at,
                            known_at: TimeEvidence::Trusted {
                                at,
                                evidence: "synthetic-cohort-test-only".into(),
                            },
                            received_at: at,
                            provenance: sample.candidate.snapshot.observation.provenance,
                        };
                        let key = source.fingerprint().unwrap();
                        sources.insert(key.clone(), source);
                        ComparisonFeatureCell {
                            key: definition.key.clone(),
                            value: if missing_first_news
                                && sample.ordinal == 0
                                && definition.family == ResearchFeatureFamily::News
                            {
                                ComparisonFeatureValue::Missing {
                                    reason: "synthetic_missing_first_news".into(),
                                }
                            } else {
                                ComparisonFeatureValue::Observed { value: "0".into() }
                            },
                            coverage: ComparisonFeatureCoverage {
                                covered: 1,
                                expected: Some(1),
                            },
                            sources: vec![key],
                        }
                    })
                    .collect();
                ComparisonFeatureInput {
                    sample_id: sample.candidate.sample_id.clone(),
                    cells,
                }
            })
            .collect::<Vec<_>>();
        inputs.push(batch);
    }
    let mut builder = ComparisonLedgerBuilder::new(
        &request,
        view,
        dx::BUILD_FINGERPRINT,
        schema.definitions().to_vec(),
        sources,
    )
    .unwrap();
    for (page, inputs) in pages.iter().zip(inputs) {
        builder.accept(page, inputs).unwrap();
    }
    builder.finish().unwrap()
}

fn select(
    view: &ResearchView,
    features: &ComparisonFeatureLedger,
    pages: &[ResearchSamplePage],
) -> ComparisonCohortLedger {
    let request = request(view);
    let mut builder =
        ComparisonCohortBuilder::new(&request, view, features, dx::BUILD_FINGERPRINT).unwrap();
    for page in pages {
        builder.accept(page).unwrap();
    }
    builder.finish().unwrap()
}

fn assert_scope_counts(scope: &ComparisonScopeCounts, view: &ResearchView) {
    assert_eq!(scope.all.registered, view.counts.registered);
    assert_eq!(scope.all.population, view.counts.population);
    assert_eq!(scope.all.outside_population, view.counts.outside_population);
    assert_eq!(
        scope.outside_partitions.registered,
        view.counts.outside_partitions
    );
    assert_eq!(scope.outside_partitions.known_labels, 0);
    assert_eq!(scope.outside_partitions.unknown_labels, 0);
    assert_eq!(
        scope.all.known_labels + scope.all.unknown_labels + scope.outside_partitions.registered,
        scope.all.registered
    );
    for stage in ResearchStage::ALL {
        let original = &view.counts.stages[&stage];
        let counts = &scope.stages[&stage];
        assert_eq!(counts.registered, original.registered);
        assert_eq!(counts.population, original.population);
        assert_eq!(counts.known_labels, original.known_labels);
        assert_eq!(counts.unknown_labels, original.unknown_labels);
        assert_eq!(
            counts.original_partition_eligible,
            original.partition_eligible
        );
    }
}

pub(super) fn assert_empty(view: &ResearchView) {
    let features = feature_ledger(view, &[], false);
    let result = select(view, &features, &[]);
    assert!(result.samples.is_empty());
    assert_eq!(result.summary.models.len(), 7);
    assert_eq!(result.summary.original_counts, view.counts);
    assert_scope_counts(&result.summary.common, view);
    for scope in result.summary.models.values() {
        assert_scope_counts(scope, view);
    }
    assert_eq!(result, select(view, &features, &[]));
    assert_eq!(result.content_hash, result.fingerprint().unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cohort_ledger_binds_all_original_rows_and_both_tracks_readonly(pool: PgPool) {
    let (store, mut original, id) = Box::pin(super::research_registration::registered(&pool)).await;
    let common = finish(&store, id).await;
    original.intent_key = "synthetic-detector-cohort".into();
    original.track = ResearchTrack::Detector;
    let detector_id = store.create_research_job(&original).await.unwrap().id;
    let detector = finish(&store, detector_id).await;
    let before = old_products(&pool).await;
    let registrations = [
        serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap(),
        serde_json::to_vec(&store.research_registration(detector_id).await.unwrap()).unwrap(),
    ];
    let options = (*pool.connect_options())
        .clone()
        .options([("default_transaction_read_only", "on")]);
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(options)
        .await
        .unwrap();
    let reader = PgStore::new(single.clone());
    let mut outputs = Vec::new();
    for view in [&common, &detector] {
        let fixed = reader.research_fixed_view(&view.context).await.unwrap();
        assert_eq!(&fixed, view);
        let pages = pages(&reader, view).await;
        let features = feature_ledger(view, &pages, true);
        let result = select(view, &features, &pages);
        assert_eq!(result, select(view, &features, &pages));
        assert_eq!(result.content_hash, result.fingerprint().unwrap());
        assert_eq!(result.samples.len(), view.counts.registered);
        assert!(result.samples.len() > 1);
        assert_eq!(
            result.summary.model_capabilities,
            view.capabilities.baselines
        );
        assert_eq!(result.summary.track, view.configuration.track);
        assert!(!result.summary.research_eligible);
        assert!(result.summary.limited_scope);
        assert_scope_counts(&result.summary.common, view);
        assert!(result.summary.common.all.known_labels > 0);
        assert!(result.summary.common.all.unknown_labels > 0);
        for (baseline, scope) in &result.summary.models {
            assert_scope_counts(scope, view);
            if view.capabilities.baselines[baseline].status == ResearchCapabilityStatus::Unsupported
            {
                assert_eq!(scope.all.prediction_input_eligible, 0);
                assert!(!result.summary.common_models.contains(baseline));
            } else if view.configuration.track == ResearchTrack::Common {
                assert_eq!(
                    scope.all.prediction_input_eligible,
                    result.summary.common.all.prediction_input_eligible
                );
                assert_eq!(
                    scope.all.label_use_eligible,
                    result.summary.common.all.label_use_eligible
                );
            }
        }
        for sample in pages.iter().flat_map(|p| &p.batch.samples) {
            let row = &result.samples[sample.ordinal];
            assert_eq!(row.ordinal, sample.ordinal);
            assert_eq!(row.original_sample_hash, sample.content_hash);
            assert_eq!(
                row.feature_row_hash,
                features.samples[sample.ordinal].content_hash
            );
            assert_eq!(row.selection.sample_id, sample.candidate.sample_id);
            assert_eq!(row.selection.original_isolation, sample.isolation);
            assert_eq!(
                row.selection.original_label_hash,
                sample
                    .outcome
                    .label
                    .as_ref()
                    .map(|l| l.content_hash.clone())
            );
            assert_eq!(row.original_dependency, sample.dependency);
        }
        assert!(result.samples.iter().any(|r| {
            !r.selection.label_known
                && r.selection
                    .models
                    .values()
                    .any(|m| m.prediction_input_eligible && !m.label_use_eligible)
        }));
        outputs.push(result);
    }
    assert!(
        !outputs[0].samples[0].selection.models[&ResearchBaseline::B0].prediction_input_eligible
    );
    assert!(
        outputs[1].samples[0].selection.models[&ResearchBaseline::B0].prediction_input_eligible
    );
    assert!(
        outputs[1].summary.models[&ResearchBaseline::B0]
            .all
            .label_use_eligible
            > 0
    );
    assert!(
        outputs[1]
            .summary
            .limitations
            .iter()
            .any(|l| l == "detector_model_specific_cohorts_not_incremental_comparison")
    );
    assert_eq!(old_products(&pool).await, before);
    for (index, id) in [id, detector_id].into_iter().enumerate() {
        assert_eq!(
            serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap(),
            registrations[index]
        );
    }
    single.close().await;
}

fn rehash(features: &mut ComparisonFeatureLedger) {
    for row in &mut features.samples {
        row.feature_hash = row.feature_fingerprint().unwrap();
        row.content_hash = row.fingerprint().unwrap();
    }
    features.content_hash = features.fingerprint().unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cohort_ledger_rejects_rehashed_original_changes_without_advancing_pages(
    pool: PgPool,
) {
    let (store, _, id) = Box::pin(super::research_registration::registered(&pool)).await;
    let view = finish(&store, id).await;
    let pages = pages(&store, &view).await;
    let features = feature_ledger(&view, &pages, false);
    let request = request(&view);
    let before = old_products(&pool).await;
    assert!(
        ComparisonCohortBuilder::new(&request, &view, &features, dx::BUILD_FINGERPRINT)
            .unwrap()
            .finish()
            .is_err()
    );
    for variant in 0..7 {
        let mut altered = features.clone();
        match variant {
            0 => altered.samples[0].original.dependency.combined_group_id = "f".repeat(64),
            1 => {
                altered.samples[0].original.isolation.partition_eligible =
                    !altered.samples[0].original.isolation.partition_eligible
            }
            2 => {
                altered.samples[0]
                    .original
                    .outcome
                    .label
                    .as_mut()
                    .unwrap()
                    .value = Some(ResearchLabelValue::Continuous {
                    value: "999".into(),
                })
            }
            3 => altered.samples[0].original.member_count += 1,
            4 => altered.samples.swap(0, 1),
            5 => altered.samples[1] = altered.samples[0].clone(),
            _ => {
                altered.samples[0].original.population_member =
                    !altered.samples[0].original.population_member
            }
        }
        rehash(&mut altered);
        let mut builder =
            ComparisonCohortBuilder::new(&request, &view, &altered, dx::BUILD_FINGERPRINT).unwrap();
        assert!(builder.accept(&pages[0]).is_err(), "variant {variant}");
        assert!(builder.finish().is_err());
    }
    for variant in 0..4 {
        let mut page = pages[0].clone();
        match variant {
            0 => {
                page.batch.samples.pop();
            }
            1 => page.batch.samples.swap(0, 1),
            2 => page.context.read_as_of += chrono::Duration::seconds(1),
            _ => {
                page.batch.samples[0].dependency.combined_group_id = "e".repeat(64);
                page.batch.samples[0].content_hash = page.batch.samples[0]
                    .fingerprint(&view.configuration.rules)
                    .unwrap();
            }
        }
        page.batch.content_hash = page.batch.fingerprint(&view.configuration.rules).unwrap();
        let mut builder =
            ComparisonCohortBuilder::new(&request, &view, &features, dx::BUILD_FINGERPRINT)
                .unwrap();
        assert!(builder.accept(&page).is_err());
        for original in &pages {
            builder.accept(original).unwrap();
        }
        assert!(builder.accept(&pages[0]).is_err());
        assert_eq!(builder.finish().unwrap(), select(&view, &features, &pages));
    }
    assert_eq!(old_products(&pool).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cohort_ledger_rejects_partial_wrong_schema_build_counts_and_source_inventory(
    pool: PgPool,
) {
    let (store, _, id) = Box::pin(super::research_registration::registered(&pool)).await;
    let registration = store.research_registration(id).await.unwrap();
    let read = ResearchViewRequest {
        job_id: id,
        read_as_of: registration.registered_at + chrono::Duration::days(1),
        through_batches: None,
        include_result: true,
    };
    let queued = store.research_view(&read).await.unwrap();
    let full = finish(&store, id).await;
    let pages = pages(&store, &full).await;
    let features = feature_ledger(&full, &pages, false);
    let request = request(&full);
    assert!(
        ComparisonCohortBuilder::new(&request, &queued, &features, dx::BUILD_FINGERPRINT).is_err()
    );
    let partial = store
        .research_view(&ResearchViewRequest {
            include_result: false,
            ..read
        })
        .await
        .unwrap();
    assert!(
        ComparisonCohortBuilder::new(&request, &partial, &features, dx::BUILD_FINGERPRINT).is_err()
    );
    assert!(ComparisonCohortBuilder::new(&request, &full, &features, &"f".repeat(64)).is_err());
    for variant in 0..5 {
        let mut changed = features.clone();
        match variant {
            0 => {
                changed.samples.pop();
            }
            1 => changed.counts.population += 1,
            2 => {
                changed.definitions[0].formula = "synthetic_unregistered_formula_v1".into();
                changed.schema_hash = content_hash(&(
                    dx::domain::comparison_features::COMPARISON_FEATURE_VERSION,
                    &changed.definitions,
                ))
                .unwrap();
                for row in &mut changed.samples {
                    row.schema_hash = changed.schema_hash.clone();
                }
            }
            3 => changed.schema_version = "unregistered_features".into(),
            _ => {
                changed.sources.values_mut().next().unwrap().root_hash = "e".repeat(64);
            }
        }
        rehash(&mut changed);
        assert!(
            ComparisonCohortBuilder::new(&request, &full, &changed, dx::BUILD_FINGERPRINT).is_err(),
            "variant {variant}"
        );
    }
    let result = select(&full, &features, &pages);
    assert_eq!(result.summary.original, full.context);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cohort_ledger_preserves_business_and_outside_partition_denominators(
    pool: PgPool,
) {
    let (store, mut original, _) = Box::pin(super::research_lineage::business_fixture(&pool)).await;
    for part in [
        &mut original.partitions.train,
        &mut original.partitions.tune,
        &mut original.partitions.calibration,
        &mut original.partitions.test,
    ] {
        part.start += chrono::Duration::days(300);
        part.end += chrono::Duration::days(300);
        part.label_read_as_of += chrono::Duration::days(300);
    }
    original.intent_key = "synthetic-outside-cohort".into();
    original.track = ResearchTrack::Detector;
    let id = store.create_research_job(&original).await.unwrap().id;
    let view = finish(&store, id).await;
    let before = old_products(&pool).await;
    let pages = pages(&store, &view).await;
    let features = feature_ledger(&view, &pages, false);
    let result = select(&view, &features, &pages);
    assert_eq!(view.counts.outside_population, 1);
    assert_eq!(view.counts.outside_partitions, view.counts.registered);
    for scope in std::iter::once(&result.summary.common).chain(result.summary.models.values()) {
        assert_scope_counts(scope, &view);
        assert_eq!(scope.all.prediction_input_eligible, 0);
        assert_eq!(scope.all.label_use_eligible, 0);
        assert_eq!(scope.all.known_labels, 0);
        assert_eq!(scope.all.unknown_labels, 0);
    }
    assert_eq!(result.samples.len(), view.counts.registered);
    assert!(
        result
            .samples
            .iter()
            .any(|s| !s.selection.original_isolation.interval.population_member)
    );
    super::comparison_detection::assert_pages(&view, &pages);
    let actual = super::comparison_feature_range::assert_pages(&store, &view, &pages).await;
    assert_eq!(
        actual
            .cohorts()
            .summary
            .common
            .all
            .prediction_input_eligible,
        0
    );
    assert_eq!(
        actual
            .cohorts()
            .summary
            .common
            .outside_partitions
            .registered,
        view.counts.registered
    );
    super::comparison_frozen_inputs::assert_freeze(&request(&view), &view, actual, &pages);
    assert_eq!(old_products(&pool).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_cohort_ledger_crosses_real_sample_pages_and_keeps_failed_prefix_atomic(
    pool: PgPool,
) {
    use dx::{
        application::history_runs::HistoryRepository, domain::history_request::HistoryRunRequest,
    };
    let (store, sources, base) = m1::fixture(&pool).await;
    sqlx::query("INSERT INTO news_article(public_id,source,source_item_id,published_at,title,content,source_url) SELECT 'cohort-pages-'||i,'synthetic','cohort-pages-'||i,'2026-10-09 02:00:00Z'::timestamptz,'000001.SZ 签订'||i||'万元订单。','000001.SZ 签订'||i||'万元订单。',NULL FROM generate_series(1,132) i").execute(&pool).await.unwrap();
    let selected = next_day(&pool, &store, &sources, &base, 1, false).await;
    let calendar:serde_json::Value=sqlx::query_scalar("SELECT i.payload->'calendar' FROM candidate_report_intent i JOIN theme_evidence_run e ON e.report_id=i.job_id WHERE e.id=$1").bind(selected.evidence_run_id).fetch_one(&pool).await.unwrap();
    let mut history:HistoryRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-cohort-page-history","sources":[{"evidence_run_id":selected.evidence_run_id,"as_of":selected.context.as_of}],"calendar":calendar,"previous_episode_run_id":null})).unwrap();
    history.retry.lease_seconds = 300;
    let parent = store.create_history_job(&history).await.unwrap();
    let (_sender, stop) = watch::channel(false);
    tokio::time::timeout(std::time::Duration::from_secs(360), async {
        for _ in 0..1500 {
            let state = store.m1_job(parent.id).await.unwrap();
            if state.checkpoint == 1 {
                return;
            }
            assert!(
                !["failed", "cancelled"].contains(&state.state.as_str()),
                "{:?}",
                state.last_error
            );
            run_m1_worker(
                &store,
                &FrozenEvidenceOnly,
                stop.clone(),
                true,
                Some(parent.id),
            )
            .await
            .unwrap();
        }
        panic!("synthetic cohort history exceeded invocation budget");
    })
    .await
    .expect("synthetic cohort history exceeded 360 seconds");
    let req = super::research_sources::request(&[super::research_sources::view(
        &store,
        parent.id,
        0,
        selected.context.as_of,
    )
    .await]);
    let id = store.create_research_job(&req).await.unwrap().id;
    let view = finish(&store, id).await;
    let pages = pages(&store, &view).await;
    assert!(pages.len() >= 2);
    assert_eq!(pages[0].batch.samples.len(), 128);
    let before = old_products(&pool).await;
    let features = feature_ledger(&view, &pages, false);
    let request = request(&view);
    let mut incomplete =
        ComparisonCohortBuilder::new(&request, &view, &features, dx::BUILD_FINGERPRINT).unwrap();
    incomplete.accept(&pages[0]).unwrap();
    assert!(incomplete.finish().is_err());
    let mut builder =
        ComparisonCohortBuilder::new(&request, &view, &features, dx::BUILD_FINGERPRINT).unwrap();
    assert!(builder.accept(&pages[1]).is_err());
    builder.accept(&pages[0]).unwrap();
    assert!(builder.accept(&pages[0]).is_err());
    let mut corrupted = pages[1].clone();
    corrupted.next_batch = Some(999);
    assert!(builder.accept(&corrupted).is_err());
    for page in pages.iter().skip(1) {
        builder.accept(page).unwrap();
    }
    let result = builder.finish().unwrap();
    assert_eq!(result, select(&view, &features, &pages));
    assert_eq!(result.samples.len(), view.counts.registered);
    assert_scope_counts(&result.summary.common, &view);
    super::comparison_detection::assert_pages(&view, &pages);
    let actual = super::comparison_feature_range::assert_pages(&store, &view, &pages).await;
    assert!(actual.features().samples.len() > 128);
    super::comparison_frozen_inputs::assert_freeze(&request, &view, actual, &pages);
    super::comparison_statistics_preparation::assert_two_pages(&pool, &store, &request).await;
    assert_eq!(old_products(&pool).await, before);
}
