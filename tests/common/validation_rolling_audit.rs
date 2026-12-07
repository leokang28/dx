//! Reuse the existing complete, empty and Test publications. No new SQLx fixture.
use dx::{
    application::{
        error::AppError, validation_dependencies::ValidationDependencySource,
        validation_dependency_graph::ValidationCompleteDependencyGraph,
        validation_rolling_audit::ValidationRollingCollector,
        validation_rolling_labels::project_validation_rolling_labels,
    },
    domain::{policy::content_hash, validation_rules::ValidationRules},
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_single_source(
    graph: &ValidationCompleteDependencyGraph<'_, '_>,
    source: &ValidationDependencySource<'_>,
    reserved: usize,
) {
    let before = content_hash(&(graph, source)).unwrap();
    let projection = graph.inventory().projection("main").unwrap().unwrap();
    let mut collector = ValidationRollingCollector::new(graph, reserved, &|| Ok(())).unwrap();
    let make = |visits, extra| {
        project_validation_rolling_labels(source, projection, visits, reserved + extra, &|| Ok(()))
            .unwrap()
    };
    let prefix = collector.reference_visits();
    assert!(collector.finish(prefix, reserved, &|| Ok(())).is_err());
    let stale = make(0, collector.retained_bytes().unwrap());
    assert_eq!(
        collector
            .accept(stale, reserved, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(collector.accepted_sources(), 0);
    assert_eq!(collector.reference_visits(), prefix);
    let candidate = make(prefix, collector.retained_bytes().unwrap());
    assert_eq!(
        collector
            .accept(candidate, usize::MAX, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(collector.reference_visits(), prefix);
    let calls = AtomicUsize::new(0);
    collector
        .accept(
            make(prefix, collector.retained_bytes().unwrap()),
            reserved,
            &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap();
    let accept_calls = calls.load(Ordering::SeqCst);
    let held = reserved + collector.retained_bytes().unwrap();
    for stop in [0, accept_calls / 2, accept_calls - 1] {
        let mut other = ValidationRollingCollector::new(graph, held, &|| Ok(())).unwrap();
        let visits = other.reference_visits();
        let candidate = make(
            visits,
            collector.retained_bytes().unwrap() + other.retained_bytes().unwrap(),
        );
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            other
                .accept(candidate, held, &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code(),
            "work_timeout"
        );
        assert_eq!(other.accepted_sources(), 0);
        assert_eq!(other.reference_visits(), visits);
    }
    let accepted = collector.reference_visits();
    assert!(
        collector
            .accept(
                make(accepted, collector.retained_bytes().unwrap()),
                reserved,
                &|| Ok(())
            )
            .is_err()
    );
    assert_eq!(collector.accepted_sources(), 1);
    assert_eq!(collector.reference_visits(), accepted);
    calls.store(0, Ordering::SeqCst);
    let result = collector
        .finish(accepted, reserved, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let finish_calls = calls.load(Ordering::SeqCst);
    assert_eq!(result.graph_hash(), graph.content_hash());
    assert_eq!(result.inventory_hash(), graph.inventory().content_hash());
    assert_eq!(result.sources().len(), 1);
    assert_eq!(result.sources()[0].source_hash, source.source_hash());
    assert_eq!(
        result.sources()[0].projection_hash,
        projection.content_hash()
    );
    assert!(result.sources()[0].final_holdout);
    assert_eq!(
        result.facts().sources[0].registered_rows,
        projection.facts().rows.len()
    );
    assert_eq!(
        result
            .facts()
            .observations
            .iter()
            .map(|g| g.members.len())
            .sum::<usize>(),
        projection.facts().rows.len()
    );
    assert_eq!(result.main_test(), &graph.scopes().main_test);
    assert_eq!(result.final_test(), &graph.scopes().source_test[0]);
    assert!(std::ptr::eq(
        result.scenario_source("main").unwrap().unwrap(),
        result.scenario_source("cutoff").unwrap().unwrap()
    ));
    assert!(result.scenario_source("alternative").unwrap().is_none());
    assert!(result.scenario_source("missing").is_err());
    let again = collector
        .finish(
            result.reference_visits(),
            reserved + result.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    drop(again);
    for stop in [0, finish_calls / 2, finish_calls - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            collector
                .finish(accepted, reserved + result.retained_bytes(), &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code(),
            "work_timeout"
        );
    }
    assert!(
        collector
            .finish(accepted - 1, reserved, &|| Ok(()))
            .is_err()
    );
    assert_eq!(
        collector
            .finish(accepted, usize::MAX, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        collector
            .finish(
                ValidationRules::baseline().maximum_visits,
                reserved,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(collector.reference_visits(), accepted);
    assert_eq!(before, content_hash(&(graph, source)).unwrap());
}

pub(super) async fn assert_rolling_pair(
    pool: &sqlx::PgPool,
    store: &dx::infrastructure::facts::PgStore,
    early_registration: &dx::application::comparison_runs::ComparisonRegistration,
    early_view: &dx::application::comparison_queries::ComparisonView,
    early_models: &dx::application::comparison_model_restoration::RestoredComparisonModels,
) {
    use dx::application::{
        comparison_model_restoration::restore_comparison_models,
        comparison_queries::{ComparisonQueryRepository, ComparisonViewRequest},
        comparison_runs::ComparisonRepository,
        m1_worker::M1JobRepository,
        research_runs::ResearchRepository,
        validation_dependency_graph::prepare_validation_dependency_graph,
        validation_dependency_inventory::ValidationDependencyCollector,
        validation_dependency_projection::project_validation_dependencies,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_manifest::{
            ValidationModelAlternative, ValidationScenario, ValidationScenarioKind,
        },
        validation_sources::ValidationSourceSelection,
    };
    use dx::domain::{research_partitions::ResearchStage, validation_scope::ValidationFold};
    let early_original = store
        .research_registration(early_view.original.context.job_id)
        .await
        .unwrap();
    let old_original = serde_json::to_vec(&early_original).unwrap();
    let old_comparison = serde_json::to_vec(early_registration).unwrap();
    let old_facts = super::comparison_worker::facts(pool, early_registration.job_id()).await;
    let mut request = early_original.request.clone();
    request.intent_key = "synthetic-rolling-late-training".into();
    // Reuse the same actual daily input. Early Test becomes late Train; no original changes.
    for p in [
        &mut request.partitions.train,
        &mut request.partitions.tune,
        &mut request.partitions.calibration,
        &mut request.partitions.test,
    ] {
        p.start += chrono::Duration::days(30);
        p.end += chrono::Duration::days(30);
        p.label_read_as_of += chrono::Duration::days(30);
    }
    let research = store.create_research_job(&request).await.unwrap();
    let full = super::comparison_samples::finish(store, research.id).await;
    let n = full.counts.registered;
    assert!(n > 0);
    assert_eq!(full.counts.stages[&ResearchStage::Train].registered, n);
    assert_eq!(
        early_view.original.counts.stages[&ResearchStage::Test].registered,
        n
    );
    let mut comparison = super::comparison_samples::request(&full);
    comparison.intent_key = "synthetic-rolling-late-comparison".into();
    comparison.retry.lease_seconds = 300;
    let job = store.create_comparison_job(&comparison).await.unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    super::run_m1_worker(store, &super::FrozenEvidenceOnly, stop, true, Some(job.id))
        .await
        .unwrap();
    assert_eq!(store.m1_job(job.id).await.unwrap().state, "succeeded");
    let late_reg = store.comparison_registration(job.id).await.unwrap();
    let late_models = restore_comparison_models(store, &late_reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let late_view = store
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
    assert!(!late_view.partial);
    let late_original = store.research_registration(research.id).await.unwrap();
    let early_origin = store
        .comparison_fixed_origin(&early_view.context)
        .await
        .unwrap();
    let late_origin = store
        .comparison_fixed_origin(&late_view.context)
        .await
        .unwrap();
    let mut manifest = super::validation_evaluation::manifest(early_view, false);
    manifest.folds[0].fold_id = "early".into();
    manifest.scenarios[0].fold_id = "early".into();
    manifest.scenarios[0].scenario_id = "early-main".into();
    manifest.folds.push(ValidationFold {
        fold_id: "late".into(),
        partitions: late_original.request.partitions.clone(),
    });
    manifest.final_holdout_fold_id = "late".into();
    let mut threshold = early_view.configuration.score_threshold.clone();
    threshold.threshold = if threshold.value().unwrap().is_zero() {
        "1"
    } else {
        "0"
    }
    .into();
    manifest.scenarios.extend([
        ValidationScenario {
            scenario_id: "early-cutoff".into(),
            fold_id: "early".into(),
            evaluation: ValidationScenarioKind::Threshold {
                main_scenario_id: "early-main".into(),
                score_threshold: threshold,
            },
        },
        ValidationScenario {
            scenario_id: "early-alternative".into(),
            fold_id: "early".into(),
            evaluation: ValidationScenarioKind::ModelVersion {
                main_scenario_id: "early-main".into(),
                alternative: ValidationModelAlternative::NoAlternativeSelected {},
            },
        },
        ValidationScenario {
            scenario_id: "late-main".into(),
            fold_id: "late".into(),
            evaluation: ValidationScenarioKind::Main {
                source: Box::new(ValidationSourceSelection::RetrospectiveReview {
                    comparison: late_view.context.clone(),
                }),
            },
        },
    ]);
    manifest.validate().unwrap();
    let rules = ValidationRules::baseline();
    let early = ValidationEvaluationSource::bind(
        &manifest,
        "early-main",
        &early_origin,
        early_models,
        &rules,
        0,
        &|| Ok(()),
    )
    .unwrap();
    let late = ValidationEvaluationSource::bind(
        &manifest,
        "late-main",
        &late_origin,
        &late_models,
        &rules,
        early.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let early_dep = ValidationDependencySource::bind(
        &early,
        &early_original,
        late.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let late_dep = ValidationDependencySource::bind(
        &late,
        &late_original,
        early_dep.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let reserved = early.retained_bytes()
        + late.retained_bytes()
        + early_dep.retained_bytes()
        + late_dep.retained_bytes();
    let mut inputs = ValidationDependencyCollector::new(&manifest, reserved, &|| Ok(())).unwrap();
    for (source, dep) in [(&early, &early_dep), (&late, &late_dep)] {
        let p = project_validation_dependencies(
            dep,
            reserved + inputs.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
        inputs.accept(source, p, reserved, &|| Ok(())).unwrap();
    }
    let inventory = inputs.finish(reserved, &|| Ok(())).unwrap();
    let graph = prepare_validation_dependency_graph(&inventory, reserved, &|| Ok(())).unwrap();
    let mut collector = ValidationRollingCollector::new(&graph, reserved, &|| Ok(())).unwrap();
    for (id, dep) in [("early-main", &early_dep), ("late-main", &late_dep)] {
        assert!(
            collector
                .finish(collector.reference_visits(), reserved, &|| Ok(()))
                .is_err()
        );
        let labels = project_validation_rolling_labels(
            dep,
            inventory.projection(id).unwrap().unwrap(),
            collector.reference_visits(),
            reserved + collector.retained_bytes().unwrap(),
            &|| Ok(()),
        )
        .unwrap();
        collector.accept(labels, reserved, &|| Ok(())).unwrap();
    }
    let result = collector
        .finish(collector.reference_visits(), reserved, &|| Ok(()))
        .unwrap();
    assert_eq!(result.sources().len(), 2);
    assert_eq!(result.scenarios().len(), 4);
    assert_eq!(result.main_test().physical_rows, n);
    assert_eq!(result.final_test().physical_rows, 0);
    assert!(std::ptr::eq(
        result.scenario_source("early-main").unwrap().unwrap(),
        result.scenario_source("early-cutoff").unwrap().unwrap()
    ));
    assert!(
        result
            .scenario_source("early-alternative")
            .unwrap()
            .is_none()
    );
    let early_index = result
        .sources()
        .iter()
        .position(|s| s.scenario_id == "early-main")
        .unwrap();
    let late_index = result
        .sources()
        .iter()
        .position(|s| s.scenario_id == "late-main")
        .unwrap();
    assert!(result.sources()[late_index].final_holdout);
    assert_eq!(result.facts().sources[early_index].registered_rows, n);
    let counts = &result.facts().sources[late_index];
    assert_eq!(counts.registered_rows, n);
    assert_eq!(counts.reused_train_rows, n);
    assert_eq!(
        counts.eligible_reused_train_rows
            + counts.unknown_reused_train_rows
            + counts.excluded_reused_train_rows,
        n
    );
    let fits: Vec<_> = result
        .facts()
        .observations
        .iter()
        .flat_map(|g| &g.fitting)
        .collect();
    assert_eq!(fits.len(), n);
    assert_eq!(
        result
            .facts()
            .observations
            .iter()
            .map(|g| g.members.len())
            .sum::<usize>(),
        2 * n
    );
    for f in fits {
        assert_eq!(f.row.source_index, late_index);
        assert_eq!(f.stage, ResearchStage::Train);
        assert!(f.earlier_test_rows > 0);
        assert_eq!(f.earlier_test_rows, f.earlier_main_test_rows);
        assert_eq!(f.earlier_test_source_mask, 1 << early_index);
        let sample = &late_original.prepared.preparation.samples[f.row.ordinal];
        let original = late_original.prepared.source.outcomes.labels[sample.outcome]
            .label
            .as_ref()
            .unwrap();
        assert_eq!(f.label_known, original.value.is_some());
        assert_eq!(f.original_research_eligible, original.research_eligible);
        assert!(
            !f.time_and_isolation_eligible
                || (original.temporal_eligible && original.value.is_some())
        );
        assert!(!f.final_holdout_overlap);
    }
    Box::pin(super::validation_sensitivity_scenarios::assert_scenarios(
        pool,
        store,
        super::validation_sensitivity_scenarios::Source {
            origin: &early_origin,
            research: &early_original,
            models: early_models,
        },
        super::validation_sensitivity_scenarios::Source {
            origin: &late_origin,
            research: &late_original,
            models: &late_models,
        },
        &late_reg,
        &result,
    ))
    .await;
    assert_eq!(
        old_original,
        serde_json::to_vec(
            &store
                .research_registration(early_view.original.context.job_id)
                .await
                .unwrap()
        )
        .unwrap()
    );
    assert_eq!(
        old_comparison,
        serde_json::to_vec(
            &store
                .comparison_registration(early_registration.job_id())
                .await
                .unwrap()
        )
        .unwrap()
    );
    assert_eq!(
        old_facts,
        super::comparison_worker::facts(pool, early_registration.job_id()).await
    );
}
