//! Two real publication scenarios reuse their existing upstream; each pass holds one actual page.
use super::*;
use dx::{
    application::{
        comparison_model_restoration::restore_comparison_models,
        comparison_prediction_publication::ComparisonPredictionReadRepository,
        comparison_queries::{ComparisonQueryRepository, ComparisonView},
        comparison_runs::ComparisonRepository,
        error::AppError,
        research_runs::ResearchRepository,
        validation_dependencies::ValidationDependencySource,
        validation_evaluation_pages::ValidationEvaluationProgress,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_parent_plan::ValidationParentPlan,
        validation_planning_inventory::{ValidationPlanningInventory, ValidationPlanningOutcome},
        validation_planning_source::ValidationPlanningSource,
        validation_product_catalog::{ValidationCatalogProduct, ValidationProductCatalog},
        validation_threshold::ValidationThresholdSource,
        validation_threshold_agreement::ValidationThresholdAgreementCollector,
        validation_threshold_statistics::ValidationThresholdDelayCollector,
    },
    domain::{
        comparison_trigger::ComparisonTriggerState, validation_agreement::ValidationAgreement,
        validation_hypotheses::ValidationHypothesisScope, validation_rules::ValidationRules,
        validation_scope::ValidationComponent,
    },
};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicUsize, Ordering},
};

pub(super) async fn assert_source(pool: &PgPool, store: &PgStore, view: &ComparisonView) {
    let reg = store
        .comparison_registration(view.context.job_id)
        .await
        .unwrap();
    let models = restore_comparison_models(store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let original = Box::new(
        store
            .research_registration(view.original.context.job_id)
            .await
            .unwrap(),
    );
    let facts = super::comparison_worker::facts(pool, reg.job_id()).await;
    let old = super::research_registration::old_products(pool).await;
    let models_before = serde_json::to_vec(&models).unwrap();
    let origin = store.comparison_fixed_origin(&view.context).await.unwrap();
    let rules = ValidationRules::baseline();
    let manifest = super::validation_threshold::manifest(view);
    let source = ValidationEvaluationSource::bind(
        &manifest,
        "main",
        &origin,
        &models,
        &rules,
        0,
        &|| Ok(()),
    )
    .unwrap();
    let threshold =
        ValidationThresholdSource::bind(&manifest, "threshold", &source, 0, 0, &|| Ok(())).unwrap();
    let deps = ValidationDependencySource::bind(&source, &original, 0, &|| Ok(())).unwrap();
    let mut request = super::validation_planning_inventory::protocol(&manifest);
    // Extra directed contrasts belong only to the exact threshold scope; default duplicates collapse.
    for (id, candidate, baseline, scope) in [
        (
            "extra",
            ValidationComponent::B1,
            ValidationComponent::B0Historical,
            "threshold",
        ),
        (
            "reverse",
            ValidationComponent::B0Historical,
            ValidationComponent::B1,
            "threshold",
        ),
        (
            "default-again",
            ValidationComponent::B6,
            ValidationComponent::B1,
            "threshold",
        ),
        (
            "main-only",
            ValidationComponent::B2,
            ValidationComponent::B0Random,
            "main",
        ),
    ] {
        let mut h = request.hypotheses.families[0].hypotheses[0].clone();
        h.hypothesis_id = id.into();
        h.candidate = candidate;
        h.baseline = baseline;
        h.scope = ValidationHypothesisScope::ScenarioTest {
            scenario_id: scope.into(),
        };
        request.hypotheses.families[0].hypotheses.push(h);
    }
    let parent = ValidationParentPlan::new(
        &request,
        dx::BUILD_FINGERPRINT,
        threshold.reference_visits(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    let planning = ValidationPlanningSource::capture(
        &manifest,
        &source,
        parent.reference_visits(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    let inventory = ValidationPlanningInventory::new(
        &request,
        &parent,
        &[ValidationPlanningOutcome::Published(&planning)],
        planning.reference_visits(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    let catalog = ValidationProductCatalog::new(
        &request,
        &inventory,
        inventory.reference_visits(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    let start_visits = catalog.reference_visits();
    {
        // Same physical publications and scenario names, but a different complete manifest/root.
        // This must fail on actual catalog/source binding, not merely an unknown scenario name.
        let mut foreign_request = request.clone();
        let dx::application::validation_manifest::ValidationScenarioKind::Threshold {
            score_threshold,
            ..
        } = &mut foreign_request.manifest.scenarios[1].evaluation
        else {
            panic!("threshold");
        };
        score_threshold.threshold = "0.1234567890123456789012345678".into();
        let foreign_source = ValidationEvaluationSource::bind(
            &foreign_request.manifest,
            "main",
            &origin,
            &models,
            &rules,
            catalog.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        assert_ne!(foreign_source.content_hash(), source.content_hash());
        let foreign_parent = ValidationParentPlan::new(
            &foreign_request,
            dx::BUILD_FINGERPRINT,
            start_visits,
            0,
            &|| Ok(()),
        )
        .unwrap();
        let foreign_planning = ValidationPlanningSource::capture(
            &foreign_request.manifest,
            &foreign_source,
            foreign_parent.reference_visits(),
            0,
            &|| Ok(()),
        )
        .unwrap();
        let foreign_inventory = ValidationPlanningInventory::new(
            &foreign_request,
            &foreign_parent,
            &[ValidationPlanningOutcome::Published(&foreign_planning)],
            foreign_planning.reference_visits(),
            0,
            &|| Ok(()),
        )
        .unwrap();
        let foreign_catalog = ValidationProductCatalog::new(
            &foreign_request,
            &foreign_inventory,
            foreign_inventory.reference_visits(),
            0,
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(
            ValidationThresholdAgreementCollector::new(
                &threshold,
                &deps,
                &foreign_catalog,
                foreign_catalog.reference_visits(),
                catalog.retained_bytes(),
                &|| Ok(())
            )
            .err()
            .unwrap()
            .code(),
            "context_conflict"
        );
        let continuation = ValidationThresholdAgreementCollector::new(
            &threshold,
            &deps,
            &catalog,
            start_visits,
            0,
            &|| Ok(()),
        )
        .unwrap()
        .into_continuation();
        let visits = continuation
            .reference_visits()
            .max(foreign_catalog.reference_visits());
        assert_eq!(
            continuation
                .resume(
                    &threshold,
                    &deps,
                    &foreign_catalog,
                    visits,
                    catalog.retained_bytes(),
                    &|| Ok(()),
                )
                .err()
                .unwrap()
                .code(),
            "context_conflict"
        );
    }

    {
        // Identical physical source and threshold, but another complete protocol/catalog.
        let mut foreign_request = request.clone();
        foreign_request.intent_key.push_str("-continuation");
        assert_eq!(foreign_request.manifest, request.manifest);
        let foreign_parent = ValidationParentPlan::new(
            &foreign_request,
            dx::BUILD_FINGERPRINT,
            start_visits,
            catalog.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let foreign_inventory = ValidationPlanningInventory::new(
            &foreign_request,
            &foreign_parent,
            &[ValidationPlanningOutcome::Published(&planning)],
            foreign_parent.reference_visits(),
            catalog.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let foreign_catalog = ValidationProductCatalog::new(
            &foreign_request,
            &foreign_inventory,
            foreign_inventory.reference_visits(),
            catalog.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        assert_ne!(foreign_catalog.content_hash(), catalog.content_hash());
        let continuation = ValidationThresholdAgreementCollector::new(
            &threshold,
            &deps,
            &catalog,
            start_visits,
            foreign_catalog.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap()
        .into_continuation();
        let visits = continuation
            .reference_visits()
            .max(foreign_catalog.reference_visits());
        let error = continuation
            .resume(
                &threshold,
                &deps,
                &foreign_catalog,
                visits,
                catalog.retained_bytes(),
                &|| Ok(()),
            )
            .err()
            .unwrap();
        let AppError::Domain(error) = error else {
            panic!("expected original catalog conflict")
        };
        assert_eq!(error.code, "context_conflict");
        assert_eq!(error.field, "validation_threshold_agreement_continuation");
    }

    let scope_index = catalog
        .scopes()
        .iter()
        .position(|s| {
            s.scope
                == ValidationHypothesisScope::ScenarioTest {
                    scenario_id: "threshold".into(),
                }
        })
        .unwrap();
    let pairs = &catalog.scopes()[scope_index].contrasts;
    assert_eq!(pairs.len(), 6);
    assert!(!pairs.contains(&(ValidationComponent::B2, ValidationComponent::B0Random)));
    let mut agreement_expected: Vec<BTreeMap<_, usize>> = pairs
        .iter()
        .map(|_| {
            ValidationAgreement::ALL
                .into_iter()
                .map(|a| (a, 0))
                .collect()
        })
        .collect();

    let other = ValidationEvaluationSource::bind(
        &super::validation_evaluation::manifest(view, false),
        "main",
        &origin,
        &models,
        &rules,
        0,
        &|| Ok(()),
    )
    .unwrap();
    let other_deps = ValidationDependencySource::bind(&other, &original, 0, &|| Ok(())).unwrap();
    assert_eq!(
        ValidationThresholdAgreementCollector::new(
            &threshold,
            &other_deps,
            &catalog,
            start_visits,
            0,
            &|| Ok(())
        )
        .err()
        .unwrap()
        .code(),
        "context_conflict"
    );
    assert_eq!(
        ValidationThresholdAgreementCollector::new(
            &threshold,
            &deps,
            &catalog,
            start_visits - 1,
            0,
            &|| Ok(())
        )
        .err()
        .unwrap()
        .code(),
        "context_conflict"
    );
    assert_eq!(
        ValidationThresholdAgreementCollector::new(
            &threshold,
            &deps,
            &catalog,
            start_visits,
            usize::MAX,
            &|| Ok(())
        )
        .err()
        .unwrap()
        .code(),
        "capacity_exceeded"
    );
    let mut detection = ValidationThresholdAgreementCollector::new(
        &threshold,
        &deps,
        &catalog,
        start_visits,
        0,
        &|| Ok(()),
    )
    .unwrap();
    // Rebinding has its own guards. These use one existing source and no extra page reads.
    for fault in 0..4 {
        let continuation = ValidationThresholdAgreementCollector::new(
            &threshold,
            &deps,
            &catalog,
            start_visits,
            0,
            &|| Ok(()),
        )
        .unwrap()
        .into_continuation();
        let visits = continuation.reference_visits();
        let error = continuation
            .resume(
                &threshold,
                if fault == 0 { &other_deps } else { &deps },
                &catalog,
                if fault == 1 { visits - 1 } else { visits },
                if fault == 2 { usize::MAX } else { 0 },
                &|| {
                    if fault == 3 {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                },
            )
            .err()
            .unwrap();
        assert_eq!(
            error.code(),
            [
                "context_conflict",
                "context_conflict",
                "capacity_exceeded",
                "work_timeout"
            ][fault]
        );
    }
    let mut progress = ValidationEvaluationProgress::new(&source).unwrap();
    let mut other_progress = ValidationEvaluationProgress::new(&other).unwrap();
    let mut expected = [[0usize; 3]; 8];
    let mut page_hashes = Vec::new();
    let mut episodes = BTreeMap::new();
    for ordinal in 0..view.plan.input_pages().len() {
        let input = store.comparison_input_page(&reg, ordinal).await.unwrap();
        let prediction = super::comparison_pages::page(store, &reg, view, &models, ordinal).await;
        let publication = store
            .comparison_prediction_publication(&reg, &models, &prediction.prediction, 0)
            .await
            .unwrap();
        let page = progress
            .accept(
                &input,
                &prediction,
                &publication,
                detection.retained_bytes().unwrap(),
                &|| Ok(()),
            )
            .unwrap();
        let foreign = other_progress
            .accept(&input, &prediction, &publication, 0, &|| Ok(()))
            .unwrap();
        let before = serde_json::to_vec(&page).unwrap();
        page_hashes.push(page.content_hash().to_owned());
        let prefix = detection.reference_visits();
        let derived = threshold
            .project(&page, prefix, detection.retained_bytes().unwrap(), &|| {
                Ok(())
            })
            .unwrap();
        for row in derived.rows() {
            for ((candidate, baseline), expected) in pairs.iter().zip(&mut agreement_expected) {
                let a = row.component(*candidate).state();
                let b = row.component(*baseline).state();
                let state = match (a, b) {
                    (ComparisonTriggerState::Unknown, _) | (_, ComparisonTriggerState::Unknown) => {
                        ValidationAgreement::NotComparable
                    }
                    (ComparisonTriggerState::Triggered, ComparisonTriggerState::Triggered) => {
                        ValidationAgreement::BothTriggered
                    }
                    (
                        ComparisonTriggerState::NotTriggered,
                        ComparisonTriggerState::NotTriggered,
                    ) => ValidationAgreement::BothNotTriggered,
                    (ComparisonTriggerState::Triggered, ComparisonTriggerState::NotTriggered) => {
                        ValidationAgreement::CandidateOnly
                    }
                    (ComparisonTriggerState::NotTriggered, ComparisonTriggerState::Triggered) => {
                        ValidationAgreement::BaselineOnly
                    }
                };
                *expected.get_mut(&state).unwrap() += 1;
            }
            for (index, c) in ValidationComponent::ALL.into_iter().enumerate() {
                let state = match row.component(c).state() {
                    ComparisonTriggerState::Triggered => 0,
                    ComparisonTriggerState::NotTriggered => 1,
                    ComparisonTriggerState::Unknown => 2,
                };
                expected[index][state] += 1;
            }
            let old = row.original().original();
            *episodes.entry(old.episode_id.clone()).or_insert(0usize) += 1;
        }
        assert_eq!(
            detection
                .accept(
                    &foreign,
                    &derived,
                    derived.reference_visits(),
                    0,
                    &|| Ok(())
                )
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(
            detection
                .accept(
                    &page,
                    &derived,
                    derived.reference_visits(),
                    usize::MAX,
                    &|| Ok(())
                )
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(
            detection
                .accept(&page, &derived, rules.maximum_visits, 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(detection.accepted_pages(), ordinal);
        assert_eq!(detection.reference_visits(), prefix);
        let calls = AtomicUsize::new(0);
        detection
            .accept(&page, &derived, derived.reference_visits(), 0, &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        if ordinal == 0 {
            let last = calls.load(Ordering::SeqCst) - 1;
            let mut retry = ValidationThresholdAgreementCollector::new(
                &threshold,
                &deps,
                &catalog,
                start_visits,
                0,
                &|| Ok(()),
            )
            .unwrap();
            calls.store(0, Ordering::SeqCst);
            assert_eq!(
                retry
                    .accept(&page, &derived, derived.reference_visits(), 0, &|| {
                        if calls.fetch_add(1, Ordering::SeqCst) == last {
                            Err(AppError::WorkTimeout)
                        } else {
                            Ok(())
                        }
                    })
                    .unwrap_err()
                    .code(),
                "work_timeout"
            );
            assert_eq!(retry.accepted_pages(), 0);
            assert_eq!(retry.reference_visits(), prefix);
            retry
                .accept(&page, &derived, derived.reference_visits(), 0, &|| Ok(()))
                .unwrap();
            assert_eq!(retry.reference_visits(), detection.reference_visits());
        }
        assert!(
            detection
                .accept(&page, &derived, detection.reference_visits(), 0, &|| Ok(()))
                .is_err()
        );
        assert_eq!(detection.accepted_pages(), ordinal + 1);
        assert_eq!(serde_json::to_vec(&page).unwrap(), before);
        let continuation = detection.into_continuation();
        assert_eq!(continuation.accepted_pages(), ordinal + 1);
        let visits = continuation.reference_visits();
        detection = continuation
            .resume(&threshold, &deps, &catalog, visits, 0, &|| Ok(()))
            .unwrap();
        assert_eq!(detection.accepted_pages(), ordinal + 1);
        assert!(detection.reference_visits() > visits);
    }
    let scan = progress.finish(&|| Ok(())).unwrap();
    let foreign_scan = other_progress.finish(&|| Ok(())).unwrap();
    let prefix = detection.reference_visits();
    assert_eq!(
        detection
            .finish(&foreign_scan, prefix, 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        detection
            .finish(&scan, prefix, usize::MAX, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let calls = AtomicUsize::new(0);
    let result = detection
        .finish(&scan, prefix, 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        detection
            .finish(&scan, prefix, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == last {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    // The empty and the complete nonempty prefix both survive a call boundary.
    let continuation = detection.into_continuation();
    let pages = continuation.accepted_pages();
    let detection = continuation
        .resume(&threshold, &deps, &catalog, prefix, 0, &|| Ok(()))
        .unwrap();
    assert_eq!(detection.accepted_pages(), pages);
    let prefix = detection.reference_visits();
    assert_eq!(
        detection
            .finish(&scan, prefix, 0, &|| Ok(()))
            .unwrap()
            .content_hash(),
        result.content_hash()
    );
    let agreement = result;
    assert_eq!(agreement.catalog_hash(), catalog.content_hash());
    assert_eq!(agreement.scope_index(), scope_index);
    assert_eq!(
        catalog.products()[agreement.scope_product_index()],
        ValidationCatalogProduct::ScopeResult { scope_index }
    );
    assert_eq!(agreement.contrasts().len(), pairs.len());
    for (i, ((contrast, pair), expected)) in agreement
        .contrasts()
        .iter()
        .zip(pairs)
        .zip(&agreement_expected)
        .enumerate()
    {
        assert_eq!((contrast.candidate, contrast.baseline), *pair);
        assert_eq!(
            catalog.products()[contrast.product_index],
            ValidationCatalogProduct::PairedTest {
                scope_index,
                candidate: pair.0,
                baseline: pair.1
            }
        );
        let purposes = agreement.purposes(i).unwrap();
        assert_eq!(purposes.len(), 5);
        assert_eq!(
            purposes
                .values()
                .map(|v| v.cohorts.registered)
                .sum::<usize>(),
            view.original.counts.registered
        );
        for state in ValidationAgreement::ALL {
            assert_eq!(
                purposes
                    .values()
                    .map(|v| v.decisions[&state])
                    .sum::<usize>(),
                expected[&state]
            );
        }
    }
    assert!(agreement.purposes(pairs.len()).is_none());
    let result = agreement.detection();
    let agreement_extra = agreement.retained_bytes() - result.retained_bytes();
    assert_eq!(result.source_hash(), threshold.content_hash());
    assert_eq!(result.dependency_hash(), deps.content_hash());
    assert_eq!(result.scan().original_counts(), &view.original.counts);
    assert_eq!(
        result.detection().declared_sample_count(),
        view.original.counts.registered
    );
    assert!(!result.detection().research_eligible());
    for (detector, expected) in result.detection().detectors().iter().zip(expected) {
        let counts = &detector.total.all;
        assert_eq!(
            [
                counts.triggered,
                counts.not_triggered,
                counts.unknown_prediction
            ],
            expected
        );
        assert_eq!(counts.registered, view.original.counts.registered);
    }
    drop(detection);
    assert_eq!(
        ValidationThresholdDelayCollector::new(
            result,
            &other_deps,
            result.reference_visits(),
            agreement_extra,
            &|| Ok(())
        )
        .err()
        .unwrap()
        .code(),
        "context_conflict"
    );
    let mut delay = ValidationThresholdDelayCollector::new(
        result,
        &deps,
        result.reference_visits(),
        agreement_extra,
        &|| Ok(()),
    )
    .unwrap();
    if page_hashes.is_empty() {
        let state = ValidationThresholdDelayCollector::new(
            result,
            &deps,
            result.reference_visits(),
            agreement_extra,
            &|| Ok(()),
        )
        .unwrap()
        .into_continuation();
        let previous = state.reference_visits();
        let error = state
            .resume(result, &other_deps, previous, agreement_extra, &|| Ok(()))
            .err()
            .unwrap();
        assert!(
            matches!(error, AppError::Domain(ref d) if d.field == "validation_threshold_statistics_dependencies"),
            "unexpected source rejection: {error:?}"
        );
    }
    if !page_hashes.is_empty() {
        assert!(
            delay
                .finish(&scan, delay.reference_visits(), 0, &|| Ok(()))
                .is_err()
        );
        let missing = ValidationThresholdAgreementCollector::new(
            &threshold,
            &deps,
            &catalog,
            start_visits,
            0,
            &|| Ok(()),
        )
        .unwrap();
        assert!(
            missing
                .finish(&scan, missing.reference_visits(), 0, &|| Ok(()))
                .is_err()
        );
    }
    drop(catalog);
    drop(inventory);
    drop(planning);
    drop(parent);
    drop(request);
    let mut second = ValidationEvaluationProgress::new(&source).unwrap();
    for (ordinal, expected_hash) in page_hashes.iter().enumerate() {
        let input = store.comparison_input_page(&reg, ordinal).await.unwrap();
        let prediction = super::comparison_pages::page(store, &reg, view, &models, ordinal).await;
        let publication = store
            .comparison_prediction_publication(&reg, &models, &prediction.prediction, 0)
            .await
            .unwrap();
        let page = second
            .accept(
                &input,
                &prediction,
                &publication,
                delay.retained_bytes().unwrap() + agreement.retained_bytes(),
                &|| Ok(()),
            )
            .unwrap();
        assert_eq!(page.content_hash(), expected_hash);
        let prefix = delay.reference_visits();
        let derived = threshold
            .project(
                &page,
                prefix,
                delay.retained_bytes().unwrap() + agreement.retained_bytes(),
                &|| Ok(()),
            )
            .unwrap();
        assert_eq!(
            delay
                .accept(
                    &page,
                    &derived,
                    derived.reference_visits(),
                    usize::MAX,
                    &|| Ok(())
                )
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(delay.reference_visits(), prefix);
        let calls = AtomicUsize::new(0);
        delay
            .accept(
                &page,
                &derived,
                derived.reference_visits(),
                agreement_extra,
                &|| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
        if ordinal == 0 {
            let last = calls.load(Ordering::SeqCst) - 1;
            let mut retry = ValidationThresholdDelayCollector::new(
                result,
                &deps,
                result.reference_visits(),
                agreement_extra,
                &|| Ok(()),
            )
            .unwrap();
            calls.store(0, Ordering::SeqCst);
            assert_eq!(
                retry
                    .accept(
                        &page,
                        &derived,
                        derived.reference_visits(),
                        agreement_extra,
                        &|| {
                            if calls.fetch_add(1, Ordering::SeqCst) == last {
                                Err(AppError::WorkTimeout)
                            } else {
                                Ok(())
                            }
                        }
                    )
                    .unwrap_err()
                    .code(),
                "work_timeout"
            );
            assert_eq!(retry.accepted_pages(), 0);
            assert_eq!(retry.reference_visits(), prefix);
            retry
                .accept(
                    &page,
                    &derived,
                    derived.reference_visits(),
                    agreement_extra,
                    &|| Ok(()),
                )
                .unwrap();
            assert_eq!(retry.reference_visits(), delay.reference_visits());
        }
        assert!(
            delay
                .accept(
                    &page,
                    &derived,
                    delay.reference_visits(),
                    agreement_extra,
                    &|| Ok(())
                )
                .is_err()
        );
        let state = delay.into_continuation();
        assert_eq!(state.accepted_pages(), ordinal + 1);
        let previous = state.reference_visits();
        delay = state
            .resume(result, &deps, previous + 37, agreement_extra, &|| Ok(()))
            .unwrap();
        assert_eq!(delay.accepted_pages(), ordinal + 1);
        assert!(delay.reference_visits() > previous + 37);
    }
    let second = second.finish(&|| Ok(())).unwrap();
    assert_eq!(second.page_chain_hash(), scan.page_chain_hash());
    assert_eq!(
        delay
            .finish(
                &foreign_scan,
                delay.reference_visits(),
                agreement_extra,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    calls.store(0, Ordering::SeqCst);
    let delayed = delay
        .finish(&second, delay.reference_visits(), agreement_extra, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        delay
            .finish(&second, delay.reference_visits(), agreement_extra, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == last {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    assert_eq!(
        delay
            .finish(&second, delay.reference_visits(), agreement_extra, &|| Ok(
                ()
            ))
            .unwrap()
            .content_hash(),
        delayed.content_hash()
    );
    let expected = serde_json::to_vec(&delayed).unwrap();
    let extra = agreement_extra + delayed.retained_bytes() + expected.capacity();
    let previous = delay.reference_visits();
    let state = delay.into_continuation();
    assert_eq!(state.accepted_pages(), page_hashes.len());
    let resumed = state
        .resume(result, &deps, previous + 37, extra, &|| Ok(()))
        .unwrap();
    let repeated = resumed
        .finish(&second, resumed.reference_visits(), extra, &|| Ok(()))
        .unwrap();
    assert_eq!(serde_json::to_vec(&repeated).unwrap(), expected);
    assert_eq!(delayed.detection_hash(), result.content_hash());
    assert_eq!(
        delayed.scan().page_chain_hash(),
        result.scan().page_chain_hash()
    );
    assert_eq!(
        delayed.delay().registered_samples(),
        view.original.counts.registered
    );
    assert_eq!(
        delayed
            .delay()
            .episodes()
            .iter()
            .map(|e| (e.episode_id.clone(), e.registered))
            .collect::<BTreeMap<_, _>>(),
        episodes
    );
    assert_eq!(delayed.delay().detectors().len(), 8);
    assert_eq!(delayed.delay().event_lead_lag(), None);
    assert_eq!(
        delayed.delay().event_lead_lag_reason(),
        "no_event_onset_evidence"
    );
    assert!(!delayed.delay().research_eligible());
    assert_eq!(serde_json::to_vec(&models).unwrap(), models_before);
    assert_eq!(
        super::comparison_worker::facts(pool, reg.job_id()).await,
        facts
    );
    assert_eq!(super::research_registration::old_products(pool).await, old);
}
