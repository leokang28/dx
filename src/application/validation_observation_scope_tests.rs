//! Synthetic canonical rules; actual source authority is exercised in reused PG consumers.
use super::*;
use crate::domain::{
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchResponse},
    validation_dependency_graph::tests::facts,
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn ok() -> Result<()> {
    Ok(())
}
fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 25).unwrap()
}
fn target() -> ValidationObservationTarget {
    ValidationObservationTarget {
        horizon: 3,
        metric: ResearchMetric::Outcome {
            target: OutcomeTarget::AnalysisPriceReturn,
        },
    }
}
fn ids(values: &[usize]) -> Vec<String> {
    values.iter().map(|n| format!("{n:064x}")).collect()
}
fn scope(values: &[usize]) -> ValidationTestObservationScope {
    let keys = ids(values);
    canonical_scope(
        target(),
        keys.iter().map(|s| (day(), s.as_str())),
        keys.len(),
        0,
        &mut 0,
        &ok,
    )
    .unwrap()
}
fn compare(
    a: &ValidationTestObservationScope,
    b: &ValidationTestObservationScope,
) -> ValidationObservationOverlap {
    compare_validation_test_observations(a, b, a.visits.max(b.visits), 0, &ok).unwrap()
}
fn encoded(v: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

#[test]
fn duplicate_and_permutation_preserve_scope_but_keep_physical_denominator() {
    let a = scope(&[2, 1, 3, 2]);
    let b = scope(&[3, 2, 1]);
    assert_eq!(a.observation_scope_hash, b.observation_scope_hash);
    assert_eq!((a.physical_rows, b.physical_rows), (4, 3));
    assert_eq!(a.observations, b.observations);
    assert_eq!(
        a.observations
            .iter()
            .map(|k| k.observation_id.as_str())
            .collect::<Vec<_>>(),
        ids(&[1, 2, 3])
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    let moved = ids(&[1, 2, 3]);
    let next = canonical_scope(
        target(),
        moved
            .iter()
            .map(|s| (day().succ_opt().unwrap(), s.as_str())),
        3,
        0,
        &mut 0,
        &ok,
    )
    .unwrap();
    assert_ne!(a.observation_scope_hash, next.observation_scope_hash);
}

#[test]
fn response_threshold_direction_and_format_do_not_rename_the_underlying_target() {
    let original = ResearchTarget {
        horizon: 3,
        metric: target().metric,
        response: ResearchResponse::Continuous {},
    };
    let keys = ids(&[1, 2]);
    let a = scope(&[1, 2]);
    for response in [
        ResearchResponse::Binary {
            comparison: ResearchComparison::Ge,
            threshold: "0.5".into(),
        },
        ResearchResponse::Binary {
            comparison: ResearchComparison::Lt,
            threshold: "0.12500".into(),
        },
        ResearchResponse::Continuous {},
    ] {
        let mut changed = original.clone();
        changed.response = response;
        changed.validate().unwrap();
        let b = canonical_scope(
            (&changed).into(),
            keys.iter().map(|s| (day(), s.as_str())),
            2,
            0,
            &mut 0,
            &ok,
        )
        .unwrap();
        assert_eq!(b.observation_scope_hash, a.observation_scope_hash);
    }
    let mut changed = target();
    changed.horizon = 5;
    let b = canonical_scope(
        changed,
        keys.iter().map(|s| (day(), s.as_str())),
        2,
        0,
        &mut 0,
        &ok,
    )
    .unwrap();
    assert_ne!(a.observation_scope_hash, b.observation_scope_hash);
    assert_eq!(
        compare(&a, &b).kind,
        ValidationObservationOverlapKind::DifferentTarget
    );
}

#[test]
fn unknown_excluded_and_changed_physical_rows_keep_every_original_test_observation() {
    let mut f = facts(7, &[(5, 25, &["A"])]);
    let before = canonical_scope(target(), test_keys(&f.rows), 5, 0, &mut 0, &ok).unwrap();
    for (i, r) in f.rows.iter_mut().enumerate() {
        r.sample_id = format!("different-{i}");
        r.sample_hash = "b".repeat(64);
        r.snapshot_id = "c".repeat(64);
        r.isolation.interval.population_member = false;
        r.isolation.interval.label_hash = None;
        r.isolation.interval.actual_label_end = None;
        r.isolation.interval.label_read_as_of = None;
        r.isolation.interval.temporal_eligible = false;
        r.isolation.partition_eligible = false;
        r.dependency_eligible = false;
    }
    let after = canonical_scope(target(), test_keys(&f.rows), 5, 0, &mut 0, &ok).unwrap();
    assert_eq!(before.observation_scope_hash, after.observation_scope_hash);
    assert_eq!(after.physical_rows, 5);
    assert_eq!(after.observations.len(), 5);
}

#[test]
fn test_membership_is_separate_from_the_other_four_purposes() {
    let mut f = facts(4, &[(6, 25, &["A"])]);
    for (r, stage) in f.rows.iter_mut().zip([
        Some(ResearchStage::Train),
        Some(ResearchStage::Tune),
        Some(ResearchStage::Calibration),
        None,
        Some(ResearchStage::Test),
        Some(ResearchStage::Test),
    ]) {
        r.isolation.stage = stage;
    }
    f.rows[5].observation_id = f.rows[4].observation_id.clone();
    let result = canonical_scope(target(), test_keys(&f.rows), 2, 0, &mut 0, &ok).unwrap();
    assert_eq!(result.physical_rows, 2);
    assert_eq!(result.observations.len(), 1);
    assert_eq!(
        result.observations[0].observation_id,
        f.rows[4].observation_id
    );
}

#[test]
fn main_and_sensitivity_unions_keep_complete_physical_counts_without_inflating_unique_keys() {
    let a = scope(&[1, 2, 1]);
    let b = scope(&[2, 3]);
    let c = scope(&[3, 4, 5]);
    let mut visits = a.visits + b.visits + c.visits;
    let held = a.retained + b.retained + c.retained;
    let main = union_scope(target(), &[&a, &b], held, &mut visits, &ok).unwrap();
    let all = union_scope(
        target(),
        &[&a, &b, &c],
        held + main.retained,
        &mut visits,
        &ok,
    )
    .unwrap();
    assert_eq!((main.physical_rows, main.observations.len()), (5, 3));
    assert_eq!((all.physical_rows, all.observations.len()), (8, 5));
    assert_eq!(
        main.observation_scope_hash,
        scope(&[1, 2, 3]).observation_scope_hash
    );
    assert_eq!(
        all.observation_scope_hash,
        scope(&[1, 2, 3, 4, 5]).observation_scope_hash
    );
    let reversed = union_scope(
        target(),
        &[&c, &b, &a],
        held + main.retained + all.retained,
        &mut visits,
        &ok,
    )
    .unwrap();
    assert_eq!(encoded(&all), encoded(&reversed));
    let mut wrong = target();
    wrong.horizon = 1;
    assert!(union_scope(wrong, &[&a], held, &mut visits, &ok).is_err());
}

#[test]
fn complete_intersection_detects_partial_and_subset_reuse_beyond_one_page() {
    let a = scope(&(0..129).collect::<Vec<_>>());
    let b = scope(&(128..257).collect::<Vec<_>>());
    assert_ne!(a.observation_scope_hash, b.observation_scope_hash);
    let overlap = compare(&a, &b);
    assert_eq!(overlap.kind, ValidationObservationOverlapKind::Overlap);
    assert_eq!(overlap.shared.len(), 1);
    assert_eq!(overlap.shared[0].observation_id, format!("{:064x}", 128));
    assert_eq!(
        (overlap.left_observations, overlap.right_observations),
        (129, 129)
    );
    assert_eq!(compare(&a, &scope(&[0, 128])).shared.len(), 2);
}

#[test]
fn empty_disjoint_and_all_small_intersections_follow_an_independent_set_reference() {
    for left in 0u8..8 {
        for right in 0u8..8 {
            let l: Vec<_> = (0..3).filter(|i| left & (1 << i) != 0).collect();
            let r: Vec<_> = (0..3).filter(|i| right & (1 << i) != 0).collect();
            let a = scope(&l);
            let b = scope(&r);
            let result = compare(&a, &b);
            let expected: Vec<_> = l.iter().copied().filter(|i| r.contains(i)).collect();
            assert_eq!(
                result
                    .shared
                    .iter()
                    .map(|k| k.observation_id.clone())
                    .collect::<Vec<_>>(),
                ids(&expected)
            );
            assert_eq!(
                result.kind,
                if l.is_empty() || r.is_empty() {
                    ValidationObservationOverlapKind::EmptyScope
                } else if expected.is_empty() {
                    ValidationObservationOverlapKind::Disjoint
                } else {
                    ValidationObservationOverlapKind::Overlap
                }
            );
        }
    }
    let empty = scope(&[]);
    assert_eq!(empty.physical_rows, 0);
    assert!(empty.observations.is_empty());
}

#[test]
fn physical_limit_bad_counts_and_malformed_keys_cannot_truncate_the_scope() {
    let key = "a".repeat(64);
    let max = ValidationRules::baseline().maximum_total_samples;
    let mut visits = 0;
    let result = canonical_scope(
        target(),
        std::iter::repeat_n((day(), key.as_str()), max),
        max,
        0,
        &mut visits,
        &ok,
    )
    .unwrap();
    assert_eq!(result.physical_rows, max);
    assert_eq!(result.observations.len(), 1);
    assert!(
        canonical_scope(
            target(),
            std::iter::repeat_n((day(), key.as_str()), max + 1),
            max + 1,
            0,
            &mut 0,
            &ok
        )
        .is_err()
    );
    for (n, k) in [(0, key.as_str()), (2, key.as_str()), (1, "wrong")] {
        assert!(canonical_scope(target(), [(day(), k)], n, 0, &mut 0, &ok).is_err());
    }
    assert!(canonical_scope(target(), [], 1, 0, &mut 0, &ok).is_err());
}

#[test]
fn shared_space_and_visits_are_enforced_without_changing_scope_identity() {
    let keys = ids(&[1, 2, 3]);
    let make = |reserved, visits: &mut usize| {
        canonical_scope(
            target(),
            keys.iter().map(|s| (day(), s.as_str())),
            3,
            reserved,
            visits,
            &ok,
        )
    };
    let mut used = 0;
    let base = make(0, &mut used).unwrap();
    let max = ValidationRules::baseline().maximum_visits;
    assert!(make(0, &mut (max - used)).is_ok());
    assert!(make(0, &mut (max - used + 1)).is_err());
    let (mut low, mut high) = (0, ValidationRules::baseline().maximum_frozen_bytes);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if make(middle, &mut 0).is_ok() {
            low = middle
        } else {
            high = middle
        }
    }
    assert_eq!(
        base.observation_scope_hash,
        make(low, &mut 0).unwrap().observation_scope_hash
    );
    assert!(make(high, &mut 0).is_err());
    assert!(make(usize::MAX, &mut 0).is_err());
    assert!(compare_validation_test_observations(&base, &base, used - 1, 0, &ok).is_err());
    assert!(compare_validation_test_observations(&base, &base, max, 0, &ok).is_err());
    assert!(compare_validation_test_observations(&base, &base, used, usize::MAX, &ok).is_err());
    let later = make(8192, &mut 15).unwrap();
    assert_eq!(encoded(&base), encoded(&later));
}

#[test]
fn cancellation_at_each_small_scope_and_intersection_boundary_keeps_inputs_unchanged() {
    let keys = ids(&[1, 2, 3]);
    let a = scope(&[1, 2, 3]);
    let b = scope(&[2, 3, 4]);
    let before = encoded(&(&a, &b));
    for operation in 0..2 {
        let calls = AtomicUsize::new(0);
        let run = |check: Check<'_>| -> Result<()> {
            if operation == 0 {
                canonical_scope(
                    target(),
                    keys.iter().map(|s| (day(), s.as_str())),
                    3,
                    0,
                    &mut 0,
                    check,
                )?;
            } else {
                compare_validation_test_observations(&a, &b, a.visits.max(b.visits), 0, check)?;
            }
            Ok(())
        };
        run(&|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
        let total = calls.load(Ordering::SeqCst);
        for stop in 0..total {
            calls.store(0, Ordering::SeqCst);
            let error = run(&|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(super::super::error::AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
            assert_eq!(error.code(), "work_timeout");
            assert_eq!(before, encoded(&(&a, &b)));
        }
    }
}

#[test]
fn complete_maximum_single_source_keys_and_self_intersection_fit_the_joint_budget() {
    let keys = ids(&(0..65536).collect::<Vec<_>>());
    let held = keys.capacity() * std::mem::size_of::<String>()
        + keys.iter().map(|s| s.capacity()).sum::<usize>();
    let mut visits = 0;
    let result = canonical_scope(
        target(),
        keys.iter().map(|s| (day(), s.as_str())),
        keys.len(),
        held,
        &mut visits,
        &ok,
    )
    .unwrap();
    assert_eq!(result.observations.len(), 65536);
    assert_eq!(result.physical_rows, 65536);
    let overlap =
        compare_validation_test_observations(&result, &result, visits, held, &ok).unwrap();
    assert_eq!(overlap.kind, ValidationObservationOverlapKind::Overlap);
    assert_eq!(overlap.shared, result.observations);
    assert!(overlap.reference_visits > visits);
}
