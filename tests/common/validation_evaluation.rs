//! Additional consumer assertions reuse the two existing complete publication fixtures.
use super::*;
use dx::{
    application::{
        comparison_model_restoration::{RestoredComparisonModels, restore_comparison_models},
        comparison_prediction_publication::ComparisonPredictionReadRepository,
        comparison_queries::{ComparisonQueryRepository, ComparisonView},
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        error::AppError,
        research_runs::ResearchRepository,
        validation_calibration::ValidationCalibrationCollector,
        validation_cohorts::ValidationEvaluationPurpose,
        validation_evaluation_pages::ValidationEvaluationProgress,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_manifest::{ValidationManifest, ValidationScenario, ValidationScenarioKind},
        validation_mapping::ValidationCalibrationMap,
        validation_planning_source::ValidationPlanningSource,
        validation_probability_source::ValidationProbabilityCollector,
        validation_ranking::{ValidationPairedRanking, ValidationRankingCollector},
        validation_sources::{ValidationComparisonTemplate, ValidationSourceSelection},
    },
    domain::{
        research_request::ResearchTrack,
        validation_rules::ValidationRules,
        validation_scope::{ValidationComponent, ValidationFold},
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn cancelled() -> AppError {
    dx::domain::error::DomainError::new("cancelled", "synthetic-validation", "cancelled").into()
}

fn assert_planning_source(
    source: &ValidationEvaluationSource<'_>,
    declaration: &ValidationManifest,
    reg: &ComparisonRegistration,
    models: &RestoredComparisonModels,
) {
    let capture =
        |m: &ValidationManifest,
         visits,
         reserved,
         check: &(dyn Fn() -> dx::application::error::Result<()> + Sync)| {
            ValidationPlanningSource::capture(m, source, visits, reserved, check)
        };
    let proof = capture(declaration, 0, 0, &|| Ok(())).unwrap();
    super::validation_planning_inventory::assert_inventory(
        declaration,
        dx::application::validation_planning_inventory::ValidationPlanningOutcome::Published(
            &proof,
        ),
    );
    assert_eq!(
        proof.manifest_hash(),
        dx::domain::policy::content_hash(&declaration.normalized().unwrap()).unwrap()
    );
    assert_eq!(proof.source_hash(), source.content_hash());
    assert_eq!(proof.scenario_id(), source.scenario_id());
    assert_eq!(proof.original_context(), &source.view().original.context);
    assert_eq!(proof.comparison_context(), &source.view().context);
    assert_eq!(proof.original_counts(), &source.view().original.counts);
    assert_eq!(
        proof.comparison_plan_hash(),
        source.view().plan.content_hash()
    );
    assert_eq!(proof.pages().len(), source.view().plan.input_pages().len());
    for (page, input) in proof.pages().iter().zip(source.view().plan.input_pages()) {
        assert_eq!(&page.input, input);
        assert_eq!(
            &page.prediction,
            &source.view().units[page.prediction.unit.ordinal]
        );
    }
    assert_eq!(proof.models().len(), 7);
    for model in proof.models() {
        assert_eq!(model, &source.view().units[model.unit.ordinal]);
    }
    assert_eq!(proof.summary(), source.view().units.last().unwrap());
    assert_eq!(
        serde_json::to_value(proof.days()).unwrap(),
        serde_json::to_value(reg.header()).unwrap()["days"]
    );
    assert_eq!(proof.model_set_hash(), models.content_hash());
    let original = serde_json::to_vec(&proof).unwrap();
    let repeated = capture(declaration, 3, proof.retained_bytes(), &|| Ok(())).unwrap();
    assert_eq!(serde_json::to_vec(&repeated).unwrap(), original);
    let mut changed = declaration.clone();
    changed.target.horizon = if changed.target.horizon == 1 { 3 } else { 1 };
    changed.normalized().unwrap();
    assert!(capture(&changed, 0, 0, &|| Ok(())).is_err());
    assert!(capture(declaration, usize::MAX, 0, &|| Ok(())).is_err());
    let max = ValidationRules::baseline().maximum_visits;
    assert!(capture(declaration, max - proof.reference_visits(), 0, &|| Ok(())).is_ok());
    assert!(
        capture(declaration, max - proof.reference_visits() + 1, 0, &|| Ok(
            ()
        ))
        .is_err()
    );
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let (mut good, mut bad) = (0, maximum);
    while bad - good > 1 {
        let mid = good + (bad - good) / 2;
        if capture(declaration, 0, mid, &|| Ok(())).is_ok() {
            good = mid;
        } else {
            bad = mid;
        }
    }
    assert_eq!(
        capture(declaration, 0, good, &|| Ok(()))
            .unwrap()
            .content_hash(),
        proof.content_hash()
    );
    assert!(capture(declaration, 0, bad, &|| Ok(())).is_err());
    assert!(capture(declaration, 0, usize::MAX, &|| Ok(())).is_err());
    let calls = AtomicUsize::new(0);
    capture(declaration, 0, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let total = calls.load(Ordering::SeqCst);
    for stop in 0..total {
        calls.store(0, Ordering::SeqCst);
        assert!(
            capture(declaration, 0, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            })
            .is_err()
        );
    }
    assert_eq!(
        serde_json::to_vec(&capture(declaration, 0, 0, &|| Ok(())).unwrap()).unwrap(),
        original
    );
}

fn assert_calibration_support(
    calibration: &dx::application::validation_calibration::ValidationCalibrationPopulation,
    reserved: usize,
) {
    use dx::{
        application::validation_calibration_support::qualify_validation_calibration,
        domain::{
            validation_calibration_support::ValidationCalibrationSupportStatus as S,
            validation_release::ValidationSupportThresholds,
        },
    };
    let thresholds = ValidationSupportThresholds {
        minimum_samples: 64,
        minimum_groups: 20,
        minimum_positive_samples: 16,
        minimum_negative_samples: 16,
    };
    let rules = ValidationRules::baseline();
    let original = serde_json::to_vec(calibration).unwrap();
    assert!(
        qualify_validation_calibration(calibration, &thresholds, &rules, usize::MAX, &|| Ok(()))
            .is_err()
    );
    let calls = AtomicUsize::new(0);
    let result =
        qualify_validation_calibration(calibration, &thresholds, &rules, reserved, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert!(std::ptr::eq(result.calibration(), calibration));
    assert_eq!(
        result.assessment().eligible_samples,
        calibration.fit().eligible_samples()
    );
    assert_eq!(
        result.assessment().combined_groups,
        calibration.combined_groups().len()
    );
    assert_eq!(
        result.original_calibration_counts(),
        &calibration.purposes()[&ValidationEvaluationPurpose::CalibrationFit]
    );
    assert_ne!(result.assessment().status, S::Supported); // Original physical fixtures have no usable calibration.
    assert!(result.supported_fit().is_none());
    let wire = serde_json::to_value(&result).unwrap();
    assert_eq!(wire["source_hash"], calibration.scan().source_hash());
    assert_eq!(wire["calibration_hash"], calibration.content_hash());
    assert_eq!(wire["numeric_fit_hash"], calibration.fit().content_hash());
    assert_eq!(
        wire["original_models_hash"],
        calibration.original_models_hash()
    );
    assert_eq!(
        wire["calibration_input_hash"],
        calibration.calibration_input_hash()
    );
    let final_call = calls.load(Ordering::SeqCst) - 1;
    for fail_at in [0, final_call] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            qualify_validation_calibration(
                calibration,
                &thresholds,
                &rules,
                reserved + result.retained_bytes(),
                &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) == fail_at {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                }
            )
            .unwrap_err()
            .code(),
            "cancelled"
        );
    }
    let again = qualify_validation_calibration(
        calibration,
        &thresholds,
        &rules,
        reserved + result.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    let mut stricter = thresholds.clone();
    stricter.minimum_samples += 1;
    let stricter = qualify_validation_calibration(
        calibration,
        &stricter,
        &rules,
        reserved + result.retained_bytes() + again.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    assert_ne!(result.content_hash(), stricter.content_hash());
    assert!(stricter.supported_fit().is_none());
    assert_eq!(serde_json::to_vec(calibration).unwrap(), original);
}

fn assert_test_reliability(
    p: &dx::application::validation_probability_source::ValidationProbabilityPopulation,
) {
    let r = p.test_reliability();
    let test = &p.purposes()[&ValidationEvaluationPurpose::TestEvaluation];
    assert_eq!(r.excluded_purposes.len(), 4);
    assert_eq!(
        r.excluded_purposes.values().sum::<usize>() + test.counts.registered,
        p.scan().original_counts().registered
    );
    for (purpose, count) in &r.excluded_purposes {
        assert_ne!(*purpose, ValidationEvaluationPurpose::TestEvaluation);
        assert_eq!(*count, p.purposes()[purpose].counts.registered);
    }
    for (side, scored, coverage) in [
        (
            &r.candidate,
            &test.candidate_original,
            &test.candidate_coverage,
        ),
        (
            &r.baseline,
            &test.baseline_original,
            &test.baseline_coverage,
        ),
    ] {
        assert_eq!(side.counts.registered, test.counts.registered);
        assert_eq!(side.counts.eligible_samples, scored.counts.eligible_samples);
        assert_eq!(side.bins.len(), 10);
        assert!(side.ece.is_none()); // These physical original fixtures have no available calibration.
        assert!(side.bins.iter().all(|bin| bin.probabilities == 0
            && bin.mean_probability.is_none()
            && bin.event_rate.is_none()));
        if side.event_defined {
            assert_eq!(
                side.counts.missing_probabilities,
                coverage.missing_probabilities
            );
            assert_eq!(
                side.counts.known_events + side.counts.unknown_events,
                side.counts.registered
            );
        } else {
            assert_eq!(side.counts.not_applicable, side.counts.registered);
        }
    }
}

pub(super) fn manifest(view: &ComparisonView, registered: bool) -> ValidationManifest {
    let r = &view.configuration;
    let source = if registered {
        ValidationSourceSelection::RegisteredRun {
            research: Box::new(view.original.configuration.clone()),
            research_build_fingerprint: view.original.context.build_fingerprint.clone(),
            comparison: Box::new(ValidationComparisonTemplate {
                intent_key: r.intent_key.clone(),
                score_threshold: r.score_threshold.clone(),
                outcome_event: r.outcome_event.clone(),
                rules: r.rules.clone(),
                retry: r.retry.clone(),
            }),
            comparison_build_fingerprint: view.context.build_fingerprint.clone(),
        }
    } else {
        ValidationSourceSelection::RetrospectiveReview {
            comparison: view.context.clone(),
        }
    };
    ValidationManifest {
        target: view.original.configuration.target.clone(),
        track: view.original.configuration.track,
        components: ValidationComponent::ALL,
        folds: vec![ValidationFold {
            fold_id: "fold".into(),
            partitions: view.original.configuration.partitions.clone(),
        }],
        final_holdout_fold_id: "fold".into(),
        scenarios: vec![ValidationScenario {
            scenario_id: "main".into(),
            fold_id: "fold".into(),
            evaluation: ValidationScenarioKind::Main {
                source: Box::new(source),
            },
        }],
    }
}

pub(super) async fn assert_complete_pages(
    pool: &PgPool,
    store: &PgStore,
    reg: &ComparisonRegistration,
    view: &ComparisonView,
    models: &RestoredComparisonModels,
) {
    assert_eq!(view.plan.input_pages().len(), 2);
    let facts = super::comparison_worker::facts(pool, reg.job_id()).await;
    let old = super::research_registration::old_products(pool).await;
    let origin = store.comparison_fixed_origin(&view.context).await.unwrap();
    let rules = ValidationRules::baseline();
    let declaration = manifest(view, false);
    let original_dependencies = Box::new(
        store
            .research_registration(view.original.context.job_id)
            .await
            .unwrap(),
    );
    let dependency_reserved = serde_json::to_vec(&original_dependencies).unwrap().len() + 32 * 1024;
    let bind = |m: &ValidationManifest, reserved: usize| {
        ValidationEvaluationSource::bind(
            m,
            "main",
            &origin,
            models,
            &rules,
            reserved.saturating_add(dependency_reserved),
            &|| Ok(()),
        )
    };
    let source = bind(&declaration, 0).unwrap();
    assert_planning_source(&source, &declaration, reg, models);
    let registered = manifest(view, true);
    let registered_source = bind(&registered, 0).unwrap();
    let registered_plan =
        ValidationPlanningSource::capture(&registered, &registered_source, 0, 0, &|| Ok(()))
            .unwrap();
    assert_eq!(registered_plan.original_counts(), &view.original.counts);
    assert_eq!(registered_plan.pages().len(), view.plan.input_pages().len());
    drop((registered_plan, registered_source));
    let dependencies =
        super::validation_dependencies::assert_source(&source, &original_dependencies);
    super::validation_dependency_inventory::assert_inventory(
        &source,
        &original_dependencies,
        &dependencies,
        &origin,
        models,
    );
    assert_eq!(source.source_scenario_id(), "main");
    assert_eq!(source.scenario_id(), "main");
    assert_eq!(source.view(), view);
    assert!(source.retained_bytes() > 0);
    assert!(bind(&manifest(view, true), 0).is_ok());
    assert!(bind(&declaration, usize::MAX).is_err());
    assert!(bind(&declaration, rules.maximum_frozen_bytes).is_err());
    assert!(
        ValidationEvaluationSource::bind(
            &declaration,
            "main",
            &origin,
            models,
            &rules,
            0,
            &|| Err(cancelled())
        )
        .is_err()
    );
    let mut request = view.context.request().unwrap();
    request.through_units = Some(view.units.len() - 1);
    let partial = store.comparison_view(&request).await.unwrap();
    let partial_origin = store
        .comparison_fixed_origin(&partial.context)
        .await
        .unwrap();
    assert!(
        ValidationEvaluationSource::bind(
            &manifest(&partial, false),
            "main",
            &partial_origin,
            models,
            &rules,
            0,
            &|| Ok(())
        )
        .is_err()
    );

    let mut progress = ValidationEvaluationProgress::new(&source).unwrap();
    let threshold_manifest = super::validation_threshold::manifest(view);
    let threshold_main = bind(&threshold_manifest, source.retained_bytes()).unwrap();
    let threshold_source = super::validation_threshold::assert_source(
        &threshold_manifest,
        &threshold_main,
        &source,
        source.retained_bytes(),
    );
    let mut threshold_progress = ValidationEvaluationProgress::new(&threshold_main).unwrap();
    let mut threshold_visits = threshold_source.reference_visits();
    let mut repeat = ValidationEvaluationProgress::new(&source).unwrap();
    let pair = (ValidationComponent::B1, ValidationComponent::B0Historical);
    let mut ranking = ValidationRankingCollector::new(&source, pair).unwrap();
    let mut ranking_repeat = ValidationRankingCollector::new(&source, pair).unwrap();
    let mut ranking_missing = ValidationRankingCollector::new(&source, pair).unwrap();
    let other_source = bind(&manifest(view, true), 0).unwrap();
    let mut wrong_source = ValidationRankingCollector::new(&other_source, pair).unwrap();
    let mut calibration =
        ValidationCalibrationCollector::new(&source, ValidationComponent::B1).unwrap();
    let mut calibration_repeat =
        ValidationCalibrationCollector::new(&source, ValidationComponent::B1).unwrap();
    let mut calibration_missing =
        ValidationCalibrationCollector::new(&source, ValidationComponent::B1).unwrap();
    let mut calibration_wrong =
        ValidationCalibrationCollector::new(&other_source, ValidationComponent::B1).unwrap();
    let mut calibration_control =
        ValidationCalibrationCollector::new(&source, ValidationComponent::B0Historical).unwrap();
    assert!(
        ValidationEvaluationProgress::new(&source)
            .unwrap()
            .finish(&|| Ok(()))
            .is_err()
    );
    let mut total = 0;
    // This fixture has exactly two pages. Keep only these bounded inputs for the post-Cal pass.
    let mut mapping_pages = [None, None];
    let mut foreign_mapping_page = None;
    let mut dependency_previous_page_bytes = 0;
    for (ordinal, mapping_page) in mapping_pages.iter_mut().enumerate() {
        let input = store.comparison_input_page(reg, ordinal).await.unwrap();
        let mut prediction = super::comparison_pages::page(store, reg, view, models, ordinal).await;
        // Exercise the existing physical publication port; later validation storage reuses it.
        let publication = store
            .comparison_prediction_publication(reg, models, &prediction.prediction, 0)
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(&publication).unwrap()["content_hash"],
            prediction.prediction.content_hash()
        );
        if ordinal == 0 {
            let wrong_publication = models.models().values().next().unwrap().publication();
            assert!(
                progress
                    .accept(&input, &prediction, wrong_publication, 0, &|| Ok(()))
                    .is_err()
            );
            assert_eq!(progress.accepted_pages(), 0);
            let next = prediction.next_input_page;
            prediction.next_input_page = None;
            assert!(
                progress
                    .accept(&input, &prediction, &publication, 0, &|| Ok(()))
                    .is_err()
            );
            assert_eq!(progress.accepted_pages(), 0);
            prediction.next_input_page = next;
            let context = prediction.context.clone();
            prediction.context.read_as_of += chrono::Duration::microseconds(1);
            assert!(
                progress
                    .accept(&input, &prediction, &publication, 0, &|| Ok(()))
                    .is_err()
            );
            prediction.context = context;
            for reserved in [usize::MAX, rules.maximum_frozen_bytes] {
                assert!(
                    progress
                        .accept(&input, &prediction, &publication, reserved, &|| Ok(()))
                        .is_err()
                );
                assert_eq!(progress.accepted_pages(), 0);
            }
        } else {
            let mut out_of_order = ValidationEvaluationProgress::new(&source).unwrap();
            assert!(
                out_of_order
                    .accept(&input, &prediction, &publication, 0, &|| Ok(()))
                    .is_err()
            );
            assert_eq!(out_of_order.accepted_pages(), 0);
        }
        let calls = AtomicUsize::new(0);
        if ordinal == 0 {
            foreign_mapping_page = Some(
                ValidationEvaluationProgress::new(&other_source)
                    .unwrap()
                    .accept(&input, &prediction, &publication, 0, &|| Ok(()))
                    .unwrap(),
            );
        }
        let page = progress
            .accept(
                &input,
                &prediction,
                &publication,
                ranking.retained_bytes() + calibration.retained_bytes(),
                &|| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(page.ordinal(), ordinal);
        assert_eq!(page.source_hash(), source.content_hash());
        assert_eq!(page.rows().len(), view.plan.input_pages()[ordinal].samples);
        {
            let extra = source.retained_bytes()
                + serde_json::to_vec(&page).unwrap().len()
                + ranking.retained_bytes()
                + calibration.retained_bytes()
                + dependency_previous_page_bytes;
            let threshold_page = threshold_progress
                .accept(
                    &input,
                    &prediction,
                    &publication,
                    extra + threshold_source.retained_bytes(),
                    &|| Ok(()),
                )
                .unwrap();
            threshold_visits = super::validation_threshold::assert_page(
                &threshold_source,
                &threshold_page,
                &page,
                threshold_visits,
                extra,
            );
        }
        super::validation_dependencies::assert_page(
            &dependencies,
            &page,
            foreign_mapping_page.as_ref(),
            other_source.retained_bytes()
                + ranking.retained_bytes()
                + ranking_repeat.retained_bytes()
                + wrong_source.retained_bytes()
                + calibration.retained_bytes()
                + calibration_repeat.retained_bytes()
                + calibration_missing.retained_bytes()
                + calibration_wrong.retained_bytes()
                + calibration_control.retained_bytes()
                + serde_json::to_vec(&(&input, &prediction, &publication, &foreign_mapping_page))
                    .unwrap()
                    .len()
                + dependency_previous_page_bytes
                + 64 * 1024,
        );
        assert!(calibration_wrong.accept(&page, 0, &|| Ok(())).is_err());
        assert_eq!(calibration_wrong.accepted_pages(), 0);
        if ordinal == 0 {
            calibration_missing
                .accept(&page, calibration.retained_bytes(), &|| Ok(()))
                .unwrap();
        } else {
            assert!(
                ValidationCalibrationCollector::new(&source, ValidationComponent::B1)
                    .unwrap()
                    .accept(&page, 0, &|| Ok(()))
                    .is_err()
            );
        }
        calibration
            .accept(
                &page,
                ranking.retained_bytes() + calibration_repeat.retained_bytes(),
                &|| Ok(()),
            )
            .unwrap();
        calibration_control
            .accept(&page, calibration.retained_bytes(), &|| Ok(()))
            .unwrap();
        assert!(calibration.accept(&page, 0, &|| Ok(())).is_err());
        assert_eq!(calibration.accepted_pages(), ordinal + 1);
        assert!(wrong_source.accept(&page, 0, &|| Ok(())).is_err());
        assert_eq!(wrong_source.accepted_pages(), 0);
        if ordinal == 0 {
            ranking_missing.accept(&page, 0, &|| Ok(())).unwrap();
            for reserved in [usize::MAX, rules.maximum_frozen_bytes] {
                assert!(ranking.accept(&page, reserved, &|| Ok(())).is_err());
                assert_eq!(ranking.accepted_pages(), 0);
            }
        } else {
            assert!(
                ValidationRankingCollector::new(&source, pair)
                    .unwrap()
                    .accept(&page, 0, &|| Ok(()))
                    .is_err()
            );
        }
        let ranking_calls = AtomicUsize::new(0);
        ranking
            .accept(&page, 0, &|| {
                ranking_calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        let fail_at = ranking_calls.load(Ordering::SeqCst) - 1;
        ranking_calls.store(0, Ordering::SeqCst);
        assert_eq!(
            ranking_repeat
                .accept(&page, 0, &|| {
                    if ranking_calls.fetch_add(1, Ordering::SeqCst) == fail_at {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code(),
            "cancelled"
        );
        assert_eq!(ranking_repeat.accepted_pages(), ordinal);
        ranking_repeat.accept(&page, 0, &|| Ok(())).unwrap();
        assert!(ranking.accept(&page, 0, &|| Ok(())).is_err());
        assert_eq!(ranking.accepted_pages(), ordinal + 1);
        for (row, original) in page.rows().iter().zip(&input.original().batch.samples) {
            assert_eq!(row.original().ordinal, total);
            assert_eq!(row.original().original_sample_hash, original.content_hash);
            assert_eq!(row.original().outcome, original.outcome);
            assert_eq!(row.original().dependency, original.dependency);
            assert_eq!(row.model_rows().len(), 7);
            for component in ValidationComponent::ALL {
                assert_eq!(row.component(component).component(), component);
            }
            total += 1;
        }
        let fail_at = calls.load(Ordering::SeqCst);
        let calls = AtomicUsize::new(0);
        assert!(
            repeat
                .accept(&input, &prediction, &publication, 0, &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) + 1 == fail_at {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                })
                .is_err()
        );
        assert_eq!(repeat.accepted_pages(), ordinal);
        let repeated = repeat
            .accept(&input, &prediction, &publication, 0, &|| Ok(()))
            .unwrap();
        assert_eq!(
            serde_json::to_vec(&page).unwrap(),
            serde_json::to_vec(&repeated).unwrap()
        );
        calibration_repeat
            .accept(&repeated, calibration.retained_bytes(), &|| Ok(()))
            .unwrap();
        assert!(
            progress
                .accept(&input, &prediction, &publication, 0, &|| Ok(()))
                .is_err()
        );
        assert_eq!(progress.accepted_pages(), ordinal + 1);
        if ordinal == 0 {
            let mut missing = ValidationEvaluationProgress::new(&source).unwrap();
            missing
                .accept(&input, &prediction, &publication, 0, &|| Ok(()))
                .unwrap();
            assert!(missing.finish(&|| Ok(())).is_err());
        }
        dependency_previous_page_bytes += serde_json::to_vec(&page).unwrap().len();
        *mapping_page = Some(page);
    }
    let result = progress.finish(&|| Ok(())).unwrap();
    let repeated = repeat.finish(&|| Ok(())).unwrap();
    assert_eq!(total, view.original.counts.registered);
    assert_eq!(result.original_counts(), &view.original.counts);
    assert_eq!(result.pages(), 2);
    assert_eq!(result.model_rows(), total * 7);
    assert_eq!(result.components(), total * 8);
    assert_eq!(result.page_chain_hash(), repeated.page_chain_hash());
    assert!(calibration_missing.finish(&result, 0, &|| Ok(())).is_err());
    let threshold_complete = threshold_progress.finish(&|| Ok(())).unwrap();
    assert_eq!(
        threshold_complete.original_counts(),
        result.original_counts()
    );
    assert_eq!(threshold_complete.pages(), result.pages());
    assert_eq!(threshold_complete.components(), result.components());
    assert!(calibration_wrong.finish(&result, 0, &|| Ok(())).is_err());
    assert!(
        calibration
            .finish(&result, rules.maximum_frozen_bytes, &|| Ok(()))
            .is_err()
    );
    assert_eq!(
        calibration
            .finish(&result, 0, &|| Err(cancelled()))
            .unwrap_err()
            .code(),
        "cancelled"
    );
    let calibrated = calibration
        .finish(
            &result,
            ranking.retained_bytes() + calibration_repeat.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    let calibrated_repeat = calibration_repeat
        .finish(
            &repeated,
            calibration.retained_bytes() + calibrated.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    let control = calibration_control
        .finish(
            &result,
            calibrated.retained_bytes() + calibrated_repeat.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&calibrated).unwrap(),
        serde_json::to_vec(&calibrated_repeat).unwrap()
    );
    assert_eq!(
        calibrated.scan().page_chain_hash(),
        result.page_chain_hash()
    );
    assert_eq!(calibrated.original_models_hash(), models.content_hash());
    assert_eq!(calibrated.track(), view.original.configuration.track);
    assert_eq!(calibrated.component(), ValidationComponent::B1);
    assert_eq!(
        calibrated
            .purposes()
            .values()
            .map(|c| c.registered)
            .sum::<usize>(),
        total
    );
    assert_eq!(
        calibrated.fit().eligible_samples(),
        calibrated.purposes()[&ValidationEvaluationPurpose::CalibrationFit].eligible_events
    );
    assert_eq!(
        calibrated
            .combined_groups()
            .values()
            .map(|c| c.samples)
            .sum::<usize>(),
        calibrated.fit().eligible_samples()
    );
    assert!(!calibrated.calibration_input_hash().is_empty());
    assert!(ValidationCalibrationMap::new(&other_source, &calibrated, 0, &|| Ok(())).is_err());
    assert!(ValidationCalibrationMap::new(&source, &calibrated, usize::MAX, &|| Ok(())).is_err());
    assert!(ValidationCalibrationMap::new(&source, &calibrated, 0, &|| Err(cancelled())).is_err());
    let held = calibration.retained_bytes()
        + calibration_repeat.retained_bytes()
        + calibration_missing.retained_bytes()
        + calibration_wrong.retained_bytes()
        + calibrated_repeat.retained_bytes()
        + ranking.retained_bytes()
        + ranking_repeat.retained_bytes()
        + ranking_missing.retained_bytes()
        + wrong_source.retained_bytes()
        + serde_json::to_vec(&foreign_mapping_page).unwrap().len();
    let page_bytes = mapping_pages
        .each_ref()
        .map(|p| serde_json::to_vec(p.as_ref().unwrap()).unwrap().len());
    assert_calibration_support(
        &calibrated,
        source.retained_bytes()
            + dependency_reserved
            + other_source.retained_bytes()
            + held
            + calibration_control.retained_bytes()
            + control.retained_bytes()
            + page_bytes.iter().sum::<usize>(),
    );
    let mapping = ValidationCalibrationMap::new(
        &source,
        &calibrated,
        held + page_bytes.iter().sum::<usize>(),
        &|| Ok(()),
    )
    .unwrap();
    let repeated_mapping = ValidationCalibrationMap::new(
        &source,
        &calibrated_repeat,
        held + calibrated.retained_bytes()
            + mapping.retained_bytes()
            + page_bytes.iter().sum::<usize>(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(mapping.content_hash(), repeated_mapping.content_hash());
    assert!(std::ptr::eq(mapping.calibration(), &calibrated));
    assert!(
        mapping
            .map_page(foreign_mapping_page.as_ref().unwrap(), held, &|| Ok(()))
            .is_err()
    );
    let mut mapped_count = 0;
    for (ordinal, page) in mapping_pages.iter().enumerate() {
        let page = page.as_ref().unwrap();
        let other = held + repeated_mapping.retained_bytes() + page_bytes[1 - ordinal];
        assert!(
            mapping
                .map_page(page, rules.maximum_frozen_bytes, &|| Ok(()))
                .is_err()
        );
        let calls = AtomicUsize::new(0);
        let mapped = mapping
            .map_page(page, other, &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        let fail_at = calls.load(Ordering::SeqCst) - 1;
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            mapping
                .map_page(page, other + mapped.retained_bytes(), &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) == fail_at {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code(),
            "cancelled"
        );
        let repeated = mapping
            .map_page(page, other + mapped.retained_bytes(), &|| Ok(()))
            .unwrap();
        assert_eq!(
            serde_json::to_vec(&mapped).unwrap(),
            serde_json::to_vec(&repeated).unwrap()
        );
        assert_eq!(mapped.source_hash(), source.content_hash());
        assert_eq!(mapped.calibration_hash(), calibrated.content_hash());
        assert_eq!(mapped.mapping_hash(), mapping.content_hash());
        assert_eq!(mapped.original_page_hash(), page.content_hash());
        assert_eq!(mapped.original_page_ordinal(), ordinal);
        assert_eq!(mapped.component(), ValidationComponent::B1);
        assert_eq!(mapped.rows().len(), page.rows().len());
        for (original, row) in page.rows().iter().zip(mapped.rows()) {
            assert!(std::ptr::eq(row.original(), original));
            assert_eq!(
                row.decision(),
                original.component(ValidationComponent::B1).score()
            );
            assert_eq!(row.fit_status(), calibrated.fit().status());
            assert_eq!(row.mapped().is_some(), row.decision().score.is_some());
            // This actual fixture is unavailable; nonempty arithmetic is covered by original unit computations.
            assert!(row.probability().is_none());
        }
        mapped_count += mapped.rows().len();
    }
    assert_eq!(mapped_count, total);
    let probability_held = held
        + mapping.retained_bytes()
        + repeated_mapping.retained_bytes()
        + calibration_control.retained_bytes()
        + page_bytes.iter().sum::<usize>();
    assert!(
        ValidationProbabilityCollector::new(&other_source, &calibrated, &control, 0, &|| Ok(()))
            .is_err()
    );
    assert!(
        ValidationProbabilityCollector::new(&source, &calibrated, &calibrated, 0, &|| Ok(()))
            .is_err()
    );
    assert!(
        ValidationProbabilityCollector::new(&source, &calibrated, &control, usize::MAX, &|| Ok(()))
            .is_err()
    );
    assert!(
        ValidationProbabilityCollector::new(
            &source,
            &calibrated,
            &control,
            0,
            &|| Err(cancelled())
        )
        .is_err()
    );
    let mut scoring = ValidationProbabilityCollector::new(
        &source,
        &calibrated,
        &control,
        probability_held,
        &|| Ok(()),
    )
    .unwrap();
    let mut scoring_repeat = ValidationProbabilityCollector::new(
        &source,
        &calibrated_repeat,
        &control,
        probability_held + scoring.retained_bytes().unwrap(),
        &|| Ok(()),
    )
    .unwrap();
    assert!(scoring.finish(&result, 0, &|| Ok(())).is_err());
    assert!(
        scoring
            .accept(foreign_mapping_page.as_ref().unwrap(), 0, &|| Ok(()))
            .is_err()
    );
    assert!(
        scoring
            .accept(mapping_pages[1].as_ref().unwrap(), 0, &|| Ok(()))
            .is_err()
    );
    assert_eq!(scoring.accepted_pages(), 0);
    let mut scored_rows = 0;
    for (ordinal, page) in mapping_pages.iter().enumerate() {
        let page = page.as_ref().unwrap();
        assert!(
            scoring
                .accept(page, rules.maximum_frozen_bytes, &|| Ok(()))
                .is_err()
        );
        assert_eq!(scoring.accepted_pages(), ordinal);
        let calls = AtomicUsize::new(0);
        let scored = scoring
            .accept(
                page,
                probability_held + scoring_repeat.retained_bytes().unwrap(),
                &|| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
        let fail_at = calls.load(Ordering::SeqCst) - 1;
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            scoring_repeat
                .accept(
                    page,
                    probability_held + scoring.retained_bytes().unwrap() + scored.retained_bytes(),
                    &|| {
                        if calls.fetch_add(1, Ordering::SeqCst) == fail_at {
                            Err(cancelled())
                        } else {
                            Ok(())
                        }
                    }
                )
                .unwrap_err()
                .code(),
            "cancelled"
        );
        assert_eq!(scoring_repeat.accepted_pages(), ordinal);
        let repeated = scoring_repeat
            .accept(
                page,
                probability_held + scoring.retained_bytes().unwrap() + scored.retained_bytes(),
                &|| Ok(()),
            )
            .unwrap();
        assert_eq!(
            serde_json::to_vec(&scored).unwrap(),
            serde_json::to_vec(&repeated).unwrap()
        );
        assert_eq!(scored.source_hash(), source.content_hash());
        assert_eq!(scored.original_page_hash(), page.content_hash());
        assert_eq!(scored.original_page_ordinal(), ordinal);
        assert_eq!(scored.rows().len(), page.rows().len());
        assert_eq!(
            scored.candidate().calibration_hash(),
            calibrated.content_hash()
        );
        assert_eq!(scored.baseline().calibration_hash(), control.content_hash());
        for (original, row) in page.rows().iter().zip(scored.rows()) {
            assert_eq!(row.ordinal, original.original().ordinal);
            assert_eq!(row.original_row_hash, original.content_hash());
            assert_eq!(
                &row.candidate.original_cohort,
                original.component(ValidationComponent::B1).model().cohort()
            );
            assert_eq!(
                &row.baseline.original_event,
                original
                    .component(ValidationComponent::B0Historical)
                    .model()
                    .outcome()
            );
        }
        scored_rows += scored.rows().len();
        assert!(scoring.accept(page, 0, &|| Ok(())).is_err());
        if ordinal == 0 {
            assert!(scoring.finish(&result, 0, &|| Ok(())).is_err());
        }
    }
    assert_eq!(scored_rows, total);
    assert!(scoring.finish(&result, usize::MAX, &|| Ok(())).is_err());
    assert_eq!(
        scoring
            .finish(&result, 0, &|| Err(cancelled()))
            .unwrap_err()
            .code(),
        "cancelled"
    );
    let probability = scoring
        .finish(
            &result,
            probability_held + scoring_repeat.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
    let probability_repeat = scoring_repeat
        .finish(
            &result,
            probability_held + scoring.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&probability).unwrap(),
        serde_json::to_vec(&probability_repeat).unwrap()
    );
    assert_eq!(
        probability.scan().page_chain_hash(),
        result.page_chain_hash()
    );
    assert_eq!(
        probability
            .purposes()
            .values()
            .map(|p| p.counts.registered)
            .sum::<usize>(),
        total
    );
    for p in probability.purposes().values() {
        assert_eq!(
            p.candidate_original.counts.registered_samples,
            p.counts.candidate.eligible_events
        );
        assert_eq!(
            p.candidate_coverage.probabilities + p.candidate_coverage.missing_probabilities,
            p.counts.registered
        );
    }
    assert_test_reliability(&probability);
    super::validation_dependency_cohorts::assert_complete(
        super::validation_dependency_cohorts::Inputs {
            source: &source,
            dependencies: &dependencies,
            pages: &mapping_pages,
            calibrations: [&calibrated, &control],
            probability: &probability,
            reserved: source.retained_bytes()
                + dependencies.retained_bytes()
                + other_source.retained_bytes()
                + probability_held
                + calibrated.retained_bytes()
                + control.retained_bytes()
                + scoring.retained_bytes().unwrap()
                + scoring_repeat.retained_bytes().unwrap()
                + serde_json::to_vec(&(&probability, &probability_repeat))
                    .unwrap()
                    .len(),
        },
    );

    assert!(ranking_missing.finish(&result, 0, &|| Ok(())).is_err());
    assert!(wrong_source.finish(&result, 0, &|| Ok(())).is_err());
    assert!(
        ranking
            .finish(&result, rules.maximum_frozen_bytes, &|| Ok(()))
            .is_err()
    );
    let ranking_calls = AtomicUsize::new(0);
    let ranked = ranking
        .finish(&result, 0, &|| {
            ranking_calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let fail_at = ranking_calls.load(Ordering::SeqCst) - 1;
    ranking_calls.store(0, Ordering::SeqCst);
    assert_eq!(
        ranking
            .finish(&result, 0, &|| {
                if ranking_calls.fetch_add(1, Ordering::SeqCst) == fail_at {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
        "cancelled"
    );
    let ranked_repeat = ranking_repeat.finish(&repeated, 0, &|| Ok(())).unwrap();
    assert_eq!(
        serde_json::to_vec(&ranked).unwrap(),
        serde_json::to_vec(&ranked_repeat).unwrap()
    );
    assert_eq!(ranked.scan().page_chain_hash(), result.page_chain_hash());
    assert_eq!(
        ranked
            .purposes()
            .values()
            .map(|p| p.counts.registered)
            .sum::<usize>(),
        total
    );
    for p in ranked.purposes().values() {
        assert_eq!(
            p.candidate_original.eligible_samples(),
            p.counts.candidate.eligible_events
        );
        assert_eq!(
            p.baseline_original.eligible_samples(),
            p.counts.baseline.eligible_events
        );
        match (&p.paired, view.original.configuration.track) {
            (
                ValidationPairedRanking::Common {
                    candidate,
                    baseline,
                },
                ResearchTrack::Common,
            ) => {
                assert_eq!(candidate.eligible_samples(), p.counts.common_paired_events);
                assert_eq!(baseline.eligible_samples(), p.counts.common_paired_events);
            }
            (ValidationPairedRanking::DetectorNotApplicable, ResearchTrack::Detector) => {}
            _ => panic!("original track must be preserved"),
        }
    }
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&repeated).unwrap()
    );
    assert_eq!(
        super::comparison_worker::facts(pool, reg.job_id()).await,
        facts
    );
    assert_eq!(super::research_registration::old_products(pool).await, old);
}

pub(super) async fn assert_empty_source(pool: &PgPool, store: &PgStore, view: &ComparisonView) {
    let reg = store
        .comparison_registration(view.context.job_id)
        .await
        .unwrap();
    let models = restore_comparison_models(store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(view.original.counts.registered, 0);
    assert!(view.plan.input_pages().is_empty());
    assert_eq!(models.models().len(), 7);
    let origin = store.comparison_fixed_origin(&view.context).await.unwrap();
    let rules = ValidationRules::baseline();
    let source = ValidationEvaluationSource::bind(
        &manifest(view, false),
        "main",
        &origin,
        &models,
        &rules,
        0,
        &|| Ok(()),
    )
    .unwrap();
    let threshold_manifest = super::validation_threshold::manifest(view);
    let threshold_main = ValidationEvaluationSource::bind(
        &threshold_manifest,
        "main",
        &origin,
        &models,
        &rules,
        source.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let threshold_source = super::validation_threshold::assert_source(
        &threshold_manifest,
        &threshold_main,
        &source,
        source.retained_bytes(),
    );
    assert_eq!(threshold_source.main().view().original.counts.registered, 0);
    assert_eq!(
        ValidationEvaluationProgress::new(&threshold_main)
            .unwrap()
            .finish(&|| Ok(()))
            .unwrap()
            .pages(),
        0
    );
    let original = Box::new(
        store
            .research_registration(view.original.context.job_id)
            .await
            .unwrap(),
    );
    assert_planning_source(&source, &manifest(view, false), &reg, &models);
    let dependencies = super::validation_dependencies::assert_source(&source, &original);
    super::validation_dependency_inventory::assert_inventory(
        &source,
        &original,
        &dependencies,
        &origin,
        &models,
    );
    assert_eq!(dependencies.preparation().counts.registered, 0);
    super::validation_attribution::assert_days(pool, &reg, &source, &models).await;
    let result = ValidationEvaluationProgress::new(&source)
        .unwrap()
        .finish(&|| Ok(()))
        .unwrap();
    assert_eq!(result.pages(), 0);
    assert_eq!(result.components(), 0);
    assert_eq!(result.model_rows(), 0);
    assert_eq!(result.original_counts(), &view.original.counts);
    let calibration =
        ValidationCalibrationCollector::new(&source, ValidationComponent::B1).unwrap();
    let calibrated = calibration.finish(&result, 0, &|| Ok(())).unwrap();
    assert_eq!(calibrated.original_models_hash(), models.content_hash());
    assert_eq!(calibrated.scan().source_hash(), source.content_hash());
    assert_eq!(calibrated.purposes().len(), 5);
    assert!(calibrated.purposes().values().all(|c| c.registered == 0));
    assert!(calibrated.combined_groups().is_empty());
    assert!(calibrated.fit().blocks().is_empty());
    let control = ValidationCalibrationCollector::new(&source, ValidationComponent::B0Historical)
        .unwrap()
        .finish(&result, calibrated.retained_bytes(), &|| Ok(()))
        .unwrap();
    assert_calibration_support(
        &calibrated,
        source.retained_bytes() + calibration.retained_bytes() + control.retained_bytes(),
    );
    let scoring = ValidationProbabilityCollector::new(
        &source,
        &calibrated,
        &control,
        calibration.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let probability = scoring
        .finish(&result, calibration.retained_bytes(), &|| Ok(()))
        .unwrap();
    assert_eq!(probability.scan().pages(), 0);
    assert_eq!(probability.purposes().len(), 5);
    assert_test_reliability(&probability);
    super::validation_dependency_cohorts::assert_complete(
        super::validation_dependency_cohorts::Inputs {
            source: &source,
            dependencies: &dependencies,
            pages: &[],
            calibrations: [&calibrated, &control],
            probability: &probability,
            reserved: source.retained_bytes()
                + dependencies.retained_bytes()
                + calibration.retained_bytes()
                + calibrated.retained_bytes()
                + control.retained_bytes()
                + scoring.retained_bytes().unwrap()
                + serde_json::to_vec(&probability).unwrap().len(),
        },
    );

    assert!(
        probability.purposes().values().all(
            |p| p.counts.registered == 0 && p.candidate_original.counts.registered_samples == 0
        )
    );
    let mapping =
        ValidationCalibrationMap::new(&source, &calibrated, calibration.retained_bytes(), &|| {
            Ok(())
        })
        .unwrap();
    assert_eq!(mapping.calibration().scan().pages(), 0);
    assert_eq!(
        mapping.calibration().original_models_hash(),
        models.content_hash()
    );
    assert!(!mapping.content_hash().is_empty());
    let ranking = ValidationRankingCollector::new(
        &source,
        (ValidationComponent::B1, ValidationComponent::B0Historical),
    )
    .unwrap();
    let ranked = ranking.finish(&result, 0, &|| Ok(())).unwrap();
    assert_eq!(ranked.scan().source_hash(), source.content_hash());
    assert_eq!(ranked.purposes().len(), 5);
    assert!(
        ranked
            .purposes()
            .values()
            .all(|p| p.counts.registered == 0 && p.candidate_original.eligible_samples() == 0)
    );
    assert!(
        ValidationEvaluationProgress::new(&source)
            .unwrap()
            .finish(&|| Err(cancelled()))
            .is_err()
    );
    let mut req = view.context.request().unwrap();
    req.through_units = Some(view.units.len() - 1);
    let partial = store.comparison_view(&req).await.unwrap();
    let origin = store
        .comparison_fixed_origin(&partial.context)
        .await
        .unwrap();
    assert!(
        ValidationEvaluationSource::bind(
            &manifest(&partial, false),
            "main",
            &origin,
            &models,
            &rules,
            0,
            &|| Ok(())
        )
        .is_err()
    );
    let before = super::comparison_worker::facts(pool, reg.job_id()).await;
    // A second identity shares the same empty research; original models cannot cross jobs.
    let mut req = reg.request().clone();
    req.intent_key = "synthetic-validation-other-comparison".into();
    let other = store.create_comparison_job(&req).await.unwrap().id;
    let (_send, stop) = watch::channel(false);
    run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(other))
        .await
        .unwrap();
    let other_view = super::comparison_body_queries::view(store, other).await;
    let origin = store
        .comparison_fixed_origin(&other_view.context)
        .await
        .unwrap();
    assert!(
        ValidationEvaluationSource::bind(
            &manifest(&other_view, false),
            "main",
            &origin,
            &models,
            &rules,
            0,
            &|| Ok(())
        )
        .is_err()
    );
    assert_eq!(
        super::comparison_worker::facts(pool, reg.job_id()).await,
        before
    );
}
