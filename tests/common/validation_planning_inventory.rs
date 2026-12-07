//! Consumer checks share existing complete/empty publications and actual failed jobs.
use dx::{
    application::{
        error::Result,
        validation_manifest::{ValidationManifest, ValidationScenarioKind},
        validation_parent_plan::ValidationParentPlan,
        validation_planning_inventory::{ValidationPlanningInventory, ValidationPlanningOutcome},
        validation_product_catalog::{ValidationCatalogProduct, ValidationProductCatalog},
        validation_protocol::{VALIDATION_PROTOCOL_VERSION, ValidationProtocolRequest},
        validation_sources::ValidationSourceSelection,
    },
    domain::{
        error::DomainError, research_request::ResearchResponse, validation_hypotheses::*,
        validation_release::*, validation_rules::ValidationRules,
        validation_scope::ValidationComponent as C,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn protocol(manifest: &ValidationManifest) -> ValidationProtocolRequest {
    let threshold = manifest.scenarios.iter().find_map(|s| match &s.evaluation {
        ValidationScenarioKind::Main { source } => match source.as_ref() {
            ValidationSourceSelection::RegisteredRun { comparison, .. } => {
                comparison.outcome_event.clone()
            }
            _ => None,
        },
        _ => None,
    });
    let (event, loss) = if matches!(manifest.target.response, ResearchResponse::Continuous {}) {
        (
            threshold.map_or(ValidationEventDefinition::NotApplicable {}, |threshold| {
                ValidationEventDefinition::ContinuousEvent { threshold }
            }),
            ValidationPrimaryLoss::MeanAbsoluteError,
        )
    } else {
        (
            ValidationEventDefinition::BinaryResponse {},
            ValidationPrimaryLoss::Brier,
        )
    };
    let hypotheses: Vec<_> = [C::B1, C::B2, C::B4, C::B5]
        .into_iter()
        .enumerate()
        .map(|(i, baseline)| ValidationHypothesis {
            hypothesis_id: format!("contrast-{i}"),
            scope: ValidationHypothesisScope::MainTests {},
            candidate: C::B6,
            baseline,
            loss,
            direction: ValidationImprovementDirection::BaselineMinusCandidate,
            minimum_improvement: "0".into(),
        })
        .collect();
    let support = ValidationSupportThresholds {
        minimum_samples: 64,
        minimum_groups: 20,
        minimum_positive_samples: 16,
        minimum_negative_samples: 16,
    };
    let release = ValidationReleaseConditions {
        calibration: support.clone(),
        evaluation: support,
        maximum_unknown_label_ratio: "0.1".into(),
        maximum_missing_prediction_ratio: "0.1".into(),
        maximum_calibration_error: "0.05".into(),
        maximum_single_group_share: "0.2".into(),
        event,
        primary_loss: loss,
        required_hypothesis_ids: hypotheses.iter().map(|h| h.hypothesis_id.clone()).collect(),
        required_scenario_ids: manifest
            .scenarios
            .iter()
            .map(|s| s.scenario_id.clone())
            .collect(),
        stratification: ValidationStratification {
            market_return_5_boundaries: ["-0.02".into(), "0.02".into()],
            member_mean_amount_cny_boundaries: ["1000000".into(), "10000000".into()],
        },
        required_strata: vec![
            ValidationRequiredStratum::MarketLow,
            ValidationRequiredStratum::MarketMiddle,
            ValidationRequiredStratum::MarketHigh,
            ValidationRequiredStratum::LiquidityLow,
            ValidationRequiredStratum::LiquidityMiddle,
            ValidationRequiredStratum::LiquidityHigh,
        ],
    };
    ValidationProtocolRequest {
        intent_key: "synthetic-complete-outcome-inventory".into(),
        protocol_version: VALIDATION_PROTOCOL_VERSION.into(),
        manifest: manifest.clone(),
        hypotheses: ValidationHypothesisPlan {
            confidence_level: "0.95".into(),
            families: vec![ValidationHypothesisFamily {
                family_id: "primary".into(),
                alpha: "0.05".into(),
                hypotheses,
            }],
        },
        release,
        random_seed: "0123456789abcdef".into(),
        rules: ValidationRules::baseline(),
        retry: Default::default(),
    }
}
type FailedPlan = (
    dx::application::validation_statistics_encoding::ValidationStatisticsEncoding,
    Box<dx::application::validation_work_plan::ValidationStatisticsPlan>,
);

pub(super) fn assert_inventory(
    manifest: &ValidationManifest,
    source: ValidationPlanningOutcome<'_>,
) -> Option<FailedPlan> {
    let request = protocol(manifest);
    let parent =
        ValidationParentPlan::new(&request, dx::BUILD_FINGERPRINT, 0, 0, &|| Ok(())).unwrap();
    let visits = parent.reference_visits()
        + match source {
            ValidationPlanningOutcome::Published(p) => p.reference_visits(),
            _ => 0,
        };
    let inputs = [source];
    let original = serde_json::to_vec(&inputs).unwrap();
    let make = |v, reserved, check: &(dyn Fn() -> Result<()> + Sync)| {
        ValidationPlanningInventory::new(&request, &parent, &inputs, v, reserved, check)
    };
    let inventory = make(visits, 0, &|| Ok(())).unwrap();
    assert_eq!(inventory.sources().len(), 1);
    assert_eq!(inventory.parent().content_hash(), parent.content_hash());
    let expected = match source {
        ValidationPlanningOutcome::Published(p) => Some(p.original_counts().registered),
        ValidationPlanningOutcome::Failed(_) => None,
    };
    assert_eq!(inventory.coverage().physical.total_samples, expected);
    assert_eq!(inventory.coverage().logical.total_samples, expected);
    assert_eq!(
        inventory.coverage().physical.failed_scopes,
        usize::from(expected.is_none())
    );
    assert_eq!(
        serde_json::to_vec(&inventory.outcome("main").unwrap().unwrap()).unwrap(),
        serde_json::to_vec(&source).unwrap()
    );
    assert!(inventory.outcome("missing").is_err());
    let repeated = make(visits + 7, inventory.retained_bytes(), &|| Ok(())).unwrap();
    assert_eq!(
        serde_json::to_vec(&inventory).unwrap(),
        serde_json::to_vec(&repeated).unwrap()
    );
    assert_eq!(
        repeated.reference_visits(),
        inventory.reference_visits() + 7
    );
    for missing in [vec![], vec![source, source]] {
        assert!(
            ValidationPlanningInventory::new(&request, &parent, &missing, visits, 0, &|| Ok(()))
                .is_err()
        );
    }
    let mut wrong = request.clone();
    wrong.random_seed = "1111111111111111".into();
    assert!(
        ValidationPlanningInventory::new(&wrong, &parent, &inputs, visits, 0, &|| Ok(())).is_err()
    );
    wrong = request.clone();
    wrong.manifest.target.horizon = if wrong.manifest.target.horizon == 1 {
        3
    } else {
        1
    };
    // Keep registered source declarations coherent when changing the target.
    for scenario in &mut wrong.manifest.scenarios {
        if let ValidationScenarioKind::Main { source } = &mut scenario.evaluation
            && let ValidationSourceSelection::RegisteredRun { research, .. } = source.as_mut()
        {
            research.target = wrong.manifest.target.clone();
        }
    }
    let other = ValidationParentPlan::new(&wrong, dx::BUILD_FINGERPRINT, 0, 0, &|| Ok(())).unwrap();
    assert!(
        ValidationPlanningInventory::new(
            &wrong,
            &other,
            &inputs,
            visits.max(other.reference_visits()),
            0,
            &|| Ok(())
        )
        .is_err()
    );
    for previous in [0, usize::MAX] {
        assert!(make(previous, 0, &|| Ok(())).is_err());
    }
    let work = inventory.reference_visits() - visits;
    let max = ValidationRules::baseline().maximum_visits;
    assert_eq!(
        make(max - work, 0, &|| Ok(())).unwrap().reference_visits(),
        max
    );
    assert!(make(max - work + 1, 0, &|| Ok(())).is_err());
    let (mut good, mut bad) = (0, ValidationRules::baseline().maximum_frozen_bytes);
    while bad - good > 1 {
        let middle = good + (bad - good) / 2;
        if make(visits, middle, &|| Ok(())).is_ok() {
            good = middle;
        } else {
            bad = middle;
        }
    }
    assert_eq!(
        make(visits, good, &|| Ok(())).unwrap().content_hash(),
        inventory.content_hash()
    );
    assert!(make(visits, bad, &|| Ok(())).is_err());
    assert!(make(visits, usize::MAX, &|| Ok(())).is_err());
    let calls = AtomicUsize::new(0);
    make(visits, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let count = calls.load(Ordering::SeqCst);
    for stop in 0..count {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            make(visits, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(DomainError::new("cancelled", "synthetic", "cancelled").into())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "cancelled"
        );
    }
    assert_eq!(serde_json::to_vec(&inputs).unwrap(), original);
    assert_eq!(
        make(visits, 0, &|| Ok(())).unwrap().content_hash(),
        inventory.content_hash()
    );
    assert_catalog(&request, &inventory)
}

fn assert_catalog(
    request: &ValidationProtocolRequest,
    inventory: &ValidationPlanningInventory<'_>,
) -> Option<FailedPlan> {
    let original = serde_json::to_vec(inventory).unwrap();
    let visits = inventory.reference_visits();
    let make = |v, reserved, check: &(dyn Fn() -> Result<()> + Sync)| {
        ValidationProductCatalog::new(request, inventory, v, reserved, check)
    };
    let catalog = make(visits, 0, &|| Ok(())).unwrap();
    if inventory
        .sources()
        .iter()
        .all(|o| matches!(o, ValidationPlanningOutcome::Failed(_)))
    {
        super::validation_sensitivity::assert_failed(&catalog);
    }
    assert_eq!(catalog.inventory().content_hash(), inventory.content_hash());
    assert_eq!(
        catalog.scopes().len(),
        inventory.parent().scenarios().len() + 1
    );
    assert_eq!(catalog.request(), &request.normalized().unwrap());
    assert_eq!(catalog.metrics().len(), 7);
    assert_eq!(
        catalog
            .products()
            .iter()
            .filter(|p| matches!(p, ValidationCatalogProduct::Calibration { .. }))
            .count(),
        inventory.sources().len() * 8
    );
    let failed: Vec<_> = inventory
        .sources()
        .iter()
        .enumerate()
        .filter_map(|(i, o)| matches!(o, ValidationPlanningOutcome::Failed(_)).then_some(i))
        .collect();
    assert_eq!(catalog.failed_dependency_sources(), failed);
    let later = make(visits + 11, catalog.retained_bytes(), &|| Ok(())).unwrap();
    assert_eq!(
        serde_json::to_vec(&later).unwrap(),
        serde_json::to_vec(&catalog).unwrap()
    );
    assert_eq!(later.reference_visits(), catalog.reference_visits() + 11);
    let mut wrong = request.clone();
    wrong.random_seed = "2222222222222222".into();
    assert!(ValidationProductCatalog::new(&wrong, inventory, visits, 0, &|| Ok(())).is_err());
    assert!(make(visits - 1, 0, &|| Ok(())).is_err());
    assert!(make(usize::MAX, 0, &|| Ok(())).is_err());
    let work = catalog.reference_visits() - visits;
    let max = ValidationRules::baseline().maximum_visits;
    assert_eq!(
        make(max - work, 0, &|| Ok(())).unwrap().reference_visits(),
        max
    );
    assert!(make(max - work + 1, 0, &|| Ok(())).is_err());
    let (mut good, mut bad) = (0, ValidationRules::baseline().maximum_frozen_bytes);
    while bad - good > 1 {
        let middle = good + (bad - good) / 2;
        if make(visits, middle, &|| Ok(())).is_ok() {
            good = middle;
        } else {
            bad = middle;
        }
    }
    assert_eq!(
        make(visits, good, &|| Ok(())).unwrap().content_hash(),
        catalog.content_hash()
    );
    assert!(make(visits, bad, &|| Ok(())).is_err());
    assert!(make(visits, usize::MAX, &|| Ok(())).is_err());
    let calls = AtomicUsize::new(0);
    make(visits, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let index = AtomicUsize::new(0);
        assert!(
            make(visits, 0, &|| {
                if index.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(DomainError::new("cancelled", "synthetic_catalog", "cancelled").into())
                } else {
                    Ok(())
                }
            })
            .is_err()
        );
    }
    assert_eq!(serde_json::to_vec(inventory).unwrap(), original);
    inventory
        .sources()
        .iter()
        .all(|o| matches!(o, ValidationPlanningOutcome::Failed(_)))
        .then(|| super::validation_strata_inventory::assert_failed(&catalog))
}
