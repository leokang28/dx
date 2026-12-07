//! Actual inventory authority reuses existing full/empty publications; no extra database setup.
use dx::{
    application::{
        comparison_model_restoration::RestoredComparisonModels,
        comparison_queries::ComparisonReadOrigin,
        research_runs::ResearchRegistration,
        validation_dependencies::ValidationDependencySource,
        validation_dependency_inventory::{
            ValidationDependencyCollector, ValidationDependencyScenarioBinding as Binding,
        },
        validation_dependency_projection::project_validation_dependencies,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_manifest::{
            ValidationModelAlternative, ValidationScenario, ValidationScenarioKind,
        },
        validation_planning_source::ValidationPlanningSource,
        validation_sensitivity_source::ValidationSensitivitySource,
    },
    domain::{
        error::DomainError, policy::content_hash, research_request::ResearchComparison,
        validation_rules::ValidationRules,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_inventory(
    source: &ValidationEvaluationSource<'_>,
    original: &ResearchRegistration,
    dependencies: &ValidationDependencySource<'_>,
    origin: &ComparisonReadOrigin,
    models: &RestoredComparisonModels,
) {
    let before = content_hash(original).unwrap();
    let n = dependencies.preparation().samples.len();
    let mut manifest = super::validation_evaluation::manifest(source.view(), false);
    let mut threshold = source.view().configuration.score_threshold.clone();
    threshold.threshold = if threshold.value().unwrap().is_zero() {
        "1"
    } else {
        "0"
    }
    .into();
    manifest.scenarios.extend([
        ValidationScenario {
            scenario_id: "cutoff".into(),
            fold_id: "fold".into(),
            evaluation: ValidationScenarioKind::Threshold {
                main_scenario_id: "main".into(),
                score_threshold: threshold,
            },
        },
        ValidationScenario {
            scenario_id: "alternative".into(),
            fold_id: "fold".into(),
            evaluation: ValidationScenarioKind::ModelVersion {
                main_scenario_id: "main".into(),
                alternative: ValidationModelAlternative::NoAlternativeSelected {},
            },
        },
    ]);
    manifest.validate().unwrap();
    let mut collector =
        ValidationDependencyCollector::new(&manifest, source.retained_bytes(), &|| Ok(())).unwrap();
    assert_eq!(
        collector.finish(0, &|| Ok(())).err().unwrap().code(),
        "context_conflict"
    );

    // Same main context and name, but a different full protocol is not interchangeable.
    assert_eq!(
        collector
            .accept(
                source,
                project_validation_dependencies(
                    dependencies,
                    collector.retained_bytes().unwrap(),
                    &|| Ok(())
                )
                .unwrap(),
                0,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(collector.accepted_sources(), 0);

    let rules = ValidationRules::baseline();
    let current = ValidationEvaluationSource::bind(
        &manifest,
        "main",
        origin,
        models,
        &rules,
        source.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let bound = ValidationDependencySource::bind(
        &current,
        original,
        collector.retained_bytes().unwrap() + dependencies.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    // An actual new source also cannot consume an old protocol's otherwise identical projection.
    assert_eq!(
        collector
            .accept(
                &current,
                project_validation_dependencies(
                    dependencies,
                    collector.retained_bytes().unwrap()
                        + current.retained_bytes()
                        + bound.retained_bytes(),
                    &|| Ok(())
                )
                .unwrap(),
                0,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(collector.accepted_sources(), 0);

    let candidate = || {
        project_validation_dependencies(&bound, collector.retained_bytes().unwrap(), &|| Ok(()))
            .unwrap()
    };
    let p = candidate();
    {
        let labels = super::validation_rolling_labels::assert_original_labels(
            &bound,
            &p,
            original,
            current.retained_bytes()
                + dependencies.retained_bytes()
                + collector.retained_bytes().unwrap(),
        );
        let held = dependencies.retained_bytes()
            + collector.retained_bytes().unwrap()
            + bound.retained_bytes()
            + p.retained_bytes();
        let planning = ValidationPlanningSource::capture(
            &manifest,
            &current,
            labels.reference_visits(),
            held + labels.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        super::validation_sensitivity_source::assert_source(
            &current, &planning, &labels, models, source, held,
        );
        // Independently reject a label proof from the other full protocol, even when
        // the actual source and planning proof are both correct.
        {
            let held = held
                + labels.retained_bytes()
                + planning.retained_bytes()
                + current.retained_bytes();
            let other_projection =
                project_validation_dependencies(dependencies, held, &|| Ok(())).unwrap();
            let other_labels =
                dx::application::validation_rolling_labels::project_validation_rolling_labels(
                    dependencies,
                    &other_projection,
                    planning.reference_visits(),
                    held,
                    &|| Ok(()),
                )
                .unwrap();
            assert_eq!(
                ValidationSensitivitySource::capture(
                    &current,
                    &planning,
                    &other_labels,
                    other_labels.reference_visits(),
                    held + other_projection.retained_bytes(),
                    &|| Ok(())
                )
                .unwrap_err()
                .code(),
                "context_conflict"
            );
        }
        // Identical physical results under another full protocol cannot supply the proof.
        assert_eq!(
            ValidationSensitivitySource::capture(
                source,
                &planning,
                &labels,
                planning.reference_visits(),
                held + current.retained_bytes(),
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "context_conflict"
        );
    }
    assert!(
        dx::application::validation_rolling_labels::project_validation_rolling_labels(
            dependencies,
            &p,
            0,
            bound.retained_bytes(),
            &|| Ok(())
        )
        .is_err()
    ); // The same physical research under another protocol cannot lend its source proof.
    assert_eq!(
        collector
            .accept(&current, p, usize::MAX, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(collector.accepted_sources(), 0);
    let p =
        project_validation_dependencies(&bound, collector.retained_bytes().unwrap(), &|| Ok(()))
            .unwrap();
    let expected_projection_hash = p.content_hash().to_owned();
    let calls = AtomicUsize::new(0);
    collector
        .accept(&current, p, bound.retained_bytes(), &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert_eq!(collector.accepted_sources(), 1);
    let count = calls.load(Ordering::SeqCst);
    for stop in [0, count / 2, count - 1] {
        let mut cancelled = ValidationDependencyCollector::new(
            &manifest,
            collector.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
        let p = project_validation_dependencies(
            &bound,
            collector.retained_bytes().unwrap() + cancelled.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
        let at = AtomicUsize::new(0);
        assert_eq!(
            cancelled
                .accept(
                    &current,
                    p,
                    collector.retained_bytes().unwrap() + bound.retained_bytes(),
                    &|| {
                        if at.fetch_add(1, Ordering::SeqCst) == stop {
                            Err(DomainError::new("cancelled", "synthetic", "cancelled").into())
                        } else {
                            Ok(())
                        }
                    }
                )
                .unwrap_err()
                .code(),
            "cancelled"
        );
        assert_eq!(cancelled.accepted_sources(), 0);
        assert!(cancelled.finish(0, &|| Ok(())).is_err());
    }
    let duplicate =
        project_validation_dependencies(&bound, collector.retained_bytes().unwrap(), &|| Ok(()))
            .unwrap();
    assert_eq!(
        collector
            .accept(&current, duplicate, bound.retained_bytes(), &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(collector.accepted_sources(), 1);
    calls.store(0, Ordering::SeqCst);
    let result = collector
        .finish(current.retained_bytes() + bound.retained_bytes(), &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert_eq!(result.manifest(), &manifest.normalized().unwrap());
    assert_eq!(result.sources().len(), 1);
    assert_eq!(result.registered_samples(), n);
    assert_eq!(result.declared_scenario_samples(), 2 * n);
    assert_eq!(
        result.sources()[0].projection_hash,
        expected_projection_hash
    );
    assert_eq!(result.sources()[0].source_hash, current.content_hash());
    assert_eq!(
        result.sources()[0].dependency_source_hash,
        bound.content_hash()
    );
    assert_eq!(
        result
            .scenarios()
            .iter()
            .map(|s| s.binding.clone())
            .collect::<Vec<_>>(),
        [
            Binding::Actual { source_index: 0 },
            Binding::ReusedMain { source_index: 0 },
            Binding::NoAlternativeSelected
        ]
    );
    assert!(std::ptr::eq(
        result.projection("main").unwrap().unwrap(),
        result.projection("cutoff").unwrap().unwrap()
    ));
    assert!(result.projection("alternative").unwrap().is_none());
    assert!(result.projection("missing").is_err());
    assert_eq!(
        result
            .projection("main")
            .unwrap()
            .unwrap()
            .facts()
            .rows
            .len(),
        n
    );
    super::validation_dependency_graph::assert_graph(
        &result,
        &bound,
        current.retained_bytes() + bound.retained_bytes() + dependencies.retained_bytes(),
    );
    super::validation_sensitivity::assert_success(
        &manifest,
        &[super::validation_sensitivity::Original {
            source: &current,
            dependencies: &bound,
            models,
        }],
        None,
        None,
        None,
        dependencies.retained_bytes()
            + result.retained_bytes()
            + collector.retained_bytes().unwrap(),
    );
    let bytes = serde_json::to_vec(&result).unwrap();
    let held = result.retained_bytes();
    assert_eq!(
        collector
            .finish(usize::MAX, &|| Ok(()))
            .err()
            .unwrap()
            .code(),
        "capacity_exceeded"
    );
    for stop in [
        0,
        calls.load(Ordering::SeqCst) / 2,
        calls.load(Ordering::SeqCst) - 1,
    ] {
        let at = AtomicUsize::new(0);
        assert_eq!(
            collector
                .finish(
                    held + current.retained_bytes() + bound.retained_bytes(),
                    &|| {
                        if at.fetch_add(1, Ordering::SeqCst) == stop {
                            Err(DomainError::new("cancelled", "synthetic", "cancelled").into())
                        } else {
                            Ok(())
                        }
                    }
                )
                .err()
                .unwrap()
                .code(),
            "cancelled"
        );
    }
    assert_eq!(
        bytes,
        serde_json::to_vec(
            &collector
                .finish(
                    held + current.retained_bytes() + bound.retained_bytes(),
                    &|| Ok(())
                )
                .unwrap()
        )
        .unwrap()
    );
    drop(result);
    drop(collector);

    // Retrospective declaration shape cannot prove an actual threshold neighborhood.
    for same_value in [true, false] {
        let mut bad = manifest.clone();
        let ValidationScenarioKind::Threshold {
            score_threshold, ..
        } = &mut bad.scenarios[1].evaluation
        else {
            panic!()
        };
        if same_value {
            *score_threshold = source.view().configuration.score_threshold.clone();
        } else {
            score_threshold.comparison = if score_threshold.comparison == ResearchComparison::Ge {
                ResearchComparison::Le
            } else {
                ResearchComparison::Ge
            };
        }
        bad.validate().unwrap();
        let bad_source = ValidationEvaluationSource::bind(
            &bad,
            "main",
            origin,
            models,
            &rules,
            source.retained_bytes() + current.retained_bytes() + bound.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let bad_dependencies = ValidationDependencySource::bind(
            &bad_source,
            original,
            dependencies.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let mut bad_collector = ValidationDependencyCollector::new(
            &bad,
            bad_source.retained_bytes() + bad_dependencies.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let p = project_validation_dependencies(
            &bad_dependencies,
            bad_collector.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(
            bad_collector
                .accept(
                    &bad_source,
                    p,
                    bad_dependencies.retained_bytes(),
                    &|| Ok(())
                )
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(bad_collector.accepted_sources(), 0);
    }
    assert_eq!(content_hash(original).unwrap(), before);
}
