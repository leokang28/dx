//! Complete synthetic SQL-backed original pages; feature extraction itself is a later task.
use super::*;
use dx::{
    application::{
        comparison_request::ComparisonRequest,
        comparison_samples::{
            ComparisonFeatureInput, ComparisonFeatureLedger, ComparisonLedgerBuilder,
        },
        research_pages::{ResearchPageRepository, ResearchPageRequest, ResearchSamplePage},
        research_queries::{ResearchQueryRepository, ResearchView, ResearchViewRequest},
        research_runs::ResearchRepository,
    },
    domain::{
        comparison_features::{
            ComparisonFeatureCell, ComparisonFeatureCoverage, ComparisonFeatureDefinition,
            ComparisonFeatureUnit, ComparisonFeatureValue,
        },
        policy::content_hash,
        research_capabilities::ResearchFeatureFamily,
        research_labels::ResearchLabelValue,
    },
};
use std::collections::BTreeMap;

pub(super) fn request(view: &ResearchView) -> ComparisonRequest {
    serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-feature-ledger", "original":view.context,
        "score_threshold":{"comparison":"ge","threshold":"0.5"}
    }))
    .unwrap()
}

fn definitions() -> Vec<ComparisonFeatureDefinition> {
    vec![ComparisonFeatureDefinition {
        key: "synthetic_price_feature".into(),
        family: ResearchFeatureFamily::PriceHistory,
        unit: ComparisonFeatureUnit::SignedScore,
        formula: "synthetic_unavailable_v1".into(),
        known_absence_encoding: None,
        not_applicable_encoding: None,
    }]
}

fn inputs(page: &ResearchSamplePage) -> Vec<ComparisonFeatureInput> {
    page.batch
        .samples
        .iter()
        .map(|sample| ComparisonFeatureInput {
            sample_id: sample.candidate.sample_id.clone(),
            cells: vec![ComparisonFeatureCell {
                key: "synthetic_price_feature".into(),
                value: ComparisonFeatureValue::Missing {
                    reason: "synthetic_not_extracted".into(),
                },
                coverage: ComparisonFeatureCoverage {
                    covered: 0,
                    expected: Some(sample.candidate.snapshot.observation.members.len()),
                },
                sources: vec![],
            }],
        })
        .collect()
}

pub(super) async fn finish(store: &PgStore, id: Uuid) -> ResearchView {
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(id))
        .await
        .unwrap();
    let registration = store.research_registration(id).await.unwrap();
    store
        .research_view(&ResearchViewRequest {
            job_id: id,
            read_as_of: registration.registered_at + chrono::Duration::days(1),
            through_batches: None,
            include_result: true,
        })
        .await
        .unwrap()
}

async fn collect(store: &PgStore, view: &ResearchView) -> ComparisonFeatureLedger {
    let request = request(view);
    let mut builder = ComparisonLedgerBuilder::new(
        &request,
        view,
        dx::BUILD_FINGERPRINT,
        definitions(),
        BTreeMap::new(),
    )
    .unwrap();
    for plan in &view.batches {
        let page = store
            .research_sample_page(&ResearchPageRequest {
                context: view.context.clone(),
                batch: plan.plan.ordinal,
            })
            .await
            .unwrap();
        builder.accept(&page, inputs(&page)).unwrap();
    }
    builder.finish().unwrap()
}

pub(super) fn assert_empty(view: &ResearchView) {
    let request = request(view);
    let ledger = ComparisonLedgerBuilder::new(
        &request,
        view,
        dx::BUILD_FINGERPRINT,
        definitions(),
        BTreeMap::new(),
    )
    .unwrap()
    .finish()
    .unwrap();
    assert!(ledger.samples.is_empty());
    assert_eq!(ledger.counts, view.counts);
    assert_eq!(ledger.content_hash, ledger.fingerprint().unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_ledger_preserves_all_original_unknowns_denominators_and_repeated_bodies(
    pool: PgPool,
) {
    let (store, _, id) = Box::pin(super::research_registration::registered(&pool)).await;
    let view = finish(&store, id).await;
    let before = super::research_registration::old_products(&pool).await;
    let ledger = collect(&store, &view).await;
    assert_eq!(ledger.samples.len(), view.counts.registered);
    assert_eq!(ledger.counts, view.counts);
    assert!(ledger.counts.stages.values().any(|s| s.unknown_labels > 0));
    assert_eq!(ledger, collect(&store, &view).await);
    assert_eq!(ledger.content_hash, ledger.fingerprint().unwrap());
    for plan in &view.batches {
        let page = store
            .research_sample_page(&ResearchPageRequest {
                context: view.context.clone(),
                batch: plan.plan.ordinal,
            })
            .await
            .unwrap();
        for sample in &page.batch.samples {
            let row = &ledger.samples[sample.ordinal];
            row.validate_against(
                sample,
                &ledger.schema_hash,
                &ledger.definitions,
                &ledger.sources,
                &request(&view).rules,
            )
            .unwrap();
            assert_eq!(row.original.outcome, sample.outcome);
            assert_eq!(row.original.isolation, sample.isolation);
            assert_eq!(row.original.dependency, sample.dependency);
            assert_eq!(
                row.original.member_count,
                sample.candidate.snapshot.observation.members.len()
            );
            assert_eq!(
                row.original.members_hash,
                content_hash(&sample.candidate.snapshot.observation.members).unwrap()
            );
            assert_eq!(
                row.cells[0].encoded_value(&ledger.definitions[0]).unwrap(),
                None
            );
        }
    }
    // Later response metadata cannot enter a feature root. Binding still detects any mutation.
    let mut changed = ledger
        .samples
        .iter()
        .find(|r| r.original.outcome.label.is_some())
        .unwrap()
        .clone();
    let original_feature_hash = changed.feature_hash.clone();
    let original_content_hash = changed.content_hash.clone();
    changed.original.outcome.label.as_mut().unwrap().value = Some(ResearchLabelValue::Continuous {
        value: "0.1234567890123456789012345678".into(),
    });
    assert_eq!(
        changed.feature_fingerprint().unwrap(),
        original_feature_hash
    );
    assert_ne!(changed.fingerprint().unwrap(), original_content_hash);
    assert_eq!(
        super::research_registration::old_products(&pool).await,
        before
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_ledger_rejects_missing_reordered_duplicate_rehashed_and_changed_denominator(
    pool: PgPool,
) {
    let (store, _, id) = Box::pin(super::research_registration::registered(&pool)).await;
    let view = finish(&store, id).await;
    let request = request(&view);
    let factory = || {
        ComparisonLedgerBuilder::new(
            &request,
            &view,
            dx::BUILD_FINGERPRINT,
            definitions(),
            BTreeMap::new(),
        )
        .unwrap()
    };
    assert!(factory().finish().is_err());
    let page = store
        .research_sample_page(&ResearchPageRequest {
            context: view.context.clone(),
            batch: 0,
        })
        .await
        .unwrap();
    assert!(page.batch.samples.len() > 1);
    let mut builder = factory();
    let mut missing = inputs(&page);
    missing.pop();
    assert!(builder.accept(&page, missing).is_err());
    let mut reordered = inputs(&page);
    reordered.swap(0, 1);
    assert!(builder.accept(&page, reordered).is_err());
    let mut duplicate = inputs(&page);
    duplicate[1] = duplicate[0].clone();
    assert!(builder.accept(&page, duplicate).is_err());
    let mut damaged = page.clone();
    damaged.batch.samples[0].dependency.combined_group_id = content_hash(&(
        "synthetic_mutation",
        &damaged.batch.samples[0].dependency.combined_group_id,
    ))
    .unwrap();
    damaged.batch.samples[0].content_hash = damaged.batch.samples[0]
        .fingerprint(&view.configuration.rules)
        .unwrap();
    damaged.batch.content_hash = damaged
        .batch
        .fingerprint(&view.configuration.rules)
        .unwrap();
    assert!(builder.accept(&damaged, inputs(&damaged)).is_err());
    builder.accept(&page, inputs(&page)).unwrap(); // Rejections did not advance the prefix.
    assert!(builder.accept(&page, inputs(&page)).is_err());
    for ordinal in 1..view.batches.len() {
        let page = store
            .research_sample_page(&ResearchPageRequest {
                context: view.context.clone(),
                batch: ordinal,
            })
            .await
            .unwrap();
        builder.accept(&page, inputs(&page)).unwrap();
    }
    let ledger = builder.finish().unwrap();
    let mut changed = ledger.samples[0].clone();
    changed.original.member_count += 1;
    changed.feature_hash = changed.feature_fingerprint().unwrap();
    changed.content_hash = changed.fingerprint().unwrap();
    assert!(
        changed
            .validate_against(
                &page.batch.samples[0],
                &ledger.schema_hash,
                &ledger.definitions,
                &ledger.sources,
                &request.rules
            )
            .is_err()
    );
    let mut changed_definitions = ledger.definitions.clone();
    changed_definitions[0].formula = "synthetic_changed_v2".into();
    assert!(
        ledger.samples[0]
            .validate_against(
                &page.batch.samples[0],
                &ledger.schema_hash,
                &changed_definitions,
                &ledger.sources,
                &request.rules
            )
            .is_err()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_ledger_keeps_business_outside_population_and_all_outside_partitions(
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
    original.intent_key = "synthetic-comparison-outside".into();
    let job = store.create_research_job(&original).await.unwrap();
    let view = finish(&store, job.id).await;
    assert_eq!(view.counts.outside_population, 1);
    assert_eq!(view.counts.outside_partitions, view.counts.registered);
    let ledger = collect(&store, &view).await;
    assert!(ledger.samples.iter().any(|s| !s.original.population_member));
    assert!(ledger.samples.iter().all(|s| s.original.outcome.label.is_none() && !s.original.isolation.partition_eligible));
    assert_eq!(ledger.samples.len(), view.counts.registered);
    assert_eq!(ledger.counts, view.counts);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_shared_inventory_keeps_all_columns_and_original_samples(pool: PgPool) {
    use dx::domain::comparison_features::validate_model_feature_definitions;
    let (store, _, id) = Box::pin(super::research_registration::registered(&pool)).await;
    let view = finish(&store, id).await;
    let original = super::research_registration::old_products(&pool).await;
    let request = request(&view);
    assert_eq!(request.rules.version, "m4-baseline-comparison-v2");
    let columns: Vec<_> = (0..65)
        .map(|i| ComparisonFeatureDefinition {
            key: format!("synthetic_union_column_{i}"),
            ..definitions().remove(0)
        })
        .collect();
    validate_model_feature_definitions(&columns[..48], &request.rules).unwrap();
    assert!(validate_model_feature_definitions(&columns[..49], &request.rules).is_err());
    assert!(
        ComparisonLedgerBuilder::new(
            &request,
            &view,
            dx::BUILD_FINGERPRINT,
            columns.clone(),
            BTreeMap::new()
        )
        .is_err()
    );
    let mut outputs = Vec::new();
    for _ in 0..2 {
        let mut builder = ComparisonLedgerBuilder::new(
            &request,
            &view,
            dx::BUILD_FINGERPRINT,
            columns[..52].to_vec(),
            BTreeMap::new(),
        )
        .unwrap();
        for batch in &view.batches {
            let page = store
                .research_sample_page(&ResearchPageRequest {
                    context: view.context.clone(),
                    batch: batch.plan.ordinal,
                })
                .await
                .unwrap();
            let values: Vec<_> = page
                .batch
                .samples
                .iter()
                .map(|sample| ComparisonFeatureInput {
                    sample_id: sample.candidate.sample_id.clone(),
                    cells: columns[..52]
                        .iter()
                        .map(|d| ComparisonFeatureCell {
                            key: d.key.clone(),
                            value: ComparisonFeatureValue::Missing {
                                reason: "synthetic_capacity_only_not_extracted".into(),
                            },
                            coverage: ComparisonFeatureCoverage {
                                covered: 0,
                                expected: Some(sample.candidate.snapshot.observation.members.len()),
                            },
                            sources: vec![],
                        })
                        .collect(),
                })
                .collect();
            if !values.is_empty() {
                let mut missing = values.clone();
                missing[0].cells.pop();
                assert!(builder.accept(&page, missing).is_err());
            }
            builder.accept(&page, values).unwrap();
        }
        outputs.push(builder.finish().unwrap());
    }
    assert_eq!(outputs[0], outputs[1]);
    let ledger = &outputs[0];
    assert_eq!(ledger.definitions.len(), 52);
    assert_eq!(ledger.samples.len(), view.counts.registered);
    assert_eq!(ledger.counts, view.counts);
    assert!(ledger.samples.iter().all(|s| s.cells.len() == 52));
    assert_eq!(ledger.content_hash, ledger.fingerprint().unwrap());
    assert_eq!(
        super::research_registration::old_products(&pool).await,
        original
    );
}
