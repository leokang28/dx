//! Declaration rules only. Actual catalog/calibration authority is tested by shared PG consumers.
use super::*;
use crate::application::{
    validation_manifest::ValidationScenarioKind,
    validation_product_catalog::tests::{continuous, original_scopes, request},
};
use crate::domain::error::DomainError;
use Component::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn ok() -> Result<()> {
    Ok(())
}
fn fixture() -> ValidationProtocolRequest {
    let mut r = request();
    let main = r
        .manifest
        .scenarios
        .iter()
        .filter(|s| matches!(s.evaluation, ValidationScenarioKind::Main { .. }))
        .map(|s| s.scenario_id.clone())
        .collect::<Vec<_>>();
    r.release.required_scenario_ids = main;
    r.normalized().unwrap()
}
fn run(r: &ValidationProtocolRequest, failed: &[bool]) -> Contents {
    let r = r.normalized().unwrap();
    derive(
        &r,
        &original_scopes(&r, failed),
        failed.len(),
        &mut 0,
        0,
        &ok,
    )
    .unwrap()
}
fn flags(values: &[ValidationComponentRequirement; 8], calibration: bool) -> Vec<Component> {
    values
        .iter()
        .filter(|c| {
            if calibration {
                c.calibration_required
            } else {
                c.model_required
            }
        })
        .map(|c| c.component)
        .collect()
}
fn extra(
    r: &mut ValidationProtocolRequest,
    id: &str,
    scope: &str,
    pair: (Component, Component),
    loss: ValidationPrimaryLoss,
    required: bool,
) {
    let mut h = r.hypotheses.families[0].hypotheses[0].clone();
    h.hypothesis_id = id.into();
    h.scope = ValidationHypothesisScope::ScenarioTest {
        scenario_id: scope.into(),
    };
    h.candidate = pair.0;
    h.baseline = pair.1;
    h.loss = loss;
    r.hypotheses.families[0].hypotheses.push(h);
    if required {
        r.release.required_hypothesis_ids.push(id.into());
    }
}

#[test]
fn full_inventory_keeps_optional_scopes_controls_and_all_dependency_sources() {
    let r = fixture();
    let result = run(&r, &[false; 3]);
    assert_eq!(
        result.scopes.iter().map(|s| s.required).collect::<Vec<_>>(),
        [true, true, false, false, false, true]
    );
    assert_eq!(
        result
            .sources
            .iter()
            .map(|s| s.release_required)
            .collect::<Vec<_>>(),
        [true, false, true]
    );
    assert!(
        result
            .sources
            .iter()
            .all(|s| s.complete_dependency_required)
    );
    assert_eq!(result.sources[0].scope_indices, [0, 1, 2]);
    assert_eq!(result.sources[1].scope_indices, [3]);
    assert_eq!(result.sources[2].scope_indices, [0, 5]);
    for i in [0, 2] {
        assert_eq!(
            flags(&result.sources[i].components, false),
            [B1, B2, B4, B5, B6]
        );
        assert_eq!(
            flags(&result.sources[i].components, true),
            [B1, B2, B4, B5, B6]
        );
    }
    assert!(flags(&result.sources[1].components, false).is_empty());
    assert_eq!(result.hypotheses.len(), 4);
    assert!(
        result
            .hypotheses
            .iter()
            .all(|h| h.required && h.scope_index == 0)
    );
    for s in &result.scopes {
        assert_eq!(
            s.components.iter().map(|c| c.component).collect::<Vec<_>>(),
            Component::ALL
        );
        assert_eq!(s.contrasts.len(), 4);
        assert!(
            s.contrasts
                .iter()
                .all(|c| c.required == (s.scope_index == 0))
        );
    }
}

#[test]
fn extra_required_hypotheses_promote_their_exact_scope_source_and_directed_components() {
    let mut r = fixture();
    continuous(&mut r, true);
    extra(
        &mut r,
        "extra-raw",
        "window",
        (B0Historical, B3),
        ValidationPrimaryLoss::MeanAbsoluteError,
        true,
    );
    extra(
        &mut r,
        "extra-probability",
        "window",
        (B0Random, B1),
        ValidationPrimaryLoss::LogLoss,
        true,
    );
    extra(
        &mut r,
        "extra-optional",
        "window",
        (B2, B5),
        ValidationPrimaryLoss::Brier,
        false,
    );
    let r = r.normalized().unwrap();
    let result = run(&r, &[false; 3]);
    assert!(!r.release.required_scenario_ids.contains(&"window".into()));
    assert!(result.scopes[3].required && result.sources[1].release_required);
    assert!(!result.scopes[3].primary_candidate_required);
    assert_eq!(
        flags(&result.sources[1].components, false),
        [B0Historical, B0Random, B1, B3]
    );
    assert_eq!(flags(&result.sources[1].components, true), [B0Random, B1]);
    assert_eq!(flags(&result.sources[0].components, true), [B6]);
    assert_eq!(result.scopes[3].reasons.len(), 2);
    assert!(result.scopes[3].reasons.iter().all(|r| matches!(
        r,
        ValidationScopeRequirementReason::RequiredHypothesis { .. }
    )));
    assert_eq!(result.hypotheses.len(), 7);
    let original = original_scopes(&r, &[false; 3]);
    for (flat, h) in result.hypotheses.iter().enumerate() {
        let declared = &r.hypotheses.families[h.family_index].hypotheses[h.hypothesis_index];
        assert_eq!(
            original[h.scope_index].contrasts[h.contrast_index],
            (declared.candidate, declared.baseline)
        );
        assert!(
            result.scopes[h.scope_index].contrasts[h.contrast_index]
                .hypothesis_positions
                .contains(&flat)
        );
        assert_eq!(h.required, declared.hypothesis_id != "extra-optional");
    }
    assert!(
        result.sources[1]
            .components
            .iter()
            .filter(|c| [B2, B5].contains(&c.component))
            .all(|c| !c.model_required && c.hypothesis_positions.len() == 1)
    );
}

#[test]
fn required_unselected_scope_is_not_erased_or_replaced_by_a_main_source() {
    let mut r = fixture();
    extra(
        &mut r,
        "missing-alternative",
        "alternative",
        (B3, B6),
        ValidationPrimaryLoss::Brier,
        true,
    );
    let result = run(&r, &[false; 3]);
    assert!(result.scopes[4].required);
    assert_eq!(flags(&result.scopes[4].components, false), [B3, B6]);
    assert_eq!(result.sources.len(), 3);
    assert!(result.sources.iter().all(|s| !s.scope_indices.contains(&4)));
    assert!(result.sources.iter().all(|s| {
        !s.components
            .iter()
            .find(|c| c.component == B3)
            .unwrap()
            .model_required
    }));
}

#[test]
fn threshold_reuse_and_failed_outcomes_never_change_the_declared_requirements() {
    let mut r = fixture();
    extra(
        &mut r,
        "threshold-extra",
        "cutoff",
        (B0Random, B3),
        ValidationPrimaryLoss::Brier,
        true,
    );
    let expected = run(&r, &[false; 3]);
    assert_eq!(
        flags(&expected.sources[0].components, true),
        [B0Random, B1, B2, B3, B4, B5, B6]
    );
    assert_eq!(
        flags(&expected.sources[2].components, true),
        [B1, B2, B4, B5, B6]
    );
    for failed in [[true, false, false], [false, true, false], [true; 3]] {
        assert_eq!(
            serde_json::to_vec(&run(&r, &failed)).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
    }
    let mut reordered = r.clone();
    reordered.hypotheses.families[0].hypotheses.reverse();
    reordered.release.required_hypothesis_ids.reverse();
    assert_eq!(
        serde_json::to_vec(&run(&reordered, &[false; 3])).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
}

#[test]
fn no_event_never_creates_probability_obligations_for_continuous_comparisons() {
    for event in [false, true] {
        let mut r = fixture();
        continuous(&mut r, event);
        let result = run(&r, &[false; 3]);
        for i in [0, 2] {
            assert_eq!(
                flags(&result.sources[i].components, false),
                [B1, B2, B4, B5, B6]
            );
            assert_eq!(
                flags(&result.sources[i].components, true),
                if event { vec![B6] } else { vec![] }
            );
        }
        assert!(flags(&result.sources[1].components, true).is_empty());
    }
}

#[test]
fn missing_reordered_or_invalid_original_coordinates_and_budget_cancellation_are_rejected() {
    let r = fixture();
    let original = original_scopes(&r, &[false; 3]);
    let before = content_hash(&(&r, &original)).unwrap();
    for kind in 0..5 {
        let mut bad = original_scopes(&r, &[false; 3]);
        match kind {
            0 => {
                bad.pop();
            }
            1 => bad.swap(1, 2),
            2 => bad[0].input_sources.push(0),
            3 => bad[0].input_sources.push(3),
            4 => bad[0].contrasts.clear(),
            _ => unreachable!(),
        }
        assert!(derive(&r, &bad, 3, &mut 0, 0, &ok).is_err());
    }
    let calls = AtomicUsize::new(0);
    derive(&r, &original, 3, &mut 0, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let checked = calls.load(Ordering::SeqCst);
    for limit in [0, checked / 2, checked - 1] {
        let calls = AtomicUsize::new(0);
        let error = derive(&r, &original, 3, &mut 0, 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) >= limit {
                Err(DomainError::new("cancelled", "requirements", "cancelled").into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.code(), "cancelled");
    }
    assert_eq!(
        derive(&r, &original, 3, &mut 0, usize::MAX, &ok)
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        derive(
            &r,
            &original,
            3,
            &mut ValidationRules::baseline().maximum_visits,
            0,
            &ok
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(content_hash(&(&r, &original)).unwrap(), before);
}
