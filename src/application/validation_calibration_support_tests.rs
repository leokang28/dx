//! Real synthetic original computations; physical Calibration authority is covered by existing PG.
use super::*;
use crate::{
    application::{
        validation_calibration::tests::{fixture, original_support_evidence},
        validation_cohorts::tests::{common, no_event},
    },
    domain::{
        error::DomainError, validation_calibration_support::ValidationCalibrationSupportDimension,
        validation_pav::ValidationPavStatus,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn limits() -> ValidationSupportThresholds {
    ValidationSupportThresholds {
        minimum_samples: 64,
        minimum_groups: 20,
        minimum_positive_samples: 16,
        minimum_negative_samples: 16,
    }
}
fn cancelled() -> super::super::error::AppError {
    DomainError::new("cancelled", "synthetic-support", "cancelled").into()
}

#[test]
fn actual_calibration_dependency_groups_do_not_become_pav_bins_or_other_stage_support() {
    let (counts, groups, fit) =
        original_support_evidence(fixture(), ValidationComponent::B0Historical);
    let original = serde_json::to_vec(&(&counts, &groups, &fit)).unwrap();
    let r = assess_original_calibration(
        &fit,
        &counts,
        &groups,
        &limits(),
        &ValidationRules::baseline(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!((counts.registered, counts.eligible_events), (81, 81));
    assert_eq!(
        (fit.groups().len(), fit.blocks().len(), groups.len()),
        (1, 1, 3)
    );
    assert_eq!(
        (
            r.eligible_samples,
            r.positive_samples,
            r.negative_samples,
            r.combined_groups
        ),
        (81, 40, 41, 3)
    );
    assert_eq!(r.fit_status, ValidationPavStatus::Fitted);
    assert_eq!(r.status, ValidationCalibrationSupportStatus::Insufficient);
    assert_eq!(r.shortfalls.len(), 1);
    assert_eq!(
        r.shortfalls[0].dimension,
        ValidationCalibrationSupportDimension::CombinedGroups
    );
    assert_eq!((r.shortfalls[0].actual, r.shortfalls[0].minimum), (3, 20));
    assert_eq!(
        serde_json::to_vec(&(&counts, &groups, &fit)).unwrap(),
        original
    );
}

#[test]
fn original_single_class_and_no_event_keep_registered_rows_and_do_not_supply_defaults() {
    for (f, event) in [(common(), true), (no_event(), false)] {
        let (counts, groups, fit) = original_support_evidence(f, ValidationComponent::B0Historical);
        let r = assess_original_calibration(
            &fit,
            &counts,
            &groups,
            &limits(),
            &ValidationRules::baseline(),
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(counts.registered, 1);
        assert_eq!(
            fit.status(),
            if event {
                ValidationPavStatus::NegativeOnly
            } else {
                ValidationPavStatus::NotApplicable
            }
        );
        assert_eq!(
            r.status,
            if event {
                ValidationCalibrationSupportStatus::Insufficient
            } else {
                ValidationCalibrationSupportStatus::NotApplicable
            }
        );
        assert_eq!(r.eligible_samples, usize::from(event));
        assert!(fit.blocks().is_empty());
        assert_eq!(r.shortfalls.len(), if event { 4 } else { 0 });
    }
}

#[test]
fn corrupt_original_counts_groups_and_each_cancellation_point_cannot_yield_a_support_result() {
    let (counts, groups, fit) =
        original_support_evidence(fixture(), ValidationComponent::B0Historical);
    let original = serde_json::to_vec(&(&counts, &groups, &fit)).unwrap();
    for variant in 0..5 {
        let mut changed = groups
            .iter()
            .map(|(id, g)| {
                (
                    id.clone(),
                    ValidationCalibrationGroupCounts {
                        samples: g.samples,
                        positive: g.positive,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        let key = changed.keys().next().unwrap().clone();
        match variant {
            0 => {
                let g = changed.remove(&key).unwrap();
                changed.insert("unknown-group".into(), g);
            }
            1 => {
                changed.get_mut(&key).unwrap().samples = 0;
            }
            2 => {
                let g = changed.get_mut(&key).unwrap();
                g.positive = g.samples + 1;
            }
            3 => {
                changed.get_mut(&key).unwrap().samples += 1;
            }
            _ => {
                changed.get_mut(&key).unwrap().positive -= 1;
            }
        }
        assert_eq!(
            assess_original_calibration(
                &fit,
                &counts,
                &changed,
                &limits(),
                &ValidationRules::baseline(),
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "context_conflict"
        );
    }
    let mut wrong = counts.clone();
    wrong.eligible_events += 1;
    assert!(
        assess_original_calibration(
            &fit,
            &wrong,
            &groups,
            &limits(),
            &ValidationRules::baseline(),
            &|| Ok(())
        )
        .is_err()
    );
    let calls = AtomicUsize::new(0);
    let expected = assess_original_calibration(
        &fit,
        &counts,
        &groups,
        &limits(),
        &ValidationRules::baseline(),
        &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
    )
    .unwrap();
    for fail_at in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            assess_original_calibration(
                &fit,
                &counts,
                &groups,
                &limits(),
                &ValidationRules::baseline(),
                &|| {
                    if at.fetch_add(1, Ordering::SeqCst) == fail_at {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                }
            )
            .unwrap_err()
            .code(),
            "cancelled"
        );
        assert_eq!(
            serde_json::to_vec(&(&counts, &groups, &fit)).unwrap(),
            original
        );
    }
    assert_eq!(
        assess_original_calibration(
            &fit,
            &counts,
            &groups,
            &limits(),
            &ValidationRules::baseline(),
            &|| Ok(())
        )
        .unwrap(),
        expected
    );
}
