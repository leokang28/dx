use super::*;
use serde_json::json;

fn fixture() -> (Value, ValidationStatisticsWorkUnit) {
    let products = vec![
        Product::ScopeResult { scope_index: 1 },
        Product::PairedTest {
            scope_index: 1,
            candidate: ValidationComponent::B1,
            baseline: ValidationComponent::B2,
        },
        Product::PairedTest {
            scope_index: 1,
            candidate: ValidationComponent::B2,
            baseline: ValidationComponent::B1,
        },
        Product::ScopeResult { scope_index: 0 },
    ];
    let pairs = vec![
        (ValidationComponent::B1, ValidationComponent::B2),
        (ValidationComponent::B2, ValidationComponent::B1),
    ];
    let scenario = ValidationScenario {
        scenario_id: "threshold".into(),
        fold_id: "fold".into(),
        evaluation: ValidationScenarioKind::Threshold {
            main_scenario_id: "main".into(),
            score_threshold: crate::domain::comparison_rules::ComparisonThreshold {
                comparison: crate::domain::research_request::ResearchComparison::Ge,
                threshold: "0.5".into(),
            },
        },
    };
    let value = json!({
        "catalog": {"request": {"manifest": {"scenarios": [scenario]}}, "contents": {
            "products": products,
            "scopes": [{"scope":{"kind":"main_tests"}}, {
                "scope": ValidationHypothesisScope::ScenarioTest {scenario_id: "threshold".into()},
                "input_sources": [0], "failed_input_sources":[0], "no_alternative_selected":false,
                "contrasts":pairs
            }]
        }},
        "inventory": {
            "parent":{"scenarios":[{"scenario_id":"threshold", "binding":ValidationDependencyScenarioBinding::ReusedMain {source_index:0}}]},
            "sources":[{"kind":"failed", "source":{"scenario_id":"main", "content_hash":"a".repeat(64)}}]
        }
    });
    (
        value,
        ValidationStatisticsWorkUnit {
            ordinal: 10,
            work: ValidationStatisticsWork::ThresholdFailedSource {
                scope_index: 1,
                source_index: 0,
            },
            products: vec![0, 1, 2],
            content_hash: "b".repeat(64),
        },
    )
}

#[test]
fn failure_keeps_its_exact_scenario_and_all_directed_products_without_success_counts() {
    let (mut body, unit) = fixture();
    // Another failed source does not replace this source's fixed obligation.
    body["inventory"]["sources"].as_array_mut().unwrap().push(
        json!({"kind":"failed", "source":{"scenario_id":"other","content_hash":"c".repeat(64)}}),
    );
    let value = select(&body, "threshold", &unit, &|| Ok(())).unwrap();
    assert_eq!(value.scenario.scenario_id, "threshold");
    assert_eq!(
        (
            value.scope_index,
            value.source_index,
            value.scope_product_index
        ),
        (1, 0, 0)
    );
    assert_eq!(value.failure_hash, "a".repeat(64));
    assert_eq!(
        value
            .contrasts
            .iter()
            .map(|p| (p.candidate, p.baseline, p.product_index))
            .collect::<Vec<_>>(),
        vec![
            (ValidationComponent::B1, ValidationComponent::B2, 1),
            (ValidationComponent::B2, ValidationComponent::B1, 2)
        ]
    );
    let encoded = serde_json::to_value(&value).unwrap();
    for absent in ["registered_samples", "pages", "detection", "delay"] {
        assert!(encoded.get(absent).is_none());
    }
}

#[test]
fn successful_empty_sources_and_foreign_aliases_cannot_be_threshold_failures() {
    let (body, unit) = fixture();
    for (pointer, value) in [
        ("/catalog/contents/scopes/1/failed_input_sources", json!([])),
        ("/catalog/contents/scopes/1/input_sources", json!([])),
        ("/catalog/contents/scopes/1/input_sources", json!([1])),
        (
            "/catalog/contents/scopes/1/no_alternative_selected",
            json!(true),
        ),
        ("/inventory/sources/0/kind", json!("published")),
        ("/inventory/sources/0/source/scenario_id", json!("other")),
        (
            "/inventory/parent/scenarios/0/binding",
            json!(ValidationDependencyScenarioBinding::Actual { source_index: 0 }),
        ),
        (
            "/inventory/parent/scenarios/0/binding",
            json!(ValidationDependencyScenarioBinding::ReusedMain { source_index: 1 }),
        ),
    ] {
        let mut wrong = body.clone();
        *wrong.pointer_mut(pointer).unwrap() = value;
        assert!(
            select(&wrong, "threshold", &unit, &|| Ok(())).is_err(),
            "{pointer}"
        );
    }
    assert!(select(&body, "main", &unit, &|| Ok(())).is_err());
    let mut repeated = body.clone();
    let s = repeated["catalog"]["request"]["manifest"]["scenarios"][0].clone();
    repeated["catalog"]["request"]["manifest"]["scenarios"]
        .as_array_mut()
        .unwrap()
        .push(s);
    assert!(select(&repeated, "threshold", &unit, &|| Ok(())).is_err());
}

#[test]
fn wrong_phase_scope_or_missing_extra_products_cannot_select_the_failure_unit() {
    let (body, unit) = fixture();
    for work in [
        ValidationStatisticsWork::ThresholdDetectionComplete {
            scope_index: 1,
            source_index: 0,
        },
        ValidationStatisticsWork::ThresholdDelayComplete {
            scope_index: 1,
            source_index: 0,
            detection_complete_unit: 9,
        },
        ValidationStatisticsWork::FailedSource { source_index: 0 },
        ValidationStatisticsWork::ThresholdFailedSource {
            scope_index: 0,
            source_index: 0,
        },
        ValidationStatisticsWork::ThresholdFailedSource {
            scope_index: 1,
            source_index: 1,
        },
    ] {
        let wrong = ValidationStatisticsWorkUnit {
            ordinal: unit.ordinal,
            work,
            products: unit.products.clone(),
            content_hash: unit.content_hash.clone(),
        };
        assert!(select(&body, "threshold", &wrong, &|| Ok(())).is_err());
    }
    for products in [
        vec![],
        vec![0],
        vec![0, 1],
        vec![0, 1, 2, 3],
        vec![0, 2, 1],
        vec![0, 1, 1, 2],
    ] {
        let wrong = ValidationStatisticsWorkUnit {
            ordinal: unit.ordinal,
            work: ValidationStatisticsWork::ThresholdFailedSource {
                scope_index: 1,
                source_index: 0,
            },
            products,
            content_hash: unit.content_hash.clone(),
        };
        assert!(select(&body, "threshold", &wrong, &|| Ok(())).is_err());
    }
}

#[test]
fn malformed_contrast_obligations_and_late_cancel_preserve_the_actual_error() {
    let (body, unit) = fixture();
    for pairs in [
        vec![],
        vec![(ValidationComponent::B1, ValidationComponent::B1)],
        vec![
            (ValidationComponent::B2, ValidationComponent::B1),
            (ValidationComponent::B1, ValidationComponent::B2),
        ],
        vec![(ValidationComponent::B1, ValidationComponent::B2); 2],
    ] {
        let mut wrong = body.clone();
        wrong["catalog"]["contents"]["scopes"][1]["contrasts"] = json!(pairs);
        assert!(select(&wrong, "threshold", &unit, &|| Ok(())).is_err());
    }
    let calls = AtomicUsize::new(0);
    let err = select(&body, "threshold", &unit, &|| {
        if calls.fetch_add(1, Ordering::Relaxed) == 4 {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert!(matches!(err, AppError::WorkTimeout));
    assert_eq!(calls.load(Ordering::Relaxed), 5);
}
