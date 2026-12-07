//! Complete actual matrix assertions reuse original publication/graph/strata consumers.
use dx::{
    application::{
        error::{AppError, Result},
        validation_dependency_graph::ValidationCompleteDependencyGraph,
        validation_parent_plan::ValidationParentPlan,
        validation_planning_inventory::ValidationPlanningInventory,
        validation_planning_source::ValidationPlanningSource,
        validation_product_catalog::ValidationProductCatalog,
        validation_release_matrix::*,
        validation_release_source::ValidationReleaseSource,
        validation_release_sources::{
            ValidationReleaseSources, prepare_validation_release_sources,
        },
        validation_rolling_audit::ValidationRollingCollector,
        validation_rolling_labels::project_validation_rolling_labels,
        validation_sensitivity::{ValidationSensitivityInput, prepare_validation_sensitivity},
        validation_sensitivity_source::ValidationSensitivitySource,
        validation_strata_inventory::{
            ValidationStrataAvailability as Availability, ValidationStrataInventory,
        },
    },
    domain::{
        policy::content_hash, research_request::ResearchTrack, validation_rules::ValidationRules,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_single(
    catalog: &ValidationProductCatalog<'_, '_>,
    original: super::validation_sensitivity::Original<'_>,
    plan: &ValidationPlanningSource,
    graph: &ValidationCompleteDependencyGraph<'_, '_>,
    strata: &ValidationStrataInventory<'_>,
    calibrations: &[dx::application::validation_calibration::ValidationCalibrationPopulation],
    reserved: usize,
) {
    let held = reserved + strata.retained_bytes() + catalog.retained_bytes();
    let labels = project_validation_rolling_labels(
        original.dependencies,
        graph
            .inventory()
            .projection(original.source.scenario_id())
            .unwrap()
            .unwrap(),
        strata.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let parameters = ValidationSensitivitySource::capture(
        original.source,
        plan,
        &labels,
        labels.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let release = ValidationReleaseSource::capture(
        original.source,
        &parameters,
        parameters.reference_visits(),
        held + labels.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let mut collector = ValidationRollingCollector::new(
        graph,
        held + parameters.retained_bytes() + release.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    collector
        .accept(
            labels,
            held + parameters.retained_bytes() + release.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    let rolling = collector
        .finish(
            collector.reference_visits().max(release.reference_visits()),
            held,
            &|| Ok(()),
        )
        .unwrap();
    let sensitivity = prepare_validation_sensitivity(
        catalog,
        &[ValidationSensitivityInput {
            source: &parameters,
            models: original.models,
        }],
        Some(&rolling),
        rolling.reference_visits(),
        reserved + strata.retained_bytes() + release.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let sources = prepare_validation_release_sources(
        catalog,
        &sensitivity,
        &[&release],
        sensitivity.reference_visits(),
        reserved + strata.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    let matrix = assert_matrix(catalog, &sources, strata, reserved);
    let maps = super::validation_release_calibrations::maps(
        original.source,
        calibrations,
        reserved + matrix.retained_bytes(),
    );
    super::validation_release_calibrations::assert_inventory(
        catalog,
        &matrix,
        &maps.iter().collect::<Vec<_>>(),
        reserved,
    );
}

pub(super) fn assert_matrix<'a, 'p, 's>(
    catalog: &'a ValidationProductCatalog<'_, 's>,
    sources: &'a ValidationReleaseSources<'p, 's>,
    strata: &'a ValidationStrataInventory<'s>,
    reserved: usize,
) -> ValidationReleaseMatrix<'a, 'p, 's> {
    let before = content_hash(&(catalog, sources, strata)).unwrap();
    let visits = catalog
        .reference_visits()
        .max(sources.reference_visits())
        .max(strata.reference_visits());
    let make = |prefix, held, check: &(dyn Fn() -> Result<()> + Sync)| {
        prepare_validation_release_matrix(catalog, sources, strata, prefix, held, check)
    };
    let calls = AtomicUsize::new(0);
    let result = make(visits, reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let checks = calls.load(Ordering::SeqCst);
    assert_eq!(result.catalog_hash(), catalog.content_hash());
    assert!(std::ptr::eq(result.sources(), sources));
    assert!(std::ptr::eq(result.strata(), strata));
    assert_eq!(
        result.common_pair_applicable(),
        catalog.request().manifest.track == ResearchTrack::Common
    );
    assert_eq!(
        result
            .gaps()
            .contains(&ValidationReleaseMatrixGap::DetectorConditionalScope),
        !result.common_pair_applicable()
    );
    assert_eq!(
        result.scenarios().len(),
        catalog.request().manifest.scenarios.len()
    );
    for (i, (actual, original)) in result
        .scenarios()
        .iter()
        .zip(sources.original().scenarios())
        .enumerate()
    {
        assert_eq!(actual.scenario_index, i);
        assert!(std::ptr::eq(actual.original, original));
        assert_eq!(
            actual.required,
            catalog
                .request()
                .release
                .required_scenario_ids
                .contains(&original.scenario_id)
        );
    }
    assert_eq!(
        result
            .sensitivity()
            .iter()
            .map(|s| s.kind)
            .collect::<Vec<_>>(),
        ValidationSensitivityKind::ALL
    );
    for coverage in result.sensitivity() {
        let actual: Vec<_> = result
            .scenarios()
            .iter()
            .filter(|s| s.sensitivity_kind == Some(coverage.kind))
            .map(|s| s.scenario_index)
            .collect();
        assert_eq!(coverage.scenario_indices, actual);
        if coverage.kind == ValidationSensitivityKind::ModelVersion {
            assert!(coverage.verified_parameter_change_indices.is_empty()); // Only one executable registry; another intent is not an algorithm.
            assert!(coverage.gap.is_some());
        }
    }
    assert_eq!(result.scopes().len(), catalog.scopes().len());
    for (i, scope) in result.scopes().iter().enumerate() {
        assert_eq!(scope.scope_index, i);
        assert!(std::ptr::eq(scope.original, &catalog.scopes()[i]));
        assert!(std::ptr::eq(scope.strata, &strata.scopes()[i]));
        assert!(scope.original.contrasts.len() >= 4);
        if scope.strata.no_alternative_selected {
            assert!(scope.buckets.is_empty());
            assert!(scope.strata.test.is_none());
            assert!(
                scope
                    .gaps
                    .contains(&ValidationReleaseScopeGap::NoAlternativeSelected)
            );
        } else {
            assert_eq!(scope.buckets.len(), 10);
            for (bucket, original) in scope
                .buckets
                .iter()
                .zip(&scope.strata.test.as_ref().unwrap().buckets)
            {
                assert!(std::ptr::eq(bucket.original, original));
                assert_eq!(
                    bucket
                        .gaps
                        .contains(&ValidationReleaseStratumGap::UnsupportedOriginalHistory),
                    original.availability == Availability::UnsupportedOriginalHistory
                );
                assert_eq!(
                    bucket
                        .gaps
                        .contains(&ValidationReleaseStratumGap::IncompleteOriginalSources),
                    original.availability == Availability::IncompleteOriginalSources
                );
                assert_eq!(
                    bucket.gaps.contains(
                        &ValidationReleaseStratumGap::CompleteDependencyCountsUnavailable
                    ),
                    original.counts.represented.is_none()
                );
                assert_eq!(
                    bucket
                        .gaps
                        .contains(&ValidationReleaseStratumGap::NoRepresentedRows),
                    original.availability == Availability::ClassifiedOriginalRows
                        && original
                            .counts
                            .represented
                            .as_ref()
                            .is_some_and(|counts| counts.rows.registered == 0)
                );
                if let Some(required) = bucket.required {
                    assert!(
                        catalog
                            .request()
                            .release
                            .required_strata
                            .contains(&required)
                    );
                }
            }
        }
    }
    assert_eq!(result.rolling_sources().len(), sources.sources().len());
    if let Some(rolling) = result.rolling() {
        assert_eq!(Some(rolling.graph_hash()), strata.dependency_graph_hash());
        for (i, source) in result.rolling_sources().iter().enumerate() {
            assert!(std::ptr::eq(
                source.original.unwrap(),
                &rolling.facts().sources[i]
            ));
            assert_eq!(
                source
                    .gaps
                    .contains(&ValidationReleaseRollingGap::FinalHoldoutInFitting),
                rolling.facts().sources[i].final_holdout_fitting_rows != 0
            );
        }
    } else {
        assert!(
            result
                .gaps()
                .contains(&ValidationReleaseMatrixGap::CompleteRollingAuditUnavailable)
        );
        assert!(
            result
                .gaps()
                .contains(&ValidationReleaseMatrixGap::IncompleteOriginalSources)
        );
        assert!(result.rolling_sources().iter().all(|s| s.original.is_none()
            && s.gaps == [ValidationReleaseRollingGap::CompleteAuditUnavailable]));
    }
    {
        let serialized = serde_json::to_value(&result).unwrap();
        assert_eq!(
            serialized["sources"],
            serde_json::to_value(sources).unwrap()
        );
        assert_eq!(serialized["strata"], serde_json::to_value(strata).unwrap());
        assert_eq!(
            serialized["rolling"],
            serde_json::to_value(sources.original().rolling_audit()).unwrap()
        );
    }
    let held = reserved + result.retained_bytes();
    assert_eq!(
        make(result.reference_visits(), held, &|| Ok(()))
            .unwrap()
            .content_hash(),
        result.content_hash()
    );
    assert_eq!(
        make(visits - 1, held, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
    let mut wrong = catalog.request().clone();
    wrong.random_seed = "7777777777777777".into();
    let parent = ValidationParentPlan::new(
        &wrong,
        dx::BUILD_FINGERPRINT,
        result.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let inventory = ValidationPlanningInventory::new(
        &wrong,
        &parent,
        catalog.inventory().sources(),
        parent.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let other = ValidationProductCatalog::new(
        &wrong,
        &inventory,
        inventory.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        prepare_validation_release_matrix(
            &other,
            sources,
            strata,
            other.reference_visits(),
            held,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    drop(other);
    drop(inventory);
    drop(parent);
    for stop in [0, checks / 2, checks - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            make(visits, held, &|| {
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
    let rules = ValidationRules::baseline();
    let used = result.reference_visits() - visits;
    assert_eq!(
        make(rules.maximum_visits - used, held, &|| Ok(()))
            .unwrap()
            .reference_visits(),
        rules.maximum_visits
    );
    assert_eq!(
        make(rules.maximum_visits - used + 1, held, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        make(visits, usize::MAX, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    let (mut low, mut high) = (held, rules.maximum_frozen_bytes);
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        match make(visits, mid, &|| Ok(())) {
            Ok(r) => {
                assert_eq!(r.content_hash(), result.content_hash());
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
    assert_eq!(before, content_hash(&(catalog, sources, strata)).unwrap());
    result
}
