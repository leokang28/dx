//! Synthetic scalar layout/count tests confer no physical publication or failure authority.
use super::*;
use crate::application::validation_release_binding::tests::fixture;
use std::sync::atomic::{AtomicUsize, Ordering};
fn ok() -> Result<()> {
    Ok(())
}
fn request() -> ValidationProtocolRequest {
    let (release, manifest, hypotheses) = fixture();
    ValidationProtocolRequest {
        intent_key: "synthetic-inventory".into(),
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
fn inputs(samples: [Option<usize>; 3]) -> Vec<SourceBinding<'static>> {
    ["main-1", "window", "main-2"]
        .into_iter()
        .zip(samples)
        .map(|(scenario_id, samples)| SourceBinding {
            scenario_id,
            manifest_hash: "synthetic-root",
            samples,
        })
        .collect()
}
fn run(
    p: &ValidationParentPlan,
    b: &[SourceBinding<'_>],
) -> Result<(Vec<usize>, ValidationPlanningCoverage)> {
    arrange(p.scenarios(), "synthetic-root", b, &mut 0, &ok)
}
#[test]
fn mixed_results_keep_unknown_denominators_and_failed_threshold_aliases() {
    let p = parent(&request());
    let (_, c) = run(&p, &inputs([None, Some(19), Some(0)])).unwrap();
    assert_eq!(
        (
            c.actual_sources,
            c.declared_scenarios,
            c.unselected_scenarios
        ),
        (3, 5, 1)
    );
    assert_eq!(
        c.physical,
        ValidationPlanningSampleCount {
            published_samples: 19,
            failed_scopes: 1,
            total_samples: None
        }
    );
    assert_eq!(
        c.logical,
        ValidationPlanningSampleCount {
            published_samples: 19,
            failed_scopes: 2,
            total_samples: None
        }
    );
}
#[test]
fn empty_success_all_failure_and_nonzero_reused_scope_have_distinct_totals() {
    let p = parent(&request());
    let (_, zero) = run(&p, &inputs([Some(0); 3])).unwrap();
    assert_eq!(zero.physical.total_samples, Some(0));
    assert_eq!(zero.logical.total_samples, Some(0));
    let (_, failed) = run(&p, &inputs([None; 3])).unwrap();
    assert_eq!(failed.physical.failed_scopes, 3);
    assert_eq!(failed.logical.failed_scopes, 4);
    assert_eq!(failed.physical.total_samples, None);
    assert_eq!(failed.logical.total_samples, None);
    let (_, full) = run(&p, &inputs([Some(10), Some(19), Some(0)])).unwrap();
    assert_eq!(full.physical.total_samples, Some(29));
    assert_eq!(full.logical.total_samples, Some(39));
    assert_eq!(full.unselected_scenarios, 1);
}
#[test]
fn arrival_order_cannot_change_canonical_source_positions_or_counts() {
    let p = parent(&request());
    for permutation in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let b = inputs([Some(1), None, Some(3)]);
        let reordered: Vec<_> = permutation
            .iter()
            .map(|i| SourceBinding { ..b[*i] })
            .collect();
        let (order, c) = run(&p, &reordered).unwrap();
        let names: Vec<_> = order.iter().map(|i| reordered[*i].scenario_id).collect();
        assert_eq!(names, ["main-1", "window", "main-2"]);
        assert_eq!(c, run(&p, &b).unwrap().1);
    }
}
#[test]
fn missing_duplicate_extra_unknown_alias_and_changed_manifest_never_complete() {
    let p = parent(&request());
    let b = inputs([Some(0); 3]);
    for n in 0..3 {
        assert!(run(&p, &b[..n]).is_err());
    }
    for id in ["main-1", "missing", "cutoff", "alternative"] {
        let mut b = inputs([Some(0); 3]);
        b[1].scenario_id = id;
        assert!(run(&p, &b).is_err(), "{id}");
    }
    let mut b = inputs([Some(0); 3]);
    b[2].manifest_hash = "changed";
    assert!(run(&p, &b).is_err());
    let mut b = inputs([Some(0); 3]);
    b.push(SourceBinding {
        scenario_id: "extra",
        manifest_hash: "synthetic-root",
        samples: None,
    });
    assert!(run(&p, &b).is_err());
}
#[test]
fn physical_and_logical_limits_apply_independently_without_erasing_unknowns() {
    fn scenario(id: usize, binding: Binding) -> ValidationDependencyScenario {
        ValidationDependencyScenario {
            scenario_id: format!("s{id}"),
            fold_id: "fold".into(),
            binding,
        }
    }
    let scenarios: Vec<_> = (0..5)
        .map(|i| scenario(i, Binding::Actual { source_index: i }))
        .collect();
    let names: Vec<_> = scenarios.iter().map(|s| s.scenario_id.as_str()).collect();
    let mut b: Vec<_> = names
        .iter()
        .map(|id| SourceBinding {
            scenario_id: id,
            manifest_hash: "root",
            samples: Some(65_536),
        })
        .collect();
    b[4].samples = Some(0);
    let (_, at) = arrange(&scenarios, "root", &b, &mut 0, &ok).unwrap();
    assert_eq!(at.physical.total_samples, Some(262_144));
    b[4].samples = Some(1);
    assert!(arrange(&scenarios, "root", &b, &mut 0, &ok).is_err());
    b[4].samples = None;
    let (_, unknown) = arrange(&scenarios, "root", &b, &mut 0, &ok).unwrap();
    assert_eq!(unknown.physical.published_samples, 262_144);
    assert_eq!(unknown.physical.total_samples, None);
    let mut scopes = vec![scenario(0, Binding::Actual { source_index: 0 })];
    scopes.extend((1..4).map(|i| scenario(i, Binding::ReusedMain { source_index: 0 })));
    let (_, at) = arrange(&scopes, "root", &b[..1], &mut 0, &ok).unwrap();
    assert_eq!(at.logical.total_samples, Some(262_144));
    scopes.push(scenario(4, Binding::ReusedMain { source_index: 0 }));
    assert!(arrange(&scopes, "root", &b[..1], &mut 0, &ok).is_err());
    b[0].samples = Some(65_537);
    assert!(arrange(&scopes[..1], "root", &b[..1], &mut 0, &ok).is_err());
}
#[test]
fn full_parent_protocol_binds_release_seed_retry_and_build_not_only_manifest() {
    let r = request();
    let p = parent(&r);
    verify_parent(&r, &p).unwrap();
    verify_parent(&r.normalized().unwrap(), &p).unwrap();
    for case in 0..4 {
        let mut changed = r.clone();
        match case {
            0 => changed.random_seed = "1111111111111111".into(),
            1 => changed.release.maximum_calibration_error = "0.06".into(),
            2 => changed.hypotheses.families[0].alpha = "0.04".into(),
            _ => changed.retry.max_attempts += 1,
        }
        changed.validate().unwrap();
        assert_eq!(changed.manifest, r.manifest);
        assert!(verify_parent(&changed, &p).is_err());
    }
    let other = ValidationParentPlan::new(&r, &"b".repeat(64), 0, 0, &ok).unwrap();
    assert_ne!(other.protocol_hash(), p.protocol_hash());
    verify_parent(&r, &other).unwrap();
    assert_eq!(other.build_fingerprint(), "b".repeat(64));
}
#[test]
fn cumulative_visits_and_every_scalar_cancellation_boundary_reject_partial_inventory() {
    let p = parent(&request());
    let b = inputs([Some(9), None, Some(0)]);
    let mut count = 0;
    arrange(p.scenarios(), "synthetic-root", &b, &mut count, &ok).unwrap();
    let maximum = ValidationRules::baseline().maximum_visits;
    let mut exactly = maximum - count;
    arrange(p.scenarios(), "synthetic-root", &b, &mut exactly, &ok).unwrap();
    assert_eq!(exactly, maximum);
    for mut initial in [maximum - count + 1, usize::MAX] {
        assert!(arrange(p.scenarios(), "synthetic-root", &b, &mut initial, &ok).is_err());
    }
    for stop in 0..count {
        let calls = AtomicUsize::new(0);
        let error = arrange(p.scenarios(), "synthetic-root", &b, &mut 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == stop {
                Err(
                    crate::domain::error::DomainError::new("cancelled", "synthetic", "cancelled")
                        .into(),
                )
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.code(), "cancelled");
    }
    assert!(run(&p, &b).is_ok());
}
