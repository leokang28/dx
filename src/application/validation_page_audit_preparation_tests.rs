use super::{selection::*, *};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn a_page_crossing_original_days_keeps_order_and_zero_days_do_not_invent_rows() {
    let counts = [0, 127, 0, 2, 3, 0];
    assert_eq!(
        day_ranges(&counts, 0, 128, 132, &|| Ok(())).unwrap(),
        vec![
            DayRange {
                day: 1,
                first: 0,
                end: 127
            },
            DayRange {
                day: 3,
                first: 127,
                end: 128
            },
        ]
    );
    assert_eq!(
        day_ranges(&counts, 128, 4, 132, &|| Ok(())).unwrap(),
        vec![
            DayRange {
                day: 3,
                first: 0,
                end: 1
            },
            DayRange {
                day: 4,
                first: 1,
                end: 4
            },
        ]
    );
}

#[test]
fn selected_page_does_not_hide_incomplete_days_or_invalid_total_ranges() {
    for (counts, first, rows, total) in [
        (vec![2, 2], 0, 2, 5),
        (vec![2, 4], 0, 2, 5),
        (vec![usize::MAX, 1], 0, 1, 5),
        (vec![0], 0, 0, 0),
        (vec![3], 2, 2, 3),
        (vec![130], 0, 129, 130),
        (vec![3], usize::MAX, 1, 3),
    ] {
        assert_eq!(
            day_ranges(&counts, first, rows, total, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}

#[test]
fn all_declared_contrasts_preserve_direction_and_scope_without_stratum_duplicates() {
    use ValidationComponent::*;
    let scopes = BTreeSet::from([0, 2]);
    let pairs = declared_pairs(
        &scopes,
        [
            (0, (B6, B1)),
            (0, (B6, B1)),
            (2, (B6, B1)),
            (2, (B0Historical, B0Random)),
            (2, (B1, B6)),
            (1, (B6, B2)),
        ],
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(pairs.len(), 3);
    assert_eq!(pairs[&(B6, B1)], vec![0, 2]);
    assert_eq!(pairs[&(B1, B6)], vec![2]);
    assert_eq!(pairs[&(B0Historical, B0Random)], vec![2]);
    assert!(declared_pairs(&scopes, [(0, (B1, B1))], &|| Ok(())).is_err());
    assert!(declared_pairs(&scopes, [(1, (B6, B1))], &|| Ok(())).is_err());
}

#[test]
fn late_cancellation_cannot_return_a_partial_day_or_pair_inventory() {
    let calls = AtomicUsize::new(0);
    let check = || {
        if calls.fetch_add(1, Ordering::SeqCst) == 2 {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    assert_eq!(
        day_ranges(&[1, 1], 0, 1, 2, &check).unwrap_err().code(),
        "work_timeout"
    );
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        declared_pairs(
            &BTreeSet::from([0]),
            [
                (0, (ValidationComponent::B6, ValidationComponent::B1)),
                (0, (ValidationComponent::B6, ValidationComponent::B2)),
            ],
            &check
        )
        .unwrap_err()
        .code(),
        "work_timeout"
    );
}

#[test]
fn actual_source_scopes_keep_main_reuse_and_alternatives_separate() {
    use crate::application::{
        validation_parent_plan::ValidationParentPlan, validation_product_catalog::tests::request,
    };
    let request = request().normalized().unwrap();
    let parent = ValidationParentPlan::new(&request, &"a".repeat(64), 0, 0, &|| Ok(())).unwrap();
    let scenarios = parent.scenarios();
    assert_eq!(
        scenarios
            .iter()
            .map(|s| s.scenario_id.as_str())
            .collect::<Vec<_>>(),
        ["main-1", "cutoff", "window", "alternative", "main-2"]
    );
    assert_eq!(
        source_scopes(&request, scenarios, 0, &|| Ok(())).unwrap(),
        BTreeSet::from([0, 1, 2])
    );
    assert_eq!(
        source_scopes(&request, scenarios, 1, &|| Ok(())).unwrap(),
        BTreeSet::from([3])
    );
    assert_eq!(
        source_scopes(&request, scenarios, 2, &|| Ok(())).unwrap(),
        BTreeSet::from([0, 5])
    );
    assert!(source_scopes(&request, scenarios, 3, &|| Ok(())).is_err());
    assert!(source_scopes(&request, &scenarios[..4], 0, &|| Ok(())).is_err());
    let mut mismatched = scenarios.to_vec();
    mismatched.swap(1, 2);
    assert!(source_scopes(&request, &mismatched, 0, &|| Ok(())).is_err());
}
