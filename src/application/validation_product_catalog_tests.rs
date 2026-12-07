//! Scalar completeness tests; physical input authority remains with the existing outcome readers.
use super::*;
use crate::{
    application::{
        validation_release_binding::tests::fixture, validation_sources::ValidationSourceSelection,
    },
    domain::validation_hypotheses::{ValidationHypothesisFamily, ValidationPrimaryLoss},
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn ok() -> Result<()> {
    Ok(())
}
pub(crate) fn request() -> ValidationProtocolRequest {
    let (release, manifest, hypotheses) = fixture();
    ValidationProtocolRequest {
        intent_key: "synthetic-catalog".into(),
        protocol_version: super::super::validation_protocol::VALIDATION_PROTOCOL_VERSION.into(),
        manifest,
        hypotheses,
        release,
        random_seed: "0123456789abcdef".into(),
        rules: ValidationRules::baseline(),
        retry: Default::default(),
    }
}
fn parent(r: &ValidationProtocolRequest) -> ValidationParentPlan {
    ValidationParentPlan::new(r, &"a".repeat(64), 0, 0, &ok).unwrap()
}
fn run(r: &ValidationProtocolRequest, failed: &[bool]) -> Contents {
    let p = parent(r);
    contents(&bound_request(r, &p).unwrap(), &p, failed, &mut 0, &ok).unwrap()
}
pub(crate) fn original_scopes(
    r: &ValidationProtocolRequest,
    failed: &[bool],
) -> Vec<ValidationCatalogScope> {
    run(r, failed).scopes
}
fn encoded(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

#[test]
fn complete_catalog_retains_all_components_purposes_sources_and_scopes() {
    let c = run(&request(), &[false; 3]);
    assert_eq!(c.purposes, ValidationEvaluationPurpose::ALL);
    assert_eq!(c.components, Component::ALL);
    assert_eq!(
        c.metrics.iter().map(|m| m.metric).collect::<Vec<_>>(),
        ValidationCatalogMetric::ALL
    );
    assert_eq!(c.paired_metrics, ValidationCatalogMetric::PAIRED);
    assert_eq!(c.scopes.len(), 6);
    assert_eq!(c.scopes[0].input_sources, [0, 2]); // Window is never another main observation.
    for source_index in 0..3 {
        for product in [
            ValidationCatalogProduct::SourceEvaluation { source_index },
            ValidationCatalogProduct::SourceRawDiagnostics { source_index },
            ValidationCatalogProduct::SourceEvidenceAudit { source_index },
        ] {
            assert_eq!(c.products.iter().filter(|p| **p == product).count(), 1);
        }
        for component in Component::ALL {
            assert!(c.products.contains(&ValidationCatalogProduct::Calibration {
                source_index,
                component
            }));
        }
    }
    for scope_index in 0..6 {
        for component in Component::ALL {
            assert!(
                c.products
                    .contains(&ValidationCatalogProduct::ComponentTest {
                        scope_index,
                        component
                    })
            );
        }
        for baseline in [Component::B1, Component::B2, Component::B4, Component::B5] {
            assert!(c.products.contains(&ValidationCatalogProduct::PairedTest {
                scope_index,
                candidate: Component::B6,
                baseline
            }));
        }
        for dimension in ValidationCatalogStratum::ALL {
            assert!(
                c.products
                    .contains(&ValidationCatalogProduct::StratifiedTest {
                        scope_index,
                        dimension
                    })
            );
        }
        assert!(
            c.products
                .contains(&ValidationCatalogProduct::ScopeResult { scope_index })
        );
    }
    assert_eq!(c.products.len(), 3 * 11 + 1 + 6 * 17 + 4 + 1 + 2);
    assert_eq!(
        &c.products[c.products.len() - 2..],
        &[
            ValidationCatalogProduct::ReleaseDecision,
            ValidationCatalogProduct::Summary
        ]
    );
    let unique: BTreeSet<_> = c.products.iter().map(encoded).collect();
    assert_eq!(unique.len(), c.products.len());
}

#[test]
fn failed_sensitivity_blocks_complete_graph_even_when_main_inputs_are_published() {
    let c = run(&request(), &[false, true, false]);
    assert_eq!(c.dependency_source_indices, [0, 1, 2]);
    assert_eq!(c.failed_dependency_sources, [1]);
    assert!(c.scopes[0].failed_input_sources.is_empty());
    assert_eq!(c.scopes[3].failed_input_sources, [1]);
    assert!(!c.scopes[3].no_alternative_selected);
    assert!(c.scopes[4].no_alternative_selected);
    assert!(c.scopes[4].input_sources.is_empty());
    assert!(c.scopes[4].failed_input_sources.is_empty());
    assert_eq!(c.products, run(&request(), &[false; 3]).products);
}

#[test]
fn threshold_reuses_physical_calibration_but_keeps_independent_scope_products() {
    let c = run(&request(), &[true, false, false]);
    assert_eq!(
        c.scopes[1].scope,
        ValidationHypothesisScope::ScenarioTest {
            scenario_id: "main-1".into()
        }
    );
    assert_eq!(
        c.scopes[2].scope,
        ValidationHypothesisScope::ScenarioTest {
            scenario_id: "cutoff".into()
        }
    );
    for index in [1, 2] {
        assert_eq!(c.scopes[index].input_sources, [0]);
        assert_eq!(c.scopes[index].failed_input_sources, [0]);
        assert!(!c.scopes[index].no_alternative_selected);
    }
    assert_eq!(
        c.products
            .iter()
            .filter(|p| matches!(
                p,
                ValidationCatalogProduct::Calibration {
                    source_index: 0,
                    ..
                }
            ))
            .count(),
        8
    );
    assert_eq!(
        c.products
            .iter()
            .filter(|p| matches!(
                p,
                ValidationCatalogProduct::ComponentTest {
                    scope_index: 1 | 2,
                    ..
                }
            ))
            .count(),
        16
    );
}

#[test]
fn all_failed_sources_never_erase_products_or_create_empty_success() {
    let r = request();
    let good = run(&r, &[false; 3]);
    let failed = run(&r, &[true; 3]);
    assert_eq!(failed.failed_dependency_sources, [0, 1, 2]);
    assert_eq!(failed.scopes[0].failed_input_sources, [0, 2]);
    assert_eq!(failed.products, good.products);
    // No count is invented from the boolean facts; complete original counts remain in the inventory.
    assert!(
        serde_json::to_value(&failed)
            .unwrap()
            .get("samples")
            .is_none()
    );
    assert_ne!(content_hash(&good).unwrap(), content_hash(&failed).unwrap());
}

#[test]
fn extra_contrasts_share_only_exact_pair_scope_while_every_hypothesis_and_family_remain() {
    let mut r = request();
    let mut h = r.hypotheses.families[0].hypotheses[0].clone();
    h.hypothesis_id = "extra-one".into();
    h.scope = ValidationHypothesisScope::ScenarioTest {
        scenario_id: "cutoff".into(),
    };
    h.candidate = Component::B0Random;
    h.baseline = Component::B3;
    let mut second = h.clone();
    second.hypothesis_id = "extra-two".into();
    second.minimum_improvement = "0.0000000000000000000000000001".into();
    let mut reverse = h.clone();
    reverse.hypothesis_id = "extra-reverse".into();
    (reverse.candidate, reverse.baseline) = (reverse.baseline, reverse.candidate);
    r.hypotheses.families.push(ValidationHypothesisFamily {
        family_id: "secondary".into(),
        alpha: "0.01".into(),
        hypotheses: vec![second, reverse, h],
    });
    let c = run(&r, &[true; 3]);
    assert_eq!(c.scopes[0].contrasts.len(), 4);
    assert_eq!(c.scopes[2].contrasts.len(), 6);
    assert_eq!(
        c.products
            .iter()
            .filter(|p| matches!(p, ValidationCatalogProduct::Hypothesis { .. }))
            .count(),
        7
    );
    assert_eq!(
        c.products
            .iter()
            .filter(|p| matches!(p, ValidationCatalogProduct::HolmFamily { .. }))
            .count(),
        2
    );
    let normalized = r.normalized().unwrap();
    for p in &c.products {
        if let ValidationCatalogProduct::Hypothesis {
            family_index,
            hypothesis_index,
            scope_index,
            contrast_index,
        } = p
        {
            let h = &normalized.hypotheses.families[*family_index].hypotheses[*hypothesis_index];
            assert_eq!(c.scopes[*scope_index].scope, h.scope);
            assert_eq!(
                c.scopes[*scope_index].contrasts[*contrast_index],
                (h.candidate, h.baseline)
            );
        }
    }
    r.hypotheses.families.reverse();
    for f in &mut r.hypotheses.families {
        f.hypotheses.reverse();
    }
    assert_eq!(encoded(&run(&r, &[true; 3])), encoded(&c));
}

pub(crate) fn continuous(r: &mut ValidationProtocolRequest, event: bool) {
    r.manifest.target.response = ResearchResponse::Continuous {};
    let threshold = crate::domain::comparison_rules::ComparisonThreshold {
        comparison: crate::domain::research_request::ResearchComparison::Ge,
        threshold: "0.02".into(),
    };
    r.release.event = if event {
        ValidationEventDefinition::ContinuousEvent {
            threshold: threshold.clone(),
        }
    } else {
        ValidationEventDefinition::NotApplicable {}
    };
    r.release.primary_loss = ValidationPrimaryLoss::MeanAbsoluteError;
    for f in &mut r.hypotheses.families {
        for h in &mut f.hypotheses {
            h.loss = ValidationPrimaryLoss::MeanAbsoluteError;
        }
    }
    for scenario in &mut r.manifest.scenarios {
        if let ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } = &mut scenario.evaluation
            && let ValidationSourceSelection::RegisteredRun {
                research,
                comparison,
                ..
            } = source.as_mut()
        {
            research.target = r.manifest.target.clone();
            comparison.outcome_event = event.then(|| threshold.clone());
        }
    }
}

#[test]
fn applicability_preserves_binary_no_event_and_detector_without_claiming_fitted_models() {
    use ValidationCatalogApplicability as A;
    let binary = run(&request(), &[false; 3]);
    assert!(
        binary.metrics[..3]
            .iter()
            .all(|r| r.applicability == A::NotContinuousResponse)
    );
    assert!(
        binary.metrics[3..]
            .iter()
            .all(|r| r.applicability == A::PendingOriginalEvaluation)
    );
    for event in [false, true] {
        let mut r = request();
        continuous(&mut r, event);
        let c = run(&r, &[false; 3]);
        assert!(
            c.metrics[..3]
                .iter()
                .all(|r| r.applicability == A::PendingOriginalEvaluation)
        );
        assert!(c.metrics[3..].iter().all(|r| r.applicability
            == if event {
                A::PendingOriginalEvaluation
            } else {
                A::NoDeclaredEvent
            }));
        assert_eq!(c.products, binary.products);
    }
    let mut r = request();
    r.manifest.track = ResearchTrack::Detector;
    for scenario in &mut r.manifest.scenarios {
        if let ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } = &mut scenario.evaluation
            && let ValidationSourceSelection::RegisteredRun { research, .. } = source.as_mut()
        {
            research.track = ResearchTrack::Detector;
        }
    }
    let c = run(&r, &[false; 3]);
    assert!(!c.common_pair_applicable);
    assert_eq!(c.products, binary.products);
}

#[test]
fn original_protocol_binding_rejects_changed_seed_release_retry_or_build() {
    let r = request();
    let p = parent(&r);
    let mut equivalent = r.clone();
    equivalent.release.maximum_unknown_label_ratio = "0.10".into();
    equivalent.hypotheses.families[0].hypotheses.reverse();
    assert_eq!(
        bound_request(&r, &p).unwrap(),
        bound_request(&equivalent, &p).unwrap()
    );
    for i in 0..3 {
        let mut changed = r.clone();
        match i {
            0 => changed.random_seed = "fedcba9876543210".into(),
            1 => changed.release.maximum_unknown_label_ratio = "0.2".into(),
            _ => changed.retry.max_attempts += 1,
        }
        assert!(bound_request(&changed, &p).is_err());
    }
    let other_build = ValidationParentPlan::new(&r, &"b".repeat(64), 0, 0, &ok).unwrap();
    assert_ne!(p.content_hash(), other_build.content_hash());
    assert_eq!(
        bound_request(&r, &other_build).unwrap(),
        r.normalized().unwrap()
    );
}

#[test]
fn cancellation_and_cumulative_access_have_exact_boundaries_without_mutating_inputs() {
    let r = request().normalized().unwrap();
    let p = parent(&r);
    let original = encoded(&r);
    let parent_original = encoded(&p);
    let calls = AtomicUsize::new(0);
    let mut used = 0;
    let expected = contents(&r, &p, &[false; 3], &mut used, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    assert_eq!(used, calls.load(Ordering::SeqCst));
    let max = ValidationRules::baseline().maximum_visits;
    let mut at = max - used;
    let exact = contents(&r, &p, &[false; 3], &mut at, &ok).unwrap();
    assert_eq!(at, max);
    assert_eq!(encoded(&exact), encoded(&expected));
    assert!(contents(&r, &p, &[false; 3], &mut (max - used + 1), &ok).is_err());
    for stop in 0..used {
        let calls = AtomicUsize::new(0);
        assert!(
            contents(&r, &p, &[false; 3], &mut 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(conflict("synthetic_cancel").into())
                } else {
                    Ok(())
                }
            })
            .is_err()
        );
    }
    for count in [0, 2, 4] {
        assert!(contents(&r, &p, &vec![false; count], &mut 0, &ok).is_err());
    }
    assert_eq!(encoded(&r), original);
    assert_eq!(encoded(&p), parent_original);
}

#[test]
fn full_scenario_and_hypothesis_limits_do_not_trim_catalog_to_work_unit_limit() {
    let mut r = request();
    let template = r.manifest.scenarios[2].clone();
    for i in 0..11 {
        let mut scenario = template.clone();
        scenario.scenario_id = format!("window-{i}");
        if let ValidationScenarioKind::TrainingWindow { source, .. } = &mut scenario.evaluation
            && let ValidationSourceSelection::RegisteredRun {
                research,
                comparison,
                ..
            } = source.as_mut()
        {
            research.intent_key = format!("window-{i}-research");
            comparison.intent_key = format!("window-{i}-comparison");
        }
        r.manifest.scenarios.insert(4 + i, scenario);
    }
    let original = r.hypotheses.families[0].hypotheses[0].clone();
    for i in 4..64 {
        let mut h = original.clone();
        h.hypothesis_id = format!("extra-{i}");
        h.minimum_improvement = format!("0.{i:02}");
        r.hypotheses.families[0].hypotheses.push(h);
    }
    let c = run(&r, &[false; 14]);
    assert_eq!(c.scopes.len(), 17);
    assert_eq!(c.dependency_source_indices.len(), 14);
    assert_eq!(
        c.products
            .iter()
            .filter(|p| matches!(p, ValidationCatalogProduct::Hypothesis { .. }))
            .count(),
        64
    );
    assert_eq!(
        c.products
            .iter()
            .filter(|p| matches!(p, ValidationCatalogProduct::Calibration { .. }))
            .count(),
        14 * 8
    );
    assert!(size(&c, SCRATCH).is_ok());
    assert!(std::mem::size_of::<ValidationCatalogProduct>() * c.products.capacity() < SCRATCH);
}
