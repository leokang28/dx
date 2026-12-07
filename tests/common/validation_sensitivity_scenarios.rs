//! Actual window, unchanged-rule alternative and mixed failure; reuse the old daily sources.
use super::validation_sensitivity::Original;
use dx::{
    application::{
        comparison_model_restoration::{RestoredComparisonModels, restore_comparison_models},
        comparison_queries::{
            ComparisonQueryRepository, ComparisonReadOrigin, ComparisonViewRequest,
        },
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        m1_worker::M1JobRepository,
        research_runs::{ResearchRegistration, ResearchRepository},
        validation_dependencies::ValidationDependencySource,
        validation_dependency_projection::project_validation_dependencies,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_manifest::{
            ValidationModelAlternative, ValidationScenario, ValidationScenarioKind,
        },
        validation_parent_plan::ValidationParentPlan,
        validation_planning_failure::{
            ValidationFailedChildKind, ValidationFailureQuery, ValidationPlanningFailureRepository,
        },
        validation_planning_inventory::{
            ValidationPlanningInventory, ValidationPlanningOutcome as Outcome,
        },
        validation_planning_source::ValidationPlanningSource,
        validation_product_catalog::ValidationProductCatalog,
        validation_release_source::ValidationReleaseSource,
        validation_rolling_audit::ValidationCompleteRollingAudit,
        validation_rolling_labels::project_validation_rolling_labels,
        validation_sensitivity::{
            ValidationSensitivityAssessment as A, ValidationSensitivityInput,
            ValidationSensitivityReason as Reason, prepare_validation_sensitivity,
        },
        validation_sensitivity_source::ValidationSensitivitySource,
        validation_sources::ValidationSourceSelection,
    },
    domain::validation_rules::ValidationRules,
    infrastructure::facts::PgStore,
};

pub(super) struct Source<'a> {
    pub origin: &'a ComparisonReadOrigin,
    pub research: &'a ResearchRegistration,
    pub models: &'a RestoredComparisonModels,
}

pub(super) async fn assert_scenarios(
    pool: &sqlx::PgPool,
    store: &PgStore,
    early: Source<'_>,
    late: Source<'_>,
    late_registration: &ComparisonRegistration,
    original_rolling: &ValidationCompleteRollingAudit,
) {
    let before_early =
        super::comparison_worker::facts(pool, early.origin.view().context.job_id).await;
    let before_late =
        super::comparison_worker::facts(pool, late.origin.view().context.job_id).await;
    let rules = ValidationRules::baseline();
    {
        // Reverse the pair: every fitting cutoff remains before the last main Test.
        let mut m = super::validation_evaluation::manifest(late.origin.view(), false);
        m.scenarios.push(ValidationScenario {
            scenario_id: "window".into(),
            fold_id: "fold".into(),
            evaluation: ValidationScenarioKind::TrainingWindow {
                main_scenario_id: "main".into(),
                partitions: early.research.request.partitions.clone(),
                source: Box::new(ValidationSourceSelection::RetrospectiveReview {
                    comparison: early.origin.view().context.clone(),
                }),
            },
        });
        m.validate().unwrap();
        let main = ValidationEvaluationSource::bind(
            &m,
            "main",
            late.origin,
            late.models,
            &rules,
            0,
            &|| Ok(()),
        )
        .unwrap();
        let window = ValidationEvaluationSource::bind(
            &m,
            "window",
            early.origin,
            early.models,
            &rules,
            main.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let main_dep = ValidationDependencySource::bind(
            &main,
            late.research,
            window.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let window_dep = ValidationDependencySource::bind(
            &window,
            early.research,
            main_dep.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let protocol = super::validation_planning_inventory::protocol(&m);
        let main_population = Box::pin(super::validation_matrix_population::collect(
            pool,
            &protocol,
            Original {
                source: &main,
                dependencies: &main_dep,
                models: late.models,
            },
            0,
        ))
        .await;
        let window_population = Box::pin(super::validation_matrix_population::collect(
            pool,
            &protocol,
            Original {
                source: &window,
                dependencies: &window_dep,
                models: early.models,
            },
            main_population.retained_bytes(),
        ))
        .await;
        super::validation_sensitivity::assert_success(
            &m,
            &[
                // Actual inputs may arrive in the opposite order to the fixed scenario directory.
                Original {
                    source: &window,
                    dependencies: &window_dep,
                    models: early.models,
                },
                Original {
                    source: &main,
                    dependencies: &main_dep,
                    models: late.models,
                },
            ],
            Some(&[&window_population.population, &main_population.population]),
            Some(&[
                &window_population.calibrations,
                &main_population.calibrations,
            ]),
            Some(original_rolling),
            0,
        );
    }
    {
        // A distinct actual comparison changes intent, never the registered algorithm.
        let mut request = late_registration.request().clone();
        request.intent_key = "synthetic-sensitivity-same-rules".into();
        let job = store.create_comparison_job(&request).await.unwrap();
        let (_sender, stop) = tokio::sync::watch::channel(false);
        super::run_m1_worker(store, &super::FrozenEvidenceOnly, stop, true, Some(job.id))
            .await
            .unwrap();
        assert_eq!(store.m1_job(job.id).await.unwrap().state, "succeeded");
        let reg = store.comparison_registration(job.id).await.unwrap();
        let models = restore_comparison_models(store, &reg, 0, &|| Ok(()))
            .await
            .unwrap();
        let view = store
            .comparison_view(&ComparisonViewRequest {
                job_id: job.id,
                read_as_of: chrono::DateTime::from_timestamp_micros(
                    chrono::Utc::now().timestamp_micros(),
                )
                .unwrap(),
                through_units: None,
            })
            .await
            .unwrap();
        let origin = store.comparison_fixed_origin(&view.context).await.unwrap();
        let mut m = super::validation_evaluation::manifest(late.origin.view(), false);
        m.scenarios.push(ValidationScenario {
            scenario_id: "version".into(),
            fold_id: "fold".into(),
            evaluation: ValidationScenarioKind::ModelVersion {
                main_scenario_id: "main".into(),
                alternative: ValidationModelAlternative::Selected {
                    source: Box::new(ValidationSourceSelection::RetrospectiveReview {
                        comparison: view.context.clone(),
                    }),
                },
            },
        });
        m.validate().unwrap();
        let main = ValidationEvaluationSource::bind(
            &m,
            "main",
            late.origin,
            late.models,
            &rules,
            0,
            &|| Ok(()),
        )
        .unwrap();
        let alternative = ValidationEvaluationSource::bind(
            &m,
            "version",
            &origin,
            &models,
            &rules,
            main.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let main_dep = ValidationDependencySource::bind(
            &main,
            late.research,
            alternative.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let other_dep = ValidationDependencySource::bind(
            &alternative,
            late.research,
            main_dep.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let protocol = super::validation_planning_inventory::protocol(&m);
        let main_population = Box::pin(super::validation_matrix_population::collect(
            pool,
            &protocol,
            Original {
                source: &main,
                dependencies: &main_dep,
                models: late.models,
            },
            0,
        ))
        .await;
        let other_population = Box::pin(super::validation_matrix_population::collect(
            pool,
            &protocol,
            Original {
                source: &alternative,
                dependencies: &other_dep,
                models: &models,
            },
            main_population.retained_bytes(),
        ))
        .await;
        super::validation_sensitivity::assert_success(
            &m,
            &[
                Original {
                    source: &main,
                    dependencies: &main_dep,
                    models: late.models,
                },
                Original {
                    source: &alternative,
                    dependencies: &other_dep,
                    models: &models,
                },
            ],
            Some(&[&main_population.population, &other_population.population]),
            Some(&[
                &main_population.calibrations,
                &other_population.calibrations,
            ]),
            Some(original_rolling),
            0,
        );
    }
    Box::pin(assert_mixed(pool, store, &late, original_rolling)).await;
    assert_eq!(
        before_early,
        super::comparison_worker::facts(pool, early.origin.view().context.job_id).await
    );
    assert_eq!(
        before_late,
        super::comparison_worker::facts(pool, late.origin.view().context.job_id).await
    );
}

async fn assert_mixed(
    pool: &sqlx::PgPool,
    store: &PgStore,
    original: &Source<'_>,
    wrong_rolling: &ValidationCompleteRollingAudit,
) {
    let mut request = original.research.request.clone();
    request.intent_key = "synthetic-sensitivity-cancelled-window".into();
    request.partitions.train.start -= chrono::Duration::days(1);
    let cancelled = store.create_research_job(&request).await.unwrap();
    store.cancel_m1(cancelled.id).await.unwrap();
    assert_eq!(store.m1_job(cancelled.id).await.unwrap().state, "cancelled");
    let mut manifest = super::validation_evaluation::manifest(original.origin.view(), true);
    let ValidationScenarioKind::Main { source } = &manifest.scenarios[0].evaluation else {
        panic!()
    };
    let ValidationSourceSelection::RegisteredRun { comparison, .. } = source.as_ref() else {
        panic!()
    };
    let mut comparison = comparison.clone();
    comparison.intent_key = "synthetic-sensitivity-unrun-comparison".into();
    manifest.scenarios.push(ValidationScenario {
        scenario_id: "failed-window".into(),
        fold_id: "fold".into(),
        evaluation: ValidationScenarioKind::TrainingWindow {
            main_scenario_id: "main".into(),
            partitions: request.partitions.clone(),
            source: Box::new(ValidationSourceSelection::RegisteredRun {
                research: Box::new(request),
                research_build_fingerprint: dx::BUILD_FINGERPRINT.into(),
                comparison,
                comparison_build_fingerprint: dx::BUILD_FINGERPRINT.into(),
            }),
        },
    });
    manifest.validate().unwrap();
    let failure = store
        .validation_planning_failure(
            ValidationFailureQuery {
                manifest: &manifest,
                scenario_id: "failed-window",
                kind: ValidationFailedChildKind::Research,
                job_id: cancelled.id,
                reserved_bytes: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let before = serde_json::to_vec(&failure).unwrap();
    let source = ValidationEvaluationSource::bind(
        &manifest,
        "main",
        original.origin,
        original.models,
        &ValidationRules::baseline(),
        failure.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let dependencies = ValidationDependencySource::bind(
        &source,
        original.research,
        failure.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let held = source.retained_bytes() + dependencies.retained_bytes() + failure.retained_bytes();
    let projection =
        project_validation_dependencies(&dependencies, failure.retained_bytes(), &|| Ok(()))
            .unwrap();
    let planning = ValidationPlanningSource::capture(
        &manifest,
        &source,
        0,
        held + projection.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let labels = project_validation_rolling_labels(
        &dependencies,
        &projection,
        planning.reference_visits(),
        held + planning.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let proof = ValidationSensitivitySource::capture(
        &source,
        &planning,
        &labels,
        labels.reference_visits(),
        held + projection.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let release = ValidationReleaseSource::capture(
        &source,
        &proof,
        proof.reference_visits(),
        held + projection.retained_bytes() + planning.retained_bytes() + labels.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let request = super::validation_planning_inventory::protocol(&manifest);
    let parent = ValidationParentPlan::new(
        &request,
        dx::BUILD_FINGERPRINT,
        release.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let outcomes = [Outcome::Failed(&failure), Outcome::Published(&planning)]; // Physical input order may differ.
    let inventory = ValidationPlanningInventory::new(
        &request,
        &parent,
        &outcomes,
        parent.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let catalog = ValidationProductCatalog::new(
        &request,
        &inventory,
        inventory.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let inputs = [ValidationSensitivityInput {
        source: &proof,
        models: original.models,
    }];
    let result = super::validation_sensitivity::exercise(
        &catalog,
        &inputs,
        None,
        held + projection.retained_bytes() + labels.retained_bytes() + release.retained_bytes(),
    );
    let sources = super::validation_release_sources::assert_sources(
        &catalog,
        &result,
        &[&release],
        held + projection.retained_bytes() + labels.retained_bytes(),
    );
    let population = Box::pin(super::validation_matrix_population::collect(
        pool,
        &request,
        Original {
            source: &source,
            dependencies: &dependencies,
            models: original.models,
        },
        held + sources.retained_bytes(),
    ))
    .await;
    let strata = dx::application::validation_strata_inventory::prepare_validation_strata_inventory(
        &catalog,
        &[&population.population],
        None,
        sources
            .reference_visits()
            .max(population.population.reference_visits()),
        held + sources.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let matrix = super::validation_release_matrix::assert_matrix(&catalog, &sources, &strata, held);
    let maps = super::validation_release_calibrations::maps(
        &source,
        &population.calibrations,
        held + matrix.retained_bytes(),
    );
    super::validation_release_calibrations::assert_inventory(
        &catalog,
        &matrix,
        &maps.iter().collect::<Vec<_>>(),
        held,
    );
    assert_eq!(result.failed_source_indices(), [1]);
    assert_eq!(result.scenarios()[0].assessment, A::OriginalSource);
    assert_eq!(result.scenarios()[1].assessment, A::FailedOriginalSources);
    assert!(
        result.scenarios()[1]
            .reasons
            .contains(&Reason::OriginalSourceFailed)
    );
    assert!(
        result
            .scenarios()
            .iter()
            .all(|s| s.reasons.contains(&Reason::CompleteRollingAuditUnavailable))
    );
    assert!(result.sources()[0].models.is_some());
    assert!(result.sources()[1].models.is_none());
    assert!(result.rolling_audit().is_none());
    assert_eq!(
        prepare_validation_sensitivity(
            &catalog,
            &inputs,
            Some(wrong_rolling),
            result
                .reference_visits()
                .max(wrong_rolling.reference_visits()),
            held + result.retained_bytes(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    assert_eq!(before, serde_json::to_vec(&failure).unwrap());
}
