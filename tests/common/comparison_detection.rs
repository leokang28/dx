//! Real PostgreSQL sealed research pages; numeric feature values are explicitly synthetic.
use super::{
    comparison_cohorts::{feature_ledger, pages},
    comparison_samples::{finish, request},
    research_registration::old_products,
    *,
};
use dx::{
    application::{
        comparison_detection::{
            ComparisonDetectionLedger, ComparisonDetectionLedgerBuilder, ComparisonDetectionModels,
            ComparisonDetectionPage, ComparisonLinearInputProof,
        },
        comparison_samples::{ComparisonFeatureLedger, ComparisonSampleFeatures},
        research_pages::ResearchSamplePage,
        research_queries::{ResearchQueryRepository, ResearchView, ResearchViewRequest},
        research_runs::ResearchRepository,
    },
    domain::{
        comparison_b0::{ComparisonB0Builder, ComparisonB0Input, ComparisonB0Model},
        comparison_cohorts::ComparisonCohortInput,
        comparison_features::ComparisonFeatureValue,
        comparison_linear::{
            ComparisonLinearCandidates, fit_b1_candidates, fit_b2_candidates, fit_b3_candidates,
            fit_b4_candidates, fit_b5_candidates, fit_b6_candidates,
        },
        comparison_models::comparison_model_schema,
        comparison_rules::ComparisonRules,
        comparison_scaling::{ComparisonScalingBuilder, ComparisonScalingInput},
        comparison_statistics::{
            ComparisonStatistics, ComparisonStatisticsBatch, ComparisonStatisticsBuilder,
            ComparisonStatisticsContext, ComparisonStatisticsInput, calculate_statistics_batch,
        },
        comparison_tuning::{ComparisonTuningBuilder, ComparisonTuningSelection},
        research_capabilities::ResearchBaseline,
        research_partitions::ResearchStage,
        research_request::ResearchTrack,
    },
};

fn input(row: &ComparisonSampleFeatures) -> ComparisonScalingInput<'_> {
    ComparisonScalingInput {
        ordinal: row.original.ordinal,
        row: ComparisonCohortInput {
            context: &row.original.context,
            cells: &row.cells,
            isolation: &row.original.isolation,
            label: row.original.outcome.label.as_ref(),
        },
    }
}
fn inputs(rows: &[ComparisonSampleFeatures]) -> Vec<ComparisonStatisticsInput<'_>> {
    rows.iter()
        .map(|row| ComparisonStatisticsInput {
            sample: input(row),
            dependency: &row.original.dependency,
        })
        .collect()
}
struct Linear {
    model: ComparisonLinearCandidates,
    selection: ComparisonTuningSelection,
    statistics: ComparisonStatistics,
    batches: Vec<ComparisonStatisticsBatch>,
}
struct Models {
    b0: ComparisonB0Model,
    linear: Vec<Linear>,
}
impl Models {
    fn new(view: &ResearchView, features: &ComparisonFeatureLedger) -> Self {
        let rules = ComparisonRules::baseline();
        let schema = comparison_model_schema(&view.capabilities, &rules).unwrap();
        let target = &view.configuration.target;
        let track = view.configuration.track;
        let count = features.samples.len();
        let mut b0 =
            ComparisonB0Builder::new(&view.capabilities, target, track, count, &rules).unwrap();
        for rows in features.samples.chunks(rules.statistics_batch_size) {
            b0.accept(
                &rows
                    .iter()
                    .map(|row| ComparisonB0Input {
                        ordinal: row.original.ordinal,
                        row: input(row).row,
                    })
                    .collect::<Vec<_>>(),
                &features.sources,
            )
            .unwrap();
        }
        let b0 = b0.finish().unwrap();
        let mut linear = vec![];
        let fitters = [
            fit_b1_candidates,
            fit_b2_candidates,
            fit_b3_candidates,
            fit_b4_candidates,
            fit_b5_candidates,
            fit_b6_candidates,
        ];
        for (baseline, fit) in ResearchBaseline::ALL[1..].iter().zip(fitters) {
            let mut scale =
                ComparisonScalingBuilder::new(&schema, track, *baseline, count, &rules).unwrap();
            for rows in features.samples.chunks(rules.statistics_batch_size) {
                scale
                    .accept(
                        &rows.iter().map(input).collect::<Vec<_>>(),
                        &features.sources,
                    )
                    .unwrap();
            }
            let scaler = scale.finish().unwrap();
            let context = ComparisonStatisticsContext {
                schema: &schema,
                scaler: &scaler,
                target,
                expected_samples: count,
                rules: &rules,
            };
            let batches: Vec<_> = features
                .samples
                .chunks(rules.statistics_batch_size)
                .enumerate()
                .map(|(i, rows)| {
                    calculate_statistics_batch(context, i, &inputs(rows), &features.sources)
                        .unwrap()
                })
                .collect();
            let mut stats = ComparisonStatisticsBuilder::new(context).unwrap();
            for batch in &batches {
                stats.accept(batch).unwrap();
            }
            let statistics = stats.finish().unwrap();
            let model = fit(&view.capabilities, context, &statistics).unwrap();
            let mut tune = ComparisonTuningBuilder::new(&model, context, &statistics).unwrap();
            for (batch, rows) in batches
                .iter()
                .zip(features.samples.chunks(rules.statistics_batch_size))
            {
                tune.accept(batch, &inputs(rows), &features.sources)
                    .unwrap();
            }
            let selection = tune.finish().unwrap();
            linear.push(Linear {
                model,
                selection,
                statistics,
                batches,
            });
        }
        Self { b0, linear }
    }
    fn proofs(&self) -> Vec<ComparisonLinearInputProof<'_>> {
        self.linear
            .iter()
            .map(|row| ComparisonLinearInputProof {
                model: &row.model,
                selection: &row.selection,
                statistics: &row.statistics,
                batches: &row.batches,
            })
            .collect()
    }
}
fn collect(
    view: &ResearchView,
    features: &ComparisonFeatureLedger,
    pages: &[ResearchSamplePage],
) -> (ComparisonDetectionLedger, Vec<ComparisonDetectionPage>) {
    let request = request(view);
    let models = Models::new(view, features);
    let proofs = models.proofs();
    let mut builder = ComparisonDetectionLedgerBuilder::new(
        &request,
        view,
        features,
        ComparisonDetectionModels {
            b0: &models.b0,
            linear: &proofs,
        },
        dx::BUILD_FINGERPRINT,
    )
    .unwrap();
    let result: Vec<ComparisonDetectionPage> = pages
        .iter()
        .map(|page| builder.accept(page).unwrap())
        .collect();
    let ledger = builder.finish().unwrap();
    assert_delay(&ledger, &result);
    (ledger, result)
}
fn assert_delay(ledger: &ComparisonDetectionLedger, pages: &[ComparisonDetectionPage]) {
    use dx::application::comparison_delay::ComparisonDelayLedgerBuilder;
    let collect = || {
        let mut builder = ComparisonDelayLedgerBuilder::new(ledger);
        for page in pages {
            builder.accept(page).unwrap();
        }
        builder.finish().unwrap()
    };
    let delay = collect();
    assert_eq!(delay.original_detection_hash(), ledger.content_hash());
    assert_eq!(
        delay.summary().registered_samples(),
        ledger.original_counts().registered
    );
    assert_eq!(delay.summary().detectors().len(), 8);
    assert_eq!(delay.summary().event_lead_lag(), None);
    assert_eq!(
        delay.summary().event_lead_lag_reason(),
        "no_event_onset_evidence"
    );
    assert!(!delay.summary().research_eligible());
    let expected_ids: std::collections::BTreeSet<_> = pages
        .iter()
        .flat_map(|p| p.samples())
        .map(|r| r.episode_id.as_str())
        .collect();
    assert_eq!(
        delay
            .summary()
            .episodes()
            .iter()
            .map(|e| e.episode_id.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        expected_ids
    );
    assert_eq!(
        delay
            .summary()
            .episodes()
            .iter()
            .map(|e| e.registered)
            .sum::<usize>(),
        ledger.original_counts().registered
    );
    assert_eq!(
        delay
            .summary()
            .episodes()
            .iter()
            .map(|e| e.population)
            .sum::<usize>(),
        ledger.original_counts().population
    );
    for episode in delay.summary().episodes() {
        assert_eq!(episode.reference.is_some(), episode.population > 0);
        assert_eq!(
            episode
                .scopes
                .iter()
                .map(|scope| scope.detectors[0].counts.registered)
                .sum::<usize>(),
            episode.registered
        );
        if let Some(reference) = &episode.reference {
            assert!(pages.iter().flat_map(|p| p.samples()).any(|r| {
                r.episode_id == episode.episode_id
                    && r.snapshot_id == reference.snapshot_id
                    && r.triggers[0].sample_id() == reference.sample_id
                    && r.triggers[0].context().trigger_at == reference.trigger_at
                    && r.triggers[0]
                        .original_isolation()
                        .interval
                        .population_member
            }));
        }
    }
    assert_eq!(delay, collect());
    if !pages.is_empty() {
        assert!(ComparisonDelayLedgerBuilder::new(ledger).finish().is_err());
        let mut builder = ComparisonDelayLedgerBuilder::new(ledger);
        if pages.len() > 1 {
            assert!(builder.accept(&pages[1]).is_err());
        }
        builder.accept(&pages[0]).unwrap();
        assert!(builder.accept(&pages[0]).is_err());
        for page in &pages[1..] {
            builder.accept(page).unwrap();
        }
        assert_eq!(delay, builder.finish().unwrap());
    }
}

fn rehash(features: &mut ComparisonFeatureLedger) {
    for row in &mut features.samples {
        row.feature_hash = row.feature_fingerprint().unwrap();
        row.content_hash = row.fingerprint().unwrap();
    }
    features.content_hash = features.fingerprint().unwrap();
}
fn assert_counts(ledger: &ComparisonDetectionLedger, view: &ResearchView) {
    assert_eq!(ledger.original(), &view.context);
    assert_eq!(ledger.original_counts(), &view.counts);
    assert_eq!(ledger.page_hashes().len(), view.batches.len());
    let summary = ledger.detection();
    assert!(!summary.research_eligible());
    assert_eq!(summary.declared_sample_count(), view.counts.registered);
    assert_eq!(summary.detectors().len(), 8);
    assert_eq!(
        summary.source_dates().len(),
        view.capabilities.sources.len()
    );
    for detector in summary.detectors() {
        assert_eq!(detector.total.all.registered, view.counts.registered);
        assert_eq!(detector.total.all.population, view.counts.population);
        assert_eq!(
            detector.total.all.outside_population,
            view.counts.outside_population
        );
        assert_eq!(
            detector.total.outside_partitions.registered,
            view.counts.outside_partitions
        );
        for stage in ResearchStage::ALL {
            let counts = &detector.total.stages[&stage].counts;
            let original = &view.counts.stages[&stage];
            assert_eq!(
                (
                    counts.registered,
                    counts.population,
                    counts.known_labels,
                    counts.unknown_labels
                ),
                (
                    original.registered,
                    original.population,
                    original.known_labels,
                    original.unknown_labels
                )
            );
        }
        assert_eq!(
            detector
                .days
                .values()
                .map(|day| day.all.registered)
                .sum::<usize>(),
            view.counts.registered
        );
    }
}

pub(super) fn assert_empty(view: &ResearchView) {
    let features = feature_ledger(view, &[], false);
    let (result, pages) = collect(view, &features, &[]);
    assert!(pages.is_empty());
    assert_counts(&result, view);
    assert_eq!((result, pages), collect(view, &features, &[]));
}

pub(super) fn assert_pages(view: &ResearchView, originals: &[ResearchSamplePage]) {
    let features = feature_ledger(view, originals, false);
    let (result, pages) = collect(view, &features, originals);
    assert_counts(&result, view);
    assert_eq!((result.clone(), pages), collect(view, &features, originals));
    let request = request(view);
    let models = Models::new(view, &features);
    let proofs = models.proofs();
    let new = || {
        ComparisonDetectionLedgerBuilder::new(
            &request,
            view,
            &features,
            ComparisonDetectionModels {
                b0: &models.b0,
                linear: &proofs,
            },
            dx::BUILD_FINGERPRINT,
        )
        .unwrap()
    };
    if originals.len() > 1 {
        let mut incomplete = new();
        incomplete.accept(&originals[0]).unwrap();
        assert!(incomplete.finish().is_err());
        let mut builder = new();
        assert!(builder.accept(&originals[1]).is_err());
        builder.accept(&originals[0]).unwrap();
        assert!(builder.accept(&originals[0]).is_err());
        let mut bad = originals[1].clone();
        bad.next_batch = Some(999);
        assert!(builder.accept(&bad).is_err());
        for page in &originals[1..] {
            builder.accept(page).unwrap();
        }
        assert_eq!(builder.finish().unwrap(), result);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_detection_binding_preserves_all_pages_both_tracks_and_old_products(
    pool: PgPool,
) {
    let (store, mut original, id) = Box::pin(super::research_registration::registered(&pool)).await;
    let common = finish(&store, id).await;
    original.intent_key = "synthetic-detection-track".into();
    original.track = ResearchTrack::Detector;
    let detector_id = store.create_research_job(&original).await.unwrap().id;
    let detector = finish(&store, detector_id).await;
    let before = old_products(&pool).await;
    let registrations = [
        serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap(),
        serde_json::to_vec(&store.research_registration(detector_id).await.unwrap()).unwrap(),
    ];
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let readonly = PgStore::new(single.clone());
    let mut previous_page: Option<ComparisonDetectionPage> = None;
    for expected in [common, detector] {
        let view = readonly
            .research_view(&ResearchViewRequest {
                job_id: expected.context.job_id,
                read_as_of: expected.context.read_as_of,
                through_batches: None,
                include_result: true,
            })
            .await
            .unwrap();
        let originals = pages(&readonly, &view).await;
        let features = feature_ledger(&view, &originals, true);
        let (result, output) = collect(&view, &features, &originals);
        assert_counts(&result, &view);
        if let Some(foreign) = &previous_page {
            let mut delay =
                dx::application::comparison_delay::ComparisonDelayLedgerBuilder::new(&result);
            assert!(delay.accept(foreign).is_err());
            for page in &output {
                delay.accept(page).unwrap();
            }
            assert_eq!(
                delay.finish().unwrap().summary().registered_samples(),
                view.counts.registered
            );
        }
        previous_page = output.first().cloned();
        for (page, source) in output.iter().zip(&originals) {
            assert_eq!(page.ordinal(), source.batch.ordinal);
            assert_eq!(page.content_hash(), result.page_hashes()[page.ordinal()]);
            for (row, original) in page.samples().iter().zip(&source.batch.samples) {
                assert_eq!(row.original_sample_hash, original.content_hash);
                assert_eq!(row.snapshot_id, original.candidate.snapshot.snapshot_id);
                assert_eq!(row.episode_id, original.candidate.snapshot.episode_id);
                assert_eq!(
                    row.feature_row_hash,
                    features.samples[row.ordinal].content_hash
                );
                assert_eq!(row.triggers.len(), 7);
                for trigger in &row.triggers {
                    assert_eq!(trigger.original_label(), original.outcome.label.as_ref());
                    assert_eq!(trigger.original_isolation(), &original.isolation);
                }
            }
        }
        assert_eq!((result, output), collect(&view, &features, &originals));
    }
    single.close().await;
    assert_eq!(old_products(&pool).await, before);
    assert_eq!(
        registrations,
        [
            serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap(),
            serde_json::to_vec(&store.research_registration(detector_id).await.unwrap()).unwrap()
        ]
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_detection_binding_rejects_rehashed_original_changes_atomically(pool: PgPool) {
    let (store, _, id) = Box::pin(super::research_registration::registered(&pool)).await;
    let view = finish(&store, id).await;
    let originals = pages(&store, &view).await;
    let features = feature_ledger(&view, &originals, false);
    let request = request(&view);
    let models = Models::new(&view, &features);
    let proofs = models.proofs();
    let mut builder = ComparisonDetectionLedgerBuilder::new(
        &request,
        &view,
        &features,
        ComparisonDetectionModels {
            b0: &models.b0,
            linear: &proofs,
        },
        dx::BUILD_FINGERPRINT,
    )
    .unwrap();
    for variant in 0..5 {
        let mut bad = originals[0].clone();
        match variant {
            0 => {
                bad.batch.samples.pop();
            }
            1 => bad.batch.samples[0].candidate.snapshot.episode_id = "a".repeat(64),
            2 => {
                bad.batch.samples[0].isolation.partition_eligible =
                    !bad.batch.samples[0].isolation.partition_eligible
            }
            3 => bad.batch.samples[0]
                .outcome
                .label
                .as_mut()
                .unwrap()
                .reasons
                .push("synthetic_modified_label".into()),
            _ => bad.context.source_index_hash = "b".repeat(64),
        }
        // Self-consistent local body roots still cannot replace the sealed publication root.
        for row in &mut bad.batch.samples {
            if let Some(label) = &mut row.outcome.label {
                label.content_hash = label.fingerprint().unwrap();
            }
            row.content_hash = row.fingerprint(&view.configuration.rules).unwrap();
        }
        bad.batch.content_hash = bad.batch.fingerprint(&view.configuration.rules).unwrap();
        assert!(builder.accept(&bad).is_err(), "variant {variant}");
    }
    for page in &originals {
        builder.accept(page).unwrap();
    }
    assert_eq!(
        builder.finish().unwrap(),
        collect(&view, &features, &originals).0
    );
    // Even valid models fitted to a rehashed feature declaration cannot authorize a changed episode.
    let mut changed = features.clone();
    changed.samples[0].original.episode_id = "c".repeat(64);
    rehash(&mut changed);
    let foreign = Models::new(&view, &changed);
    let foreign_proofs = foreign.proofs();
    let mut builder = ComparisonDetectionLedgerBuilder::new(
        &request,
        &view,
        &changed,
        ComparisonDetectionModels {
            b0: &foreign.b0,
            linear: &foreign_proofs,
        },
        dx::BUILD_FINGERPRINT,
    )
    .unwrap();
    assert!(builder.accept(&originals[0]).is_err());
    assert!(builder.finish().is_err());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_detection_binding_rejects_equal_count_foreign_models_and_incomplete_proofs(
    pool: PgPool,
) {
    let (store, _, id) = Box::pin(super::research_registration::registered(&pool)).await;
    let view = finish(&store, id).await;
    let originals = pages(&store, &view).await;
    let features = feature_ledger(&view, &originals, false);
    let request = request(&view);
    let models = Models::new(&view, &features);
    let mut changed = features.clone();
    changed.samples[0].cells[0].value = ComparisonFeatureValue::Observed {
        value: "0.1".into(),
    };
    rehash(&mut changed);
    let foreign = Models::new(&view, &changed);
    assert_eq!(
        models.b0.registered_samples(),
        foreign.b0.registered_samples()
    );
    assert_ne!(models.b0.content_hash(), foreign.b0.content_hash());
    for variant in 0..7 {
        let mut proofs = models.proofs();
        let mut b0 = &models.b0;
        match variant {
            0 => b0 = &foreign.b0,
            1 => proofs[0] = foreign.proofs()[0],
            2 => {
                proofs.pop();
            }
            3 => proofs.swap(0, 1),
            4 => proofs[0].batches = &[],
            5 => proofs[0].selection = &foreign.linear[0].selection,
            _ => proofs[0].statistics = &foreign.linear[0].statistics,
        }
        assert!(
            ComparisonDetectionLedgerBuilder::new(
                &request,
                &view,
                &features,
                ComparisonDetectionModels {
                    b0,
                    linear: &proofs
                },
                dx::BUILD_FINGERPRINT
            )
            .is_err(),
            "variant {variant}"
        );
    }
    // Original statistics audit detects a future/input change even when no training rows exist.
    let proofs = models.proofs();
    assert!(
        ComparisonDetectionLedgerBuilder::new(
            &request,
            &view,
            &changed,
            ComparisonDetectionModels {
                b0: &foreign.b0,
                linear: &proofs
            },
            dx::BUILD_FINGERPRINT
        )
        .is_err()
    );
    assert_counts(&collect(&view, &features, &originals).0, &view);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_detection_binding_rejects_partial_view_and_unbound_feature_metadata(
    pool: PgPool,
) {
    let (store, _, id) = Box::pin(super::research_registration::registered(&pool)).await;
    let queued = store
        .research_view(&ResearchViewRequest {
            job_id: id,
            read_as_of: store.research_registration(id).await.unwrap().registered_at
                + chrono::Duration::days(1),
            through_batches: None,
            include_result: false,
        })
        .await
        .unwrap();
    let view = finish(&store, id).await;
    let originals = pages(&store, &view).await;
    let features = feature_ledger(&view, &originals, false);
    let request = request(&view);
    let models = Models::new(&view, &features);
    let proofs = models.proofs();
    let inputs = ComparisonDetectionModels {
        b0: &models.b0,
        linear: &proofs,
    };
    assert!(
        ComparisonDetectionLedgerBuilder::new(
            &request,
            &queued,
            &features,
            inputs,
            dx::BUILD_FINGERPRINT
        )
        .is_err()
    );
    assert!(
        ComparisonDetectionLedgerBuilder::new(&request, &view, &features, inputs, &"f".repeat(64))
            .is_err()
    );
    let mut partial = view.clone();
    partial.partial = true;
    assert!(
        ComparisonDetectionLedgerBuilder::new(
            &request,
            &partial,
            &features,
            inputs,
            dx::BUILD_FINGERPRINT
        )
        .is_err()
    );
    for variant in 0..4 {
        let mut changed = features.clone();
        match variant {
            0 => {
                changed.samples.pop();
            }
            1 => changed.counts.registered += 1,
            2 => changed.request_hash = "d".repeat(64),
            _ => changed.schema_hash = "e".repeat(64),
        }
        changed.content_hash = changed.fingerprint().unwrap();
        assert!(
            ComparisonDetectionLedgerBuilder::new(
                &request,
                &view,
                &changed,
                inputs,
                dx::BUILD_FINGERPRINT
            )
            .is_err()
        );
    }
    assert!(
        ComparisonDetectionLedgerBuilder::new(
            &request,
            &view,
            &features,
            inputs,
            dx::BUILD_FINGERPRINT
        )
        .unwrap()
        .finish()
        .is_err()
    );
}
