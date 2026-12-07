//! Actual successful/empty source binding reuses the original read-only population consumer.
use dx::application::{
    error::{AppError, Result},
    validation_dependencies::ValidationDependencySource,
    validation_dependency_graph::prepare_validation_dependency_graph,
    validation_dependency_inventory::ValidationDependencyCollector,
    validation_dependency_projection::project_validation_dependencies,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_parent_plan::ValidationParentPlan,
    validation_planning_inventory::{ValidationPlanningInventory, ValidationPlanningOutcome},
    validation_planning_source::ValidationPlanningSource,
    validation_product_catalog::ValidationProductCatalog,
    validation_protocol::ValidationProtocolRequest,
    validation_strata_inventory::ValidationStrataAvailability,
    validation_strata_inventory::ValidationStrataInventory,
    validation_strata_inventory::prepare_validation_strata_inventory,
    validation_strata_population::ValidationStrataPopulation,
    validation_work_plan::{ValidationStatisticsPlan, ValidationStatisticsWork},
};
use dx::domain::{policy::content_hash, validation_rules::ValidationRules};
use std::sync::atomic::{AtomicUsize, Ordering};

#[path = "validation_threshold_catalog.rs"]
mod frozen_threshold;

pub(super) fn assert_complete(
    request: &ValidationProtocolRequest,
    source: &ValidationEvaluationSource<'_>,
    dependencies: &ValidationDependencySource<'_>,
    population: &ValidationStrataPopulation,
    models: &dx::application::comparison_model_restoration::RestoredComparisonModels,
    calibrations: &[dx::application::validation_calibration::ValidationCalibrationPopulation],
    reserved: usize,
) -> (
    dx::application::validation_statistics_encoding::ValidationStatisticsEncoding,
    Box<ValidationStatisticsPlan>,
) {
    let before = content_hash(population).unwrap();
    let held = reserved + source.retained_bytes() + dependencies.retained_bytes();
    let original = ValidationPlanningSource::capture(
        &request.manifest,
        source,
        population.reference_visits(),
        reserved + population.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let parent = ValidationParentPlan::new(
        request,
        dx::BUILD_FINGERPRINT,
        original.reference_visits(),
        held + population.retained_bytes() + original.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let outcomes = [ValidationPlanningOutcome::Published(&original)];
    let inventory = ValidationPlanningInventory::new(
        request,
        &parent,
        &outcomes,
        parent.reference_visits(),
        held + population.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let catalog = ValidationProductCatalog::new(
        request,
        &inventory,
        inventory.reference_visits(),
        held + population.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let graph_held = held + catalog.retained_bytes() + population.retained_bytes();
    let mut collector =
        ValidationDependencyCollector::new(&request.manifest, graph_held, &|| Ok(())).unwrap();
    let projection = project_validation_dependencies(
        dependencies,
        graph_held + collector.retained_bytes().unwrap(),
        &|| Ok(()),
    )
    .unwrap();
    collector
        .accept(source, projection, graph_held, &|| Ok(()))
        .unwrap();
    let original_inventory = collector.finish(graph_held, &|| Ok(())).unwrap();
    let graph =
        prepare_validation_dependency_graph(&original_inventory, graph_held, &|| Ok(())).unwrap();
    let visits = catalog.reference_visits() + graph.scopes().reference_visits;
    let make = |v, reserved, check: &(dyn Fn() -> Result<()> + Sync)| {
        prepare_validation_strata_inventory(
            &catalog,
            &[population],
            Some(&graph),
            v,
            reserved,
            check,
        )
    };
    let result = make(visits, held, &|| Ok(())).unwrap();
    super::validation_release_matrix::assert_single(
        &catalog,
        super::validation_sensitivity::Original {
            source,
            dependencies,
            models,
        },
        &original,
        &graph,
        &result,
        calibrations,
        held,
    );
    assert_eq!(result.catalog_hash(), catalog.content_hash());
    assert_eq!(result.dependency_graph_hash(), Some(graph.content_hash()));
    assert!(result.failed_dependency_sources().is_empty());
    assert_eq!(result.sources().len(), 1);
    assert!(std::ptr::eq(
        result.sources()[0].population().unwrap(),
        population
    ));
    assert_eq!(
        result.sources()[0].population_hash,
        Some(population.content_hash())
    );
    let diagnostics = result.sources()[0].diagnostics.as_ref().unwrap();
    assert_eq!(diagnostics.len(), 5);
    for (purpose, expected) in population.purposes() {
        assert_eq!(&diagnostics[purpose].total.physical.rows, expected);
        assert_eq!(diagnostics[purpose].buckets.len(), 10);
    }
    assert_eq!(result.scopes().len(), catalog.scopes().len());
    assert_eq!(
        result.scopes()[0]
            .test
            .as_ref()
            .unwrap()
            .total
            .dependencies
            .as_ref(),
        Some(&graph.scopes().main_test)
    );
    let later = make(
        result.reference_visits() + 7,
        held + result.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&later).unwrap(),
        serde_json::to_vec(&result).unwrap()
    );
    assert!(make(catalog.reference_visits() - 1, held, &|| Ok(())).is_err());
    assert!(make(visits, usize::MAX, &|| Ok(())).is_err());
    assert!(make(ValidationRules::baseline().maximum_visits, held, &|| Ok(())).is_err());
    for populations in [vec![], vec![population, population]] {
        assert!(
            prepare_validation_strata_inventory(
                &catalog,
                &populations,
                Some(&graph),
                visits,
                held,
                &|| Ok(())
            )
            .is_err()
        );
    }
    assert!(
        prepare_validation_strata_inventory(
            &catalog,
            &[population],
            None,
            visits,
            held,
            &|| Ok(())
        )
        .is_err()
    );
    let mut wrong = request.clone();
    wrong.random_seed = "2222222222222222".into();
    let other_parent =
        ValidationParentPlan::new(&wrong, dx::BUILD_FINGERPRINT, visits, held, &|| Ok(())).unwrap();
    let other_inventory = ValidationPlanningInventory::new(
        &wrong,
        &other_parent,
        &outcomes,
        other_parent.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let other = ValidationProductCatalog::new(
        &wrong,
        &other_inventory,
        other_inventory.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    assert!(
        prepare_validation_strata_inventory(
            &other,
            &[population],
            Some(&graph),
            other.reference_visits() + visits,
            held,
            &|| Ok(())
        )
        .is_err()
    );
    let calls = AtomicUsize::new(0);
    make(visits, held, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        make(visits, held, &|| {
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
    assert_eq!(content_hash(population).unwrap(), before);
    // Release completed fault-matrix objects before admitting a new complete encoded directory.
    drop(later);
    drop(other);
    drop(other_inventory);
    drop(other_parent);
    drop(wrong);
    let (encoding, plan) = assert_work_plan(&catalog, &result, held);
    frozen_threshold::verify(
        &catalog,
        &encoding,
        &plan,
        source,
        dependencies,
        held + result.retained_bytes(),
    );
    (encoding, plan)
}

pub(super) fn assert_failed(
    catalog: &ValidationProductCatalog<'_, '_>,
) -> (
    dx::application::validation_statistics_encoding::ValidationStatisticsEncoding,
    Box<ValidationStatisticsPlan>,
) {
    let original = serde_json::to_vec(catalog.inventory().sources()).unwrap();
    let result = prepare_validation_strata_inventory(
        catalog,
        &[],
        None,
        catalog.reference_visits(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        result.failed_dependency_sources(),
        catalog.failed_dependency_sources()
    );
    assert!(result.dependency_graph_hash().is_none());
    for source in result.sources() {
        assert!(matches!(
            source.outcome,
            ValidationPlanningOutcome::Failed(_)
        ));
        assert!(source.population_hash.is_none());
        assert!(source.diagnostics.is_none());
    }
    for scope in result.scopes() {
        assert!(scope.complete_physical_rows.is_none());
        let test = scope.test.as_ref().unwrap();
        assert_eq!(test.buckets.len(), 10);
        assert!(
            test.buckets
                .iter()
                .all(|b| b.availability == ValidationStrataAvailability::IncompleteOriginalSources)
        );
        assert_eq!(test.total.physical.rows.registered, 0); // Published subtotal only.
        assert!(test.total.dependencies.is_none());
        assert!(test.total.represented.is_none());
    }
    assert_eq!(
        serde_json::to_vec(
            &result
                .sources()
                .iter()
                .map(|s| s.outcome)
                .collect::<Vec<_>>()
        )
        .unwrap(),
        original
    );
    assert_work_plan(catalog, &result, 0)
}

fn assert_work_plan(
    catalog: &ValidationProductCatalog<'_, '_>,
    strata: &ValidationStrataInventory<'_>,
    held: usize,
) -> (
    dx::application::validation_statistics_encoding::ValidationStatisticsEncoding,
    Box<ValidationStatisticsPlan>,
) {
    let original = serde_json::to_vec(&(catalog, strata)).unwrap();
    let visits = strata.reference_visits();
    let make = |v, reserved, check: &(dyn Fn() -> Result<()> + Sync)| {
        ValidationStatisticsPlan::new(catalog, strata, v, reserved, check)
    };
    let plan = make(visits, held, &|| Ok(())).unwrap();
    assert_threshold_work(catalog, &plan);
    assert_eq!(plan.catalog_hash(), catalog.content_hash());
    assert_eq!(plan.strata_hash(), strata.content_hash());
    assert_eq!(plan.retry(), &catalog.request().retry);
    assert_eq!(
        plan.total_work_units_upper_bound(),
        plan.coordination_units_upper_bound() + plan.units().len()
    );
    assert!(plan.total_work_units_upper_bound() <= 1024);
    assert_eq!(plan.product_units().len(), catalog.products().len());
    assert!(plan.product_units().iter().all(|u| !u.is_empty()));
    assert!(matches!(
        plan.units().last().unwrap().work,
        ValidationStatisticsWork::Summary
    ));
    assert!(plan.next_unit(plan.units().len() - 1).unwrap().is_some());
    assert!(plan.next_unit(plan.units().len()).unwrap().is_none());
    assert!(plan.next_unit(plan.units().len() + 1).is_err());
    let later = make(
        plan.reference_visits() + 7,
        held + plan.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&plan).unwrap(),
        serde_json::to_vec(&later).unwrap()
    );
    if !catalog.failed_dependency_sources().is_empty() {
        assert_eq!(plan.mathematical_batches(), 0);
        assert!(plan.series().iter().all(|s| s.row_upper_bound.is_none()));
        assert!(
            plan.units()
                .iter()
                .any(|u| matches!(u.work, ValidationStatisticsWork::FailedSource { .. }))
        );
    } else {
        let pages = catalog
            .inventory()
            .sources()
            .iter()
            .map(|s| match s {
                ValidationPlanningOutcome::Published(p) => p.pages().len(),
                _ => 0,
            })
            .sum::<usize>();
        assert_eq!(
            plan.units()
                .iter()
                .filter(|u| matches!(u.work, ValidationStatisticsWork::EvaluationPage { .. }))
                .count(),
            pages
        );
    }
    assert!(make(visits - 1, held, &|| Ok(())).is_err());
    assert!(make(visits, usize::MAX, &|| Ok(())).is_err());
    assert!(make(ValidationRules::baseline().maximum_visits, held, &|| Ok(())).is_err());
    let calls = AtomicUsize::new(0);
    make(visits, held, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        make(visits, held, &|| {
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
    assert_eq!(serde_json::to_vec(&(catalog, strata)).unwrap(), original);
    drop(original);
    drop(later);
    let encoding = assert_statistics_encoding(catalog, strata, &plan, held);
    (encoding, Box::new(plan))
}

fn assert_statistics_encoding(
    catalog: &ValidationProductCatalog<'_, '_>,
    strata: &ValidationStrataInventory<'_>,
    plan: &ValidationStatisticsPlan,
    held: usize,
) -> dx::application::validation_statistics_encoding::ValidationStatisticsEncoding {
    use dx::application::validation_statistics_encoding::{
        ValidationStatisticsEncoding, ValidationStoredStatisticsBody,
    };
    let encoding = ValidationStatisticsEncoding::new(
        catalog,
        strata,
        plan,
        plan.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let actual: serde_json::Value = serde_json::from_str(encoding.content()).unwrap();
    assert_eq!(
        actual["inventory"],
        serde_json::to_value(catalog.inventory()).unwrap()
    );
    assert_eq!(actual["catalog"], serde_json::to_value(catalog).unwrap());
    assert_eq!(actual["strata"], serde_json::to_value(strata).unwrap());
    assert_eq!(actual["plan"], serde_json::to_value(plan).unwrap());
    assert_eq!(encoding.plan_hash(), plan.content_hash());
    assert_eq!(
        encoding.protocol_hash(),
        catalog.inventory().parent().protocol_hash()
    );
    assert_eq!(
        encoding.parent_hash(),
        catalog.inventory().parent().content_hash()
    );
    let text = serde_json::to_string_pretty(&actual).unwrap();
    drop(actual);
    let saved = ValidationStoredStatisticsBody {
        content: &text,
        content_hash: encoding.content_hash(),
        canonical_bytes: encoding.canonical_bytes(),
    };
    let visits = encoding
        .verify_saved(
            &saved,
            encoding.reference_visits(),
            held + strata.retained_bytes() + plan.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    assert!(visits > encoding.reference_visits());
    assert_eq!(
        encoding
            .verify_saved(&saved, encoding.reference_visits() - 1, 0, &|| Ok(()),)
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    eprintln!(
        "statistics plan document: sources={} failed={} original_units={} canonical_bytes={} all original bodies preserved",
        catalog.inventory().sources().len(),
        catalog.failed_dependency_sources().len(),
        plan.units().len(),
        encoding.canonical_bytes()
    );
    drop(text);
    if catalog
        .inventory()
        .sources()
        .iter()
        .all(|s| matches!(s, ValidationPlanningOutcome::Failed(_)))
    {
        // The same actual failed children can support a different valid protocol. Its
        // independently verified plan/catalog/strata must not be mixed with this one.
        let original_held =
            held + strata.retained_bytes() + plan.retained_bytes() + encoding.retained_bytes();
        let mut request = catalog.request().clone();
        request.random_seed = "fedcba9876543210".into();
        assert_ne!(request.random_seed, catalog.request().random_seed);
        let parent = ValidationParentPlan::new(
            &request,
            dx::BUILD_FINGERPRINT,
            visits,
            original_held,
            &|| Ok(()),
        )
        .unwrap();
        let inventory = ValidationPlanningInventory::new(
            &request,
            &parent,
            catalog.inventory().sources(),
            parent.reference_visits(),
            original_held,
            &|| Ok(()),
        )
        .unwrap();
        let other_catalog = ValidationProductCatalog::new(
            &request,
            &inventory,
            inventory.reference_visits(),
            original_held,
            &|| Ok(()),
        )
        .unwrap();
        let other_strata = prepare_validation_strata_inventory(
            &other_catalog,
            &[],
            None,
            other_catalog.reference_visits(),
            original_held,
            &|| Ok(()),
        )
        .unwrap();
        let other_plan = ValidationStatisticsPlan::new(
            &other_catalog,
            &other_strata,
            other_strata.reference_visits(),
            original_held,
            &|| Ok(()),
        )
        .unwrap();
        let both_held = original_held + other_strata.retained_bytes() + other_plan.retained_bytes();
        for (c, s, p) in [
            (&other_catalog, strata, plan),
            (catalog, &other_strata, plan),
            (catalog, strata, &other_plan),
        ] {
            assert_eq!(
                ValidationStatisticsEncoding::new(
                    c,
                    s,
                    p,
                    other_plan.reference_visits(),
                    both_held,
                    &|| Ok(())
                )
                .unwrap_err()
                .code(),
                "context_conflict"
            );
        }
        ValidationStatisticsEncoding::new(
            &other_catalog,
            &other_strata,
            &other_plan,
            other_plan.reference_visits(),
            original_held,
            &|| Ok(()),
        )
        .unwrap();
        eprintln!(
            "statistics plan document: independently valid protocols reject mixed plan/catalog/strata"
        );
    }
    encoding
}

fn assert_threshold_work(
    catalog: &ValidationProductCatalog<'_, '_>,
    plan: &ValidationStatisticsPlan,
) {
    use ValidationStatisticsWork as Work;
    use dx::{
        application::{
            validation_dependency_inventory::ValidationDependencyScenarioBinding as Binding,
            validation_product_catalog::ValidationCatalogProduct as Product,
        },
        domain::validation_hypotheses::ValidationHypothesisScope,
    };
    assert_eq!(
        serde_json::to_value(plan).unwrap()["version"],
        "m4-validation-work-plan-v2"
    );
    let mut expected_pages = 0;
    let mut expected_failed = 0;
    let mut expected_complete = 0;
    for scenario in catalog.inventory().parent().scenarios() {
        let Binding::ReusedMain { source_index } = scenario.binding else {
            continue;
        };
        let scope_index = catalog
            .scopes()
            .iter()
            .position(|s| {
                s.scope
                    == ValidationHypothesisScope::ScenarioTest {
                        scenario_id: scenario.scenario_id.clone(),
                    }
            })
            .unwrap();
        let scope_product = catalog
            .products()
            .iter()
            .position(|p| *p == Product::ScopeResult { scope_index })
            .unwrap();
        let first_products: Vec<_> = catalog
            .products()
            .iter()
            .enumerate()
            .filter_map(|(i, p)| match p {
                Product::PairedTest { scope_index: s, .. }
                | Product::ScopeResult { scope_index: s }
                    if *s == scope_index =>
                {
                    Some(i)
                }
                _ => None,
            })
            .collect();
        let first: Vec<_> = plan.units().iter().filter(|u| matches!(u.work, Work::ThresholdDetectionPage { scope_index: s, .. } if s == scope_index)).collect();
        let second: Vec<_> = plan.units().iter().filter(|u| matches!(u.work, Work::ThresholdDelayPage { scope_index: s, .. } if s == scope_index)).collect();
        let result = match catalog.inventory().sources()[source_index] {
            ValidationPlanningOutcome::Published(source) => {
                expected_pages += source.pages().len();
                expected_complete += 1;
                assert_eq!(first.len(), source.pages().len());
                assert_eq!(second.len(), source.pages().len());
                let complete = plan.units().iter().find(|u| matches!(u.work, Work::ThresholdDetectionComplete { scope_index: s, source_index: original } if s == scope_index && original == source_index)).unwrap();
                assert_eq!(complete.products, first_products);
                for (ordinal, ((a, b), original)) in
                    first.iter().zip(&second).zip(source.pages()).enumerate()
                {
                    let w = serde_json::to_value(&a.work).unwrap();
                    let v = serde_json::to_value(&b.work).unwrap();
                    for row in [&w, &v] {
                        assert_eq!(row["source_index"], source_index);
                        assert_eq!(row["page_ordinal"], ordinal);
                        assert_eq!(row["first_sample"], original.input.first_sample);
                        assert_eq!(row["samples"], original.input.samples);
                    }
                    assert_eq!(v["detection_complete_unit"], complete.ordinal);
                    assert!(a.ordinal < complete.ordinal && complete.ordinal < b.ordinal);
                    assert_eq!(a.products, first_products);
                    assert_eq!(b.products, [scope_product]);
                }
                let done = plan.units().iter().find(|u| matches!(u.work, Work::ThresholdDelayComplete { scope_index: s, source_index: original, detection_complete_unit } if s == scope_index && original == source_index && detection_complete_unit == complete.ordinal)).unwrap();
                assert_eq!(done.products, [scope_product]);
                assert!(complete.ordinal < done.ordinal);
                assert!(second.iter().all(|u| u.ordinal < done.ordinal));
                done.ordinal
            }
            ValidationPlanningOutcome::Failed(_) => {
                expected_failed += 1;
                assert!(first.is_empty() && second.is_empty());
                let failure = plan.units().iter().find(|u| matches!(u.work, Work::ThresholdFailedSource { scope_index: s, source_index: original } if s == scope_index && original == source_index)).unwrap();
                assert_eq!(failure.products, first_products);
                failure.ordinal
            }
        };
        let final_unit = plan.units().iter().find(|u| matches!(u.work, Work::ScopeResult { scope_index: s, threshold_result_unit: Some(i) } if s == scope_index && i == result)).unwrap();
        assert!(result < final_unit.ordinal);
    }
    assert_eq!(
        plan.units()
            .iter()
            .filter(|u| matches!(u.work, Work::ThresholdDetectionPage { .. }))
            .count(),
        expected_pages
    );
    assert_eq!(
        plan.units()
            .iter()
            .filter(|u| matches!(u.work, Work::ThresholdDelayPage { .. }))
            .count(),
        expected_pages
    );
    assert_eq!(
        plan.units()
            .iter()
            .filter(|u| matches!(u.work, Work::ThresholdFailedSource { .. }))
            .count(),
        expected_failed
    );
    assert_eq!(
        plan.units()
            .iter()
            .filter(|u| matches!(u.work, Work::ThresholdDetectionComplete { .. }))
            .count(),
        expected_complete
    );
    assert_eq!(
        plan.units()
            .iter()
            .filter(|u| matches!(u.work, Work::ThresholdDelayComplete { .. }))
            .count(),
        expected_complete
    );
    assert!(
        expected_complete + expected_failed > 0,
        "fixture must exercise an actual threshold source"
    );
    for (prefix, unit) in plan.units().iter().enumerate() {
        assert_eq!(
            plan.next_unit(prefix).unwrap().unwrap().content_hash,
            unit.content_hash
        );
        assert_eq!(unit.ordinal, prefix);
    }
}
