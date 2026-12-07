//! Reuse actual publications once; all failure-boundary checks borrow those same originals.
use dx::{
    application::{
        comparison_linear_preparation::ComparisonCandidateResult,
        comparison_model::ComparisonModelInput,
        comparison_model_restoration::RestoredComparisonModels,
        error::{AppError, Result},
        validation_dependencies::ValidationDependencySource,
        validation_dependency_graph::prepare_validation_dependency_graph,
        validation_dependency_inventory::ValidationDependencyCollector,
        validation_dependency_projection::project_validation_dependencies,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_manifest::{ValidationManifest, ValidationScenarioKind},
        validation_parent_plan::ValidationParentPlan,
        validation_planning_inventory::{
            ValidationPlanningInventory, ValidationPlanningOutcome as Outcome,
        },
        validation_planning_source::ValidationPlanningSource,
        validation_product_catalog::ValidationProductCatalog,
        validation_release_source::ValidationReleaseSource,
        validation_rolling_audit::{ValidationCompleteRollingAudit, ValidationRollingCollector},
        validation_rolling_labels::project_validation_rolling_labels,
        validation_sensitivity::{
            ValidationSensitivityAssessment as A, ValidationSensitivityInput as Input,
            ValidationSensitivityInventory, ValidationSensitivityModel,
            ValidationSensitivityReason as Reason, ValidationSensitivityTraining,
            prepare_validation_sensitivity,
        },
        validation_sensitivity_source::ValidationSensitivitySource,
    },
    domain::{
        policy::content_hash, research_capabilities::ResearchBaseline,
        validation_rules::ValidationRules,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, Copy)]
pub(super) struct Original<'a> {
    pub source: &'a ValidationEvaluationSource<'a>,
    pub dependencies: &'a ValidationDependencySource<'a>,
    pub models: &'a RestoredComparisonModels,
}

pub(super) fn assert_success(
    manifest: &ValidationManifest,
    originals: &[Original<'_>],
    populations: Option<
        &[&dx::application::validation_strata_population::ValidationStrataPopulation],
    >,
    calibrations: Option<
        &[&[dx::application::validation_calibration::ValidationCalibrationPopulation]],
    >,
    wrong_rolling: Option<&ValidationCompleteRollingAudit>,
    reserved: usize,
) -> ValidationCompleteRollingAudit {
    let before: Vec<_> = originals
        .iter()
        .map(|i| content_hash(&(i.source.view(), i.dependencies, i.models)).unwrap())
        .collect();
    let held = reserved
        + populations.map_or(0, |p| p.iter().map(|p| p.retained_bytes()).sum::<usize>())
        + originals
            .iter()
            .map(|i| i.source.retained_bytes() + i.dependencies.retained_bytes())
            .sum::<usize>();
    let mut collector = ValidationDependencyCollector::new(manifest, held, &|| Ok(())).unwrap();
    for original in originals {
        let projection = project_validation_dependencies(
            original.dependencies,
            held + collector.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
        collector
            .accept(original.source, projection, held, &|| Ok(()))
            .unwrap();
    }
    let dependencies = collector.finish(held, &|| Ok(())).unwrap();
    let graph = prepare_validation_dependency_graph(&dependencies, held, &|| Ok(())).unwrap();
    let mut rolling_collector = ValidationRollingCollector::new(&graph, held, &|| Ok(())).unwrap();
    let mut visits = rolling_collector.reference_visits();
    let mut retained = held + rolling_collector.retained_bytes().unwrap();
    let mut planning = Vec::new();
    let mut proofs = Vec::new();
    let mut releases = Vec::new();
    for original in originals {
        let plan =
            ValidationPlanningSource::capture(manifest, original.source, visits, retained, &|| {
                Ok(())
            })
            .unwrap();
        let projection = dependencies
            .projection(original.source.scenario_id())
            .unwrap()
            .unwrap();
        let labels = project_validation_rolling_labels(
            original.dependencies,
            projection,
            plan.reference_visits(),
            retained + plan.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let proof = ValidationSensitivitySource::capture(
            original.source,
            &plan,
            &labels,
            labels.reference_visits(),
            retained,
            &|| Ok(()),
        )
        .unwrap();
        let release = ValidationReleaseSource::capture(
            original.source,
            &proof,
            proof.reference_visits(),
            retained + plan.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        visits = release.reference_visits();
        retained += plan.retained_bytes() + proof.retained_bytes() + release.retained_bytes();
        rolling_collector
            .accept(labels, retained, &|| Ok(()))
            .unwrap();
        visits = visits.max(rolling_collector.reference_visits());
        planning.push(plan);
        proofs.push(proof);
        releases.push(release);
    }
    let rolling = rolling_collector
        .finish(visits, retained, &|| Ok(()))
        .unwrap();
    let request = super::validation_planning_inventory::protocol(manifest);
    let parent = ValidationParentPlan::new(
        &request,
        dx::BUILD_FINGERPRINT,
        rolling.reference_visits(),
        retained + rolling.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let outcomes: Vec<_> = planning.iter().map(Outcome::Published).collect();
    let inventory = ValidationPlanningInventory::new(
        &request,
        &parent,
        &outcomes,
        parent.reference_visits(),
        retained + rolling.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let catalog = ValidationProductCatalog::new(
        &request,
        &inventory,
        inventory.reference_visits(),
        retained + rolling.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let inputs: Vec<_> = proofs
        .iter()
        .zip(originals)
        .map(|(source, original)| Input {
            source,
            models: original.models,
        })
        .collect();
    let result = exercise(
        &catalog,
        &inputs,
        Some(&rolling),
        held + graph.retained_bytes() + releases.iter().map(|r| r.retained_bytes()).sum::<usize>(),
    );
    let release_sources = super::validation_release_sources::assert_sources(
        &catalog,
        &result,
        &releases.iter().collect::<Vec<_>>(),
        held + graph.retained_bytes(),
    );
    if let Some(populations) = populations {
        let strata =
            dx::application::validation_strata_inventory::prepare_validation_strata_inventory(
                &catalog,
                populations,
                Some(&graph),
                release_sources.reference_visits().max(
                    populations
                        .iter()
                        .map(|p| p.reference_visits())
                        .max()
                        .unwrap_or(0),
                ),
                held + release_sources.retained_bytes(),
                &|| Ok(()),
            )
            .unwrap();
        let matrix = super::validation_release_matrix::assert_matrix(
            &catalog,
            &release_sources,
            &strata,
            held,
        );
        if let Some(calibrations) = calibrations {
            assert_eq!(calibrations.len(), originals.len());
            let mut maps = Vec::new();
            for (original, calibrations) in originals.iter().zip(calibrations) {
                maps.extend(super::validation_release_calibrations::maps(
                    original.source,
                    calibrations,
                    held + matrix.retained_bytes(),
                ));
            }
            super::validation_release_calibrations::assert_inventory(
                &catalog,
                &matrix,
                &maps.iter().collect::<Vec<_>>(),
                held,
            );
        }
    }
    assert_eq!(result.scenarios().len(), manifest.scenarios.len());
    for (declared, actual) in manifest.scenarios.iter().zip(result.scenarios()) {
        assert_eq!(actual.scenario_id, declared.scenario_id);
        assert_eq!(actual.fold_id, declared.fold_id);
        match &declared.evaluation {
            ValidationScenarioKind::Main { .. } => assert_eq!(actual.assessment, A::OriginalSource),
            ValidationScenarioKind::Threshold {
                score_threshold, ..
            } => {
                assert_eq!(actual.assessment, A::ThresholdReusesOriginal);
                assert_eq!(actual.source_index, actual.main_source_index);
                assert_eq!(actual.parameter_changes.len(), 1);
                assert_eq!(
                    actual.parameter_changes[0].field,
                    "comparison.score_threshold"
                );
                assert_eq!(
                    actual.parameter_changes[0].alternative.as_ref().unwrap(),
                    &serde_json::to_value(score_threshold).unwrap()
                );
            }
            ValidationScenarioKind::TrainingWindow { partitions, .. } => {
                assert_eq!(actual.assessment, A::TrainingWindowChanged);
                assert_ne!(actual.source_index, actual.main_source_index);
                let change = actual
                    .parameter_changes
                    .iter()
                    .find(|c| c.field == "research.partitions")
                    .unwrap();
                assert_eq!(
                    change.alternative.as_ref().unwrap(),
                    &serde_json::to_value(partitions).unwrap()
                );
                assert_ne!(change.main, change.alternative);
            }
            ValidationScenarioKind::ModelVersion { alternative, .. } => {
                use dx::application::validation_manifest::ValidationModelAlternative;
                match alternative {
                    ValidationModelAlternative::NoAlternativeSelected {} => {
                        assert_eq!(actual.assessment, A::NoAlternativeSelected);
                        assert!(actual.source_index.is_none());
                        assert!(actual.reasons.contains(&Reason::NoAlternativeSelected));
                    }
                    ValidationModelAlternative::Selected { .. } => {
                        assert_eq!(actual.assessment, A::ModelVersionSensitivityUnavailable);
                        assert!(actual.reasons.contains(&Reason::SameRegisteredModelRules));
                        assert!(
                            actual
                                .parameter_changes
                                .iter()
                                .any(|c| c.field == "comparison.intent_key")
                        );
                        assert!(
                            !actual
                                .parameter_changes
                                .iter()
                                .any(|c| c.field == "comparison.rules"
                                    || c.field == "research.rules")
                        );
                    }
                }
                assert!(
                    actual
                        .reasons
                        .contains(&Reason::ModelVersionSensitivityUnavailable)
                );
            }
        }
    }
    if let Some(wrong) = wrong_rolling {
        assert_eq!(
            prepare_validation_sensitivity(
                &catalog,
                &inputs,
                Some(wrong),
                result.reference_visits().max(wrong.reference_visits()),
                held + graph.retained_bytes() + rolling.retained_bytes() + result.retained_bytes(),
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "context_conflict"
        );
    }
    for (i, original) in originals.iter().enumerate() {
        assert_eq!(
            before[i],
            content_hash(&(
                original.source.view(),
                original.dependencies,
                original.models
            ))
            .unwrap()
        );
    }
    drop(result);
    rolling
}

pub(super) fn exercise<'a>(
    catalog: &ValidationProductCatalog<'_, 'a>,
    inputs: &[Input<'a>],
    rolling: Option<&'a ValidationCompleteRollingAudit>,
    reserved: usize,
) -> ValidationSensitivityInventory<'a> {
    let before = content_hash(&(
        catalog,
        rolling,
        inputs.iter().map(|i| i.source).collect::<Vec<_>>(),
    ))
    .unwrap();
    let visits = inputs
        .iter()
        .map(|i| i.source.reference_visits())
        .chain(rolling.map(|r| r.reference_visits()))
        .chain([catalog.reference_visits()])
        .max()
        .unwrap();
    let make = |prefix, held, check: &(dyn Fn() -> Result<()> + Sync)| {
        prepare_validation_sensitivity(catalog, inputs, rolling, prefix, held, check)
    };
    let calls = AtomicUsize::new(0);
    let result = make(visits, reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let checks = calls.load(Ordering::SeqCst);
    assert_eq!(result.catalog_hash(), catalog.content_hash());
    assert_eq!(
        result.failed_source_indices(),
        catalog.failed_dependency_sources()
    );
    assert_eq!(result.sources().len(), catalog.inventory().sources().len());
    for (i, actual) in result.sources().iter().enumerate() {
        assert_eq!(actual.source_index, i);
        assert_eq!(
            serde_json::to_value(actual.outcome).unwrap(),
            serde_json::to_value(catalog.inventory().sources()[i]).unwrap()
        );
        match actual.outcome {
            Outcome::Failed(_) => {
                assert!(actual.parameters.is_none());
                assert!(actual.models.is_none());
            }
            Outcome::Published(plan) => {
                let input = inputs
                    .iter()
                    .find(|i| i.source.evidence().scenario_id == plan.scenario_id())
                    .unwrap();
                assert!(std::ptr::eq(actual.parameters.unwrap(), input.source));
                let models = actual.models.as_ref().unwrap();
                assert_eq!(
                    models.keys().copied().collect::<Vec<_>>(),
                    ResearchBaseline::ALL
                );
                for (baseline, restored) in input.models.models() {
                    match (&models[baseline], restored.model()) {
                        (
                            ValidationSensitivityModel::B0 {
                                training_samples,
                                training_state,
                                historical,
                                ..
                            },
                            ComparisonModelInput::B0 { prepared },
                        ) => {
                            assert_eq!(*training_samples, prepared.model().training_samples());
                            assert_eq!(*training_state, prepared.model().training_state());
                            assert!(std::ptr::eq(*historical, prepared.model().historical()));
                        }
                        (
                            ValidationSensitivityModel::Linear {
                                batches,
                                tuning,
                                training,
                                ..
                            },
                            ComparisonModelInput::Linear {
                                candidates,
                                tuning: original,
                            },
                        ) => {
                            assert!(std::ptr::eq(*tuning, original.result()));
                            match (training, candidates.result()) {
                                (
                                    ValidationSensitivityTraining::Calculated {
                                        candidate_hash,
                                        parameter_hash,
                                        capability,
                                        eligibility,
                                        candidates: fits,
                                    },
                                    ComparisonCandidateResult::Calculated {
                                        candidates: original,
                                        ..
                                    },
                                ) => {
                                    assert_eq!(*candidate_hash, original.content_hash());
                                    assert_eq!(*parameter_hash, original.parameter_hash());
                                    assert!(std::ptr::eq(
                                        *capability,
                                        original.original_capability()
                                    ));
                                    assert!(std::ptr::eq(*eligibility, original.training()));
                                    assert_eq!(fits.len(), original.candidates().len());
                                    for (fit, original) in fits.iter().zip(original.candidates()) {
                                        assert_eq!(fit.penalty, original.penalty);
                                        assert_eq!(fit.status, original.status);
                                        assert_eq!(fit.error, original.error.as_ref());
                                    }
                                }
                                (
                                    ValidationSensitivityTraining::NumericalFailure { failure },
                                    ComparisonCandidateResult::NumericalFailure {
                                        failure: original,
                                    },
                                ) => {
                                    assert!(std::ptr::eq(*failure, original));
                                }
                                _ => panic!("original training state changed"),
                            }
                            assert_eq!(batches.iter().len(), candidates.batches().len());
                            for (projected, original) in batches.iter().zip(candidates.batches()) {
                                assert_eq!(projected.samples, original.samples);
                                assert!(std::ptr::eq(projected.state, &original.model));
                            }
                        }
                        _ => panic!("original model kind changed"),
                    }
                }
            }
        }
    }
    let encoded = serde_json::to_vec(&result).unwrap();
    assert!(
        !String::from_utf8(encoded.clone())
            .unwrap()
            .contains("owner_token")
    );
    let held = reserved + result.retained_bytes();
    let later = make(result.reference_visits(), held, &|| Ok(())).unwrap();
    assert_eq!(encoded, serde_json::to_vec(&later).unwrap());
    drop(later);
    for stop in [0, checks / 2, checks - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            make(
                visits,
                held,
                &|| if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            )
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    assert_eq!(
        make(visits - 1, held, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
    assert_eq!(
        make(visits, usize::MAX, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    let maximum = ValidationRules::baseline().maximum_visits;
    let used = result.reference_visits() - visits;
    assert_eq!(
        make(maximum - used, held, &|| Ok(()))
            .unwrap()
            .reference_visits(),
        maximum
    );
    assert_eq!(
        make(maximum - used + 1, held, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let (mut low, mut high) = (held, ValidationRules::baseline().maximum_frozen_bytes);
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        match make(visits, mid, &|| Ok(())) {
            Ok(v) => {
                assert_eq!(v.content_hash(), result.content_hash());
                low = mid;
            }
            Err(e) => {
                assert_eq!(e.code(), "capacity_exceeded");
                high = mid;
            }
        }
    }
    assert!(make(visits, low, &|| Ok(())).is_ok());
    assert_eq!(
        make(visits, high, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    if !inputs.is_empty() {
        for supplied in [vec![], vec![inputs[0], inputs[0]]] {
            assert_eq!(
                prepare_validation_sensitivity(
                    catalog,
                    &supplied,
                    rolling,
                    result.reference_visits(),
                    held,
                    &|| Ok(())
                )
                .unwrap_err()
                .code(),
                "context_conflict"
            );
        }
        assert_eq!(
            prepare_validation_sensitivity(
                catalog,
                inputs,
                None,
                result.reference_visits(),
                held,
                &|| Ok(())
            )
            .is_err(),
            rolling.is_some()
        );
        if inputs.len() > 1 {
            let mut bad = inputs.to_vec();
            bad[0].models = bad[1].models;
            assert_eq!(
                prepare_validation_sensitivity(
                    catalog,
                    &bad,
                    rolling,
                    result.reference_visits(),
                    held,
                    &|| Ok(())
                )
                .unwrap_err()
                .code(),
                "context_conflict"
            );
        }
    }
    assert_eq!(
        before,
        content_hash(&(
            catalog,
            rolling,
            inputs.iter().map(|i| i.source).collect::<Vec<_>>()
        ))
        .unwrap()
    );
    result
}

pub(super) fn assert_failed(catalog: &ValidationProductCatalog<'_, '_>) {
    let result = exercise(catalog, &[], None, 0);
    let sources = super::validation_release_sources::assert_sources(catalog, &result, &[], 0);
    let strata = dx::application::validation_strata_inventory::prepare_validation_strata_inventory(
        catalog,
        &[],
        None,
        sources.reference_visits(),
        sources.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let matrix = super::validation_release_matrix::assert_matrix(catalog, &sources, &strata, 0);
    super::validation_release_calibrations::assert_inventory(catalog, &matrix, &[], 0);
    assert!(result.rolling_audit().is_none());
    for s in result.scenarios() {
        assert_eq!(s.assessment, A::FailedOriginalSources);
        assert!(s.reasons.contains(&Reason::OriginalSourceFailed));
        assert!(s.reasons.contains(&Reason::CompleteRollingAuditUnavailable));
        assert!(s.parameter_changes.is_empty());
    }
}
