use super::*;
use crate::{
    application::{
        validation_manifest::{ValidationScenario, tests::original},
        validation_release_binding::tests::fixture as declarations,
    },
    domain::{replay::RetryPolicy, validation_scope::ValidationComponent},
};
use chrono::Duration;
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicUsize, Ordering},
};
fn ok() -> Result<()> {
    Ok(())
}
fn fixture() -> ValidationProtocolRequest {
    let (release, manifest, hypotheses) = declarations();
    ValidationProtocolRequest {
        intent_key: "synthetic-parent-plan".into(),
        protocol_version: super::super::validation_protocol::VALIDATION_PROTOCOL_VERSION.into(),
        manifest,
        hypotheses,
        release,
        random_seed: "fedcba9876543210".into(),
        rules: ValidationRules::baseline(),
        retry: RetryPolicy {
            unit_timeout_seconds: 300,
            progress_timeout_seconds: 360,
            total_timeout_seconds: 86400,
            ..Default::default()
        },
    }
}
fn source_mut(scenario: &mut ValidationScenario) -> Option<&mut ValidationSourceSelection> {
    match &mut scenario.evaluation {
        ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } => Some(source.as_mut()),
        ValidationScenarioKind::ModelVersion {
            alternative: ValidationModelAlternative::Selected { source },
            ..
        } => Some(source.as_mut()),
        _ => None,
    }
}
fn retrospective(mut request: ValidationProtocolRequest) -> ValidationProtocolRequest {
    let mut id = 1;
    for s in &mut request.manifest.scenarios {
        if let Some(source) = source_mut(s) {
            *source = original(id);
            id += 1;
        }
    }
    request
}
fn build(p: &ValidationProtocolRequest) -> ValidationParentPlan {
    ValidationParentPlan::new(p, &"d".repeat(64), 0, 0, &ok).unwrap()
}
fn keys(p: &ValidationParentPlan) -> Vec<&str> {
    let mut keys = vec![p.registration().work_key.as_str()];
    for stage in p.stages() {
        if let ValidationParentStageKind::Source { actions, .. } = &stage.work {
            keys.extend(actions.iter().map(|a| a.work_key.as_str()));
        }
    }
    keys
}

#[test]
fn registered_parent_freezes_actual_sources_and_keeps_aliases_and_unselected_scenarios() {
    let request = fixture();
    let original = serde_json::to_value(&request).unwrap();
    let p = build(&request);
    assert_eq!(
        p.protocol_hash(),
        request.content_hash(&"d".repeat(64)).unwrap()
    );
    assert_eq!(p.total_stages(), 4);
    assert_eq!(p.scenarios().len(), 5);
    assert_eq!(p.coordination_units_upper_bound(), 13);
    assert_eq!(p.statistics_unit_capacity(), 1011);
    assert_eq!(
        p.registration().kind,
        ValidationCoordinationKind::RegisterProtocol
    );
    assert!(matches!(
        p.scenarios()[1].binding,
        ValidationDependencyScenarioBinding::ReusedMain { source_index: 0 }
    ));
    assert!(matches!(
        p.scenarios()[3].binding,
        ValidationDependencyScenarioBinding::NoAlternativeSelected
    ));
    for (index, expected) in ["main-1", "window", "main-2"].iter().enumerate() {
        let stage = &p.stages()[index];
        assert_eq!(stage.ordinal, index);
        let ValidationParentStageKind::Source {
            source_index,
            scenario_id,
            coordination,
            actions,
            selection_hash,
            ..
        } = &stage.work
        else {
            panic!("source stage required")
        };
        assert_eq!(*source_index, index);
        assert_eq!(scenario_id, expected);
        assert_eq!(selection_hash.len(), 64);
        assert_eq!(
            actions.iter().map(|a| a.kind).collect::<Vec<_>>(),
            [
                ValidationCoordinationKind::EnsureResearch,
                ValidationCoordinationKind::BindResearchOutcome,
                ValidationCoordinationKind::EnsureComparison,
                ValidationCoordinationKind::BindComparisonOutcome
            ]
        );
        let ValidationSourceCoordination::RegisteredRun {
            research_intent_key,
            comparison_intent_key,
            research_build_fingerprint,
            comparison_build_fingerprint,
        } = coordination.as_ref()
        else {
            panic!("registered path required")
        };
        assert_eq!(
            research_intent_key,
            &format!("synthetic-{expected}-research")
        );
        assert_eq!(
            comparison_intent_key,
            &format!("synthetic-{expected}-comparison")
        );
        assert_eq!(research_build_fingerprint, &"a".repeat(64));
        assert_eq!(comparison_build_fingerprint, &"b".repeat(64));
    }
    assert_eq!(p.stages()[3].ordinal, 3);
    assert!(matches!(
        p.stages()[3].work,
        ValidationParentStageKind::Statistics
    ));
    assert_eq!(keys(&p).len(), 13);
    assert_eq!(keys(&p).into_iter().collect::<BTreeSet<_>>().len(), 13);
    let wire = serde_json::to_value(&p).unwrap();
    assert_eq!(
        wire["stages"][3]["work"],
        serde_json::json!({"kind":"statistics"})
    );
    assert!(wire.get("registered_samples").is_none() && wire.get("completed_units").is_none());
    assert_eq!(request.manifest.components, ValidationComponent::ALL);
    assert_eq!(serde_json::to_value(&request).unwrap(), original);
}

#[test]
fn retrospective_parent_binds_only_original_context_and_selected_alternative_keeps_its_stage() {
    let request = retrospective(fixture());
    let p = build(&request);
    assert_eq!(
        (
            p.total_stages(),
            p.coordination_units_upper_bound(),
            p.statistics_unit_capacity()
        ),
        (4, 4, 1020)
    );
    for stage in &p.stages()[..3] {
        let ValidationParentStageKind::Source {
            source_index,
            actions,
            coordination,
            ..
        } = &stage.work
        else {
            panic!("source")
        };
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0].kind,
            ValidationCoordinationKind::BindOriginalComparison
        );
        let ValidationSourceCoordination::RetrospectiveReview { comparison } =
            coordination.as_ref()
        else {
            panic!("read only mode")
        };
        let ValidationSourceSelection::RetrospectiveReview {
            comparison: expected,
        } = original((*source_index + 1) as u128)
        else {
            unreachable!()
        };
        assert_eq!(comparison, &expected);
    }
    let mut selected = request.clone();
    let ValidationScenarioKind::ModelVersion { alternative, .. } =
        &mut selected.manifest.scenarios[3].evaluation
    else {
        unreachable!()
    };
    *alternative = ValidationModelAlternative::Selected {
        source: Box::new(original(99)),
    };
    let expanded = build(&selected);
    assert_eq!(
        (
            expanded.total_stages(),
            expanded.coordination_units_upper_bound()
        ),
        (5, 5)
    );
    assert_eq!(expanded.scenarios().len(), 5);
    assert!(matches!(
        expanded.scenarios()[3].binding,
        ValidationDependencyScenarioBinding::Actual { source_index: 2 }
    ));
    assert!(matches!(
        expanded.scenarios()[4].binding,
        ValidationDependencyScenarioBinding::Actual { source_index: 3 }
    ));
    assert_ne!(p.content_hash(), expanded.content_hash());
}

#[test]
fn parent_identity_and_action_keys_bind_complete_request_and_build_but_not_execution_counters() {
    let request = fixture();
    let p = build(&request);
    let mut equivalent = request.normalized().unwrap();
    equivalent.hypotheses.families[0].alpha = "0.050000".into();
    equivalent.hypotheses.families[0].hypotheses.reverse();
    equivalent.release.required_scenario_ids.reverse();
    let same = ValidationParentPlan::new(
        &equivalent,
        &"d".repeat(64),
        p.reference_visits(),
        p.retained_bytes(),
        &ok,
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&p).unwrap(),
        serde_json::to_value(same).unwrap()
    );
    for change in 0..8 {
        let mut changed = request.clone();
        let mut fingerprint = "d".repeat(64);
        match change {
            0 => changed.intent_key.push_str("-new"),
            1 => changed.random_seed = "ffffffffffffffff".into(),
            2 => changed.retry.total_timeout_seconds -= 1,
            3 => changed.hypotheses.families[0].alpha = "0.0500000000000000000000000001".into(),
            4 => changed.release.maximum_calibration_error = "0.06".into(),
            5 => fingerprint = "e".repeat(64),
            6 => {
                let ValidationSourceSelection::RegisteredRun { research, .. } =
                    source_mut(&mut changed.manifest.scenarios[0]).unwrap()
                else {
                    unreachable!()
                };
                research.intent_key.push_str("-new");
            }
            _ => {
                let ValidationSourceSelection::RegisteredRun {
                    comparison_build_fingerprint,
                    ..
                } = source_mut(&mut changed.manifest.scenarios[0]).unwrap()
                else {
                    unreachable!()
                };
                *comparison_build_fingerprint = "e".repeat(64);
            }
        }
        let other = ValidationParentPlan::new(&changed, &fingerprint, 0, 0, &ok).unwrap();
        assert_eq!(p.total_stages(), other.total_stages());
        assert_ne!(p.content_hash(), other.content_hash());
        assert!(keys(&p).iter().zip(keys(&other)).all(|(a, b)| *a != b));
    }
}

fn maximum_sources() -> ValidationProtocolRequest {
    let mut p = fixture();
    let template = p.manifest.scenarios[2].clone();
    p.manifest
        .scenarios
        .retain(|s| matches!(s.evaluation, ValidationScenarioKind::Main { .. }));
    let mut windows = Vec::new();
    for i in 0..14 {
        let mut window = template.clone();
        window.scenario_id = format!("window-{i:02}");
        let ValidationScenarioKind::TrainingWindow {
            partitions, source, ..
        } = &mut window.evaluation
        else {
            unreachable!()
        };
        partitions.train.start -= Duration::days(i + 1);
        let ValidationSourceSelection::RegisteredRun {
            research,
            comparison,
            ..
        } = source.as_mut()
        else {
            unreachable!()
        };
        research.partitions = partitions.clone();
        research.intent_key = format!("synthetic-window-{i:02}-research");
        comparison.intent_key = format!("synthetic-window-{i:02}-comparison");
        windows.push(window);
    }
    p.manifest.scenarios.splice(1..1, windows);
    p.release.required_scenario_ids = p
        .manifest
        .scenarios
        .iter()
        .map(|s| s.scenario_id.clone())
        .collect();
    p
}

#[test]
fn all_sixteen_actual_sources_share_one_coordination_and_statistical_budget() {
    let request = maximum_sources();
    let p = build(&request);
    assert_eq!(request.manifest.scenarios.len(), 16);
    assert_eq!(p.total_stages(), 17);
    assert_eq!(p.coordination_units_upper_bound(), 65);
    assert_eq!(p.statistics_unit_capacity(), 959);
    assert_eq!(keys(&p).into_iter().collect::<BTreeSet<_>>().len(), 65);
    for p in [p, build(&retrospective(request.clone())), build(&fixture())] {
        assert_eq!(
            p.check_statistics_capacity(p.statistics_unit_capacity())
                .unwrap(),
            1024
        );
        assert_eq!(
            p.check_statistics_capacity(1).unwrap(),
            p.coordination_units_upper_bound() + 1
        );
        for count in [p.statistics_unit_capacity() + 1, usize::MAX] {
            assert_eq!(
                p.check_statistics_capacity(count).unwrap_err().code(),
                "capacity_exceeded"
            );
        }
        assert_eq!(
            p.check_statistics_capacity(0).unwrap_err().code(),
            "context_conflict"
        );
        if p.coordination_units_upper_bound() > p.total_stages() {
            assert!(
                p.check_statistics_capacity(1024 - p.total_stages())
                    .is_err()
            );
        } else {
            // A read-only source happens to have one binding action per stage.
            assert_eq!(
                p.check_statistics_capacity(1024 - p.total_stages())
                    .unwrap(),
                1024
            );
        }
    }
    let mut too_many = request;
    let mut extra = too_many.manifest.scenarios[1].clone();
    extra.scenario_id = "overflow-window".into();
    if let Some(ValidationSourceSelection::RegisteredRun {
        research,
        comparison,
        ..
    }) = source_mut(&mut extra)
    {
        research.intent_key = "overflow-research".into();
        comparison.intent_key = "overflow-comparison".into();
    }
    too_many.manifest.scenarios.insert(1, extra);
    too_many
        .release
        .required_scenario_ids
        .push("overflow-window".into());
    assert_eq!(
        ValidationParentPlan::new(&too_many, &"d".repeat(64), 0, 0, &ok)
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}

#[test]
fn changed_shared_source_layout_and_invalid_declarations_cannot_create_partial_stages() {
    let request = fixture();
    for change in 0..4 {
        let mut p = request.clone();
        match change {
            0 => p.manifest.scenarios.swap(0, 1),
            1 => *source_mut(&mut p.manifest.scenarios[0]).unwrap() = original(7),
            2 => p.manifest.components.swap(0, 1),
            _ => p.rules.maximum_work_units = 2048,
        }
        assert!(ValidationParentPlan::new(&p, &"d".repeat(64), 0, 0, &ok).is_err());
    }
    for bad in ["", "not-a-build"] {
        assert!(ValidationParentPlan::new(&request, bad, 0, 0, &ok).is_err());
    }
    let mut big = request;
    big.intent_key = "x".repeat(ValidationRules::baseline().maximum_request_bytes + 1);
    assert_eq!(
        ValidationParentPlan::new(&big, &"d".repeat(64), 0, 0, &ok)
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}

#[test]
fn cancellation_at_each_parent_planning_boundary_preserves_the_original_declaration() {
    let p = fixture();
    let before = serde_json::to_value(&p).unwrap();
    let calls = AtomicUsize::new(0);
    let full = ValidationParentPlan::new(&p, &"d".repeat(64), 0, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        ok()
    })
    .unwrap();
    for failure in 0..calls.load(Ordering::SeqCst) {
        let n = AtomicUsize::new(0);
        let error = ValidationParentPlan::new(&p, &"d".repeat(64), 0, 0, &|| {
            if n.fetch_add(1, Ordering::SeqCst) == failure {
                Err(DomainError::new("cancelled", "parent_plan", "synthetic boundary").into())
            } else {
                ok()
            }
        })
        .unwrap_err();
        assert_eq!(error.code(), "cancelled");
        assert_eq!(serde_json::to_value(&p).unwrap(), before);
    }
    assert_eq!(build(&p).content_hash(), full.content_hash());
}

#[test]
fn cumulative_visits_and_shared_bytes_preserve_exact_limits_and_stable_identity() {
    let p = fixture();
    let complete = build(&p);
    let maximum = ValidationRules::baseline().maximum_visits;
    let exact = ValidationParentPlan::new(
        &p,
        &"d".repeat(64),
        maximum - complete.reference_visits(),
        0,
        &ok,
    )
    .unwrap();
    assert_eq!(exact.reference_visits(), maximum);
    assert_eq!(exact.content_hash(), complete.content_hash());
    assert_eq!(
        ValidationParentPlan::new(
            &p,
            &"d".repeat(64),
            maximum - complete.reference_visits() + 1,
            0,
            &ok
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        ValidationParentPlan::new(&p, &"d".repeat(64), usize::MAX, 0, &ok)
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        ValidationParentPlan::new(&p, &"d".repeat(64), 0, usize::MAX, &ok)
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let mut low = 0;
    let mut high = ValidationRules::baseline().maximum_frozen_bytes;
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        match ValidationParentPlan::new(&p, &"d".repeat(64), 0, mid, &ok) {
            Ok(v) => {
                assert_eq!(v.content_hash(), complete.content_hash());
                low = mid;
            }
            Err(e) => {
                assert_eq!(e.code(), "capacity_exceeded");
                high = mid - 1;
            }
        }
    }
    assert!(low > 0);
    assert!(ValidationParentPlan::new(&p, &"d".repeat(64), 0, low, &ok).is_ok());
    assert_eq!(
        ValidationParentPlan::new(&p, &"d".repeat(64), 0, low + 1, &ok)
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        serde_json::to_value(exact).unwrap(),
        serde_json::to_value(complete).unwrap()
    );
}
