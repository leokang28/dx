use super::*;
use serde_json::json;

fn fixture(
    failed: bool,
) -> (
    Value,
    ValidationStatisticsWorkUnit,
    Option<String>,
    Vec<usize>,
) {
    let graph = (!failed).then(|| "a".repeat(64));
    let failures = if failed { vec![1] } else { vec![] };
    let products = [
        ValidationCatalogProduct::SourceEvaluation { source_index: 0 },
        ValidationCatalogProduct::CompleteDependencies,
        ValidationCatalogProduct::SourceEvaluation { source_index: 1 },
    ];
    let body = json!({"catalog":{"contents":{"products": products, "dependency_source_indices":[0,1],
        "failed_dependency_sources":failures}}, "inventory":{"sources":[
            {"kind":"published","source":{"original_counts":{"registered":0}}},
            {"kind":if failed {"failed"} else {"published"},"source":{"original_counts":{"registered":0}}}
        ]}, "strata":{"failed_dependency_sources":failures,"dependency_graph_hash":graph}});
    (
        body,
        ValidationStatisticsWorkUnit {
            ordinal: 8,
            work: ValidationStatisticsWork::CompleteDependencies,
            products: vec![1],
            content_hash: "b".repeat(64),
        },
        graph,
        failures,
    )
}

#[test]
fn complete_original_scope_keeps_failed_sources_distinct_from_successful_zero() {
    for failed in [false, true] {
        let (body, unit, graph, failures) = fixture(failed);
        let obligation = select(&body, &unit, 2, graph.as_deref(), &failures, &|| Ok(())).unwrap();
        assert_eq!(obligation.source_count, 2);
        assert_eq!(obligation.product_index, 1);
        assert_eq!(obligation.dependency_graph_hash, graph);
        assert_eq!(obligation.failed_source_indices, failures);
    }
}

#[test]
fn complete_dependencies_rejects_other_work_and_missing_extra_or_duplicate_products() {
    let (body, mut unit, graph, failures) = fixture(false);
    unit.work = ValidationStatisticsWork::SourceComplete { source_index: 0 };
    assert_eq!(
        select(&body, &unit, 2, graph.as_deref(), &failures, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    unit.work = ValidationStatisticsWork::CompleteDependencies;
    for products in [vec![], vec![0], vec![1, 2], vec![1, 1]] {
        unit.products = products;
        assert!(select(&body, &unit, 2, graph.as_deref(), &failures, &|| Ok(())).is_err());
    }
    unit.products = vec![1];
    let mut duplicate = body.clone();
    duplicate["catalog"]["contents"]["products"]
        .as_array_mut()
        .unwrap()
        .push(value(ValidationCatalogProduct::CompleteDependencies).unwrap());
    assert!(
        select(
            &duplicate,
            &unit,
            2,
            graph.as_deref(),
            &failures,
            &|| Ok(())
        )
        .is_err()
    );
}

#[test]
fn missing_reordered_sources_and_inconsistent_failure_or_graph_claims_are_rejected() {
    let (body, unit, graph, failures) = fixture(true);
    for (pointer, v) in [
        ("/catalog/contents/dependency_source_indices", json!([0])),
        ("/catalog/contents/dependency_source_indices", json!([1, 0])),
        ("/catalog/contents/failed_dependency_sources", json!([])),
        ("/strata/failed_dependency_sources", json!([])),
        ("/strata/dependency_graph_hash", json!("c".repeat(64))),
        ("/inventory/sources/1/kind", json!("published")),
        ("/inventory/sources", json!([])),
    ] {
        let mut changed = body.clone();
        *changed.pointer_mut(pointer).unwrap() = v;
        assert_eq!(
            select(&changed, &unit, 2, graph.as_deref(), &failures, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict",
            "{pointer}"
        );
    }
    for (sources, graph, failures) in [
        (0, None, vec![]),
        (17, None, vec![1]),
        (2, None, vec![]),
        (2, Some("bad"), vec![]),
        (2, None, vec![2]),
        (2, None, vec![1, 1]),
    ] {
        assert!(select(&body, &unit, sources, graph, &failures, &|| Ok(())).is_err());
    }
}

#[test]
fn cancellation_at_first_source_and_last_selection_boundary_never_returns_an_obligation() {
    let (body, unit, graph, failures) = fixture(false);
    let calls = AtomicUsize::new(0);
    select(&body, &unit, 2, graph.as_deref(), &failures, &|| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })
    .unwrap();
    for stop in [0, 1, calls.load(Ordering::Relaxed) - 1] {
        let seen = AtomicUsize::new(0);
        assert_eq!(
            select(&body, &unit, 2, graph.as_deref(), &failures, &|| {
                if seen.fetch_add(1, Ordering::Relaxed) == stop {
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
}
