use super::*;
use crate::application::error::AppError;
use serde_json::json;

fn document() -> Value {
    let mut pairs = vec![
        (Component::B6, Component::B1),
        (Component::B6, Component::B2),
        (Component::B6, Component::B4),
        (Component::B6, Component::B5),
        (Component::B1, Component::B0Historical),
        (Component::B0Historical, Component::B1),
    ];
    pairs.sort();
    let mut products = vec![Product::SourceEvaluation { source_index: 0 }];
    products.extend(
        pairs
            .iter()
            .map(|&(candidate, baseline)| Product::PairedTest {
                scope_index: 1,
                candidate,
                baseline,
            }),
    );
    products.push(Product::ScopeResult { scope_index: 1 });
    json!({
        "version":VALIDATION_STATISTICS_STORAGE_VERSION,
        "catalog":{"version":"m4-validation-product-catalog-v1", "content_hash":"catalog",
            "inventory_hash":"inventory", "request":{"manifest":{"scenarios":[
                {"scenario_id":"main", "evaluation":{"kind":"main"}},
                {"scenario_id":"threshold", "evaluation":{"kind":"threshold"}}
            ]}},
            "contents":{"scopes":[{"scope":{"kind":"main_tests"}},
                {"scope":{"kind":"scenario_test","scenario_id":"threshold"},
                 "input_sources":[0],"failed_input_sources":[],"no_alternative_selected":false,"contrasts":pairs}],
                "products":products}},
        "inventory":{"content_hash":"inventory", "parent":{"content_hash":"parent", "protocol_hash":"protocol", "scenarios":[
            {"scenario_id":"threshold", "binding":ValidationDependencyScenarioBinding::ReusedMain{source_index:0}}
        ]}, "sources":[{"kind":"published", "source":{"source_hash":"original", "model_set_hash":"models",
            "original_counts":{"registered":132,"population":130,"outside_population":2,"outside_partitions":3,"stages":{}}}}]},
        "plan":{"content_hash":"plan","catalog_hash":"catalog","protocol_hash":"protocol","parent_hash":"parent"}
    })
}
fn roots() -> Roots<'static> {
    Roots {
        statistics: "statistics",
        plan: "plan",
        catalog: "catalog",
        protocol: "protocol",
        parent: "parent",
    }
}
fn read(body: &Value) -> Result<ValidationFrozenThresholdCatalog> {
    select(body, roots(), "threshold", &|| Ok(()))
}
fn field(error: AppError) -> String {
    let AppError::Domain(error) = error else {
        panic!("expected semantic rejection")
    };
    error.field
}

#[test]
fn frozen_scope_keeps_all_directed_products_and_the_complete_original_denominator() {
    let body = document();
    let out = read(&body).unwrap();
    assert_eq!(out.catalog_hash(), "catalog");
    assert_eq!(out.statistics_hash(), "statistics");
    assert_eq!(out.plan_hash(), "plan");
    assert_eq!(out.scope_index(), 1);
    assert_eq!(out.source_index(), 0);
    assert_eq!(out.contrasts().len(), 6);
    assert_eq!(out.scope_product_index(), 7);
    assert_eq!(out.original_counts.registered, 132);
    assert_eq!(out.original_counts.population, 130);
    assert_eq!(out.original_counts.outside_population, 2);
    assert_eq!(out.original_counts.outside_partitions, 3);
    assert_eq!(out.model_set_hash, "models");
    for pair in out.contrasts() {
        assert_eq!(
            body["catalog"]["contents"]["products"][pair.product_index],
            value(Product::PairedTest {
                scope_index: 1,
                candidate: pair.candidate,
                baseline: pair.baseline
            })
            .unwrap()
        );
    }
    assert!(
        out.contrasts()
            .iter()
            .any(|p| p.pair() == (Component::B0Historical, Component::B1))
    );
    assert!(
        out.contrasts()
            .iter()
            .any(|p| p.pair() == (Component::B1, Component::B0Historical))
    );
}

#[test]
fn frozen_projection_rejects_different_original_roots_before_selecting_a_scope() {
    for path in [
        "/version",
        "/catalog/version",
        "/catalog/content_hash",
        "/catalog/inventory_hash",
        "/inventory/parent/content_hash",
        "/inventory/parent/protocol_hash",
        "/plan/content_hash",
        "/plan/catalog_hash",
        "/plan/protocol_hash",
        "/plan/parent_hash",
    ] {
        let mut body = document();
        *body.pointer_mut(path).unwrap() = json!("different");
        assert_eq!(
            field(read(&body).unwrap_err()),
            "validation_threshold_frozen_originals",
            "{path}"
        );
    }
}

#[test]
fn missing_failed_unselected_and_non_threshold_sources_never_become_empty_success() {
    for (path, value, expected) in [
        (
            "/catalog/request/manifest/scenarios/1/evaluation/kind",
            json!("main"),
            "validation_threshold_scenario_kind",
        ),
        (
            "/catalog/contents/scopes/1/input_sources",
            json!([]),
            "validation_threshold_agreement_source",
        ),
        (
            "/catalog/contents/scopes/1/input_sources",
            json!([0, 1]),
            "validation_threshold_agreement_source",
        ),
        (
            "/catalog/contents/scopes/1/failed_input_sources",
            json!([0]),
            "validation_threshold_agreement_source",
        ),
        (
            "/catalog/contents/scopes/1/no_alternative_selected",
            json!(true),
            "validation_threshold_agreement_source",
        ),
        (
            "/inventory/parent/scenarios/0/binding",
            json!(ValidationDependencyScenarioBinding::Actual { source_index: 0 }),
            "validation_threshold_frozen_alias",
        ),
        (
            "/inventory/sources/0/kind",
            json!("failed"),
            "validation_threshold_agreement_publication",
        ),
    ] {
        let mut body = document();
        *body.pointer_mut(path).unwrap() = value;
        assert_eq!(field(read(&body).unwrap_err()), expected, "{path}");
    }
}

#[test]
fn missing_or_ambiguous_products_and_duplicate_or_reordered_contrasts_are_rejected() {
    for case in 0..5 {
        let mut body = document();
        let expected = if case < 2 {
            let products = body["catalog"]["contents"]["products"]
                .as_array_mut()
                .unwrap();
            if case == 0 {
                products.remove(1);
                "validation_threshold_frozen_missing"
            } else {
                products.push(products[1].clone());
                "validation_threshold_frozen_duplicate"
            }
        } else {
            let pairs = body["catalog"]["contents"]["scopes"][1]["contrasts"]
                .as_array_mut()
                .unwrap();
            match case {
                2 => pairs.clear(),
                3 => pairs[1] = pairs[0].clone(),
                _ => pairs.swap(0, 1),
            }
            "validation_threshold_agreement_contrast_order"
        };
        assert_eq!(field(read(&body).unwrap_err()), expected);
    }
}

#[test]
fn first_middle_and_last_cancellation_preserve_the_complete_input_for_retry() {
    let body = document();
    let before = body.clone();
    let calls = AtomicUsize::new(0);
    let expected = select(&body, roots(), "threshold", &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let count = calls.load(Ordering::SeqCst);
    assert!(count > 10);
    for failure in [1, count / 2, count] {
        let calls = AtomicUsize::new(0);
        let error = select(&body, roots(), "threshold", &|| {
            if calls.fetch_add(1, Ordering::SeqCst) + 1 == failure {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert!(matches!(error, AppError::WorkTimeout));
        assert_eq!(body, before);
        assert_eq!(
            value(read(&body).unwrap()).unwrap(),
            value(&expected).unwrap()
        );
    }
}
