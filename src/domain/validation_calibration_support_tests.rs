//! Explicit count boundaries, using actual PAV fits but declared synthetic dependency counts.
use super::*;
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_trigger::ComparisonTriggerPolicy,
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
    validation_pav::{ValidationPavObservation, fit_validation_pav},
};
use ValidationCalibrationSupportDimension::*;
use ValidationCalibrationSupportStatus as S;

fn limits() -> ValidationSupportThresholds {
    ValidationSupportThresholds {
        minimum_samples: 64,
        minimum_groups: 20,
        minimum_positive_samples: 16,
        minimum_negative_samples: 16,
    }
}
pub(crate) fn fit(samples: usize, positive: usize, event: bool) -> ValidationPavFit {
    let target = ResearchTarget {
        horizon: 3,
        metric: ResearchMetric::Outcome {
            target: OutcomeTarget::AnalysisPriceReturn,
        },
        response: ResearchResponse::Continuous {},
    };
    let threshold = ComparisonThreshold {
        comparison: ResearchComparison::Ge,
        threshold: "2".into(),
    };
    let policy = ComparisonTriggerPolicy::new(
        &target,
        &threshold,
        event.then_some(&threshold),
        &ComparisonRules::baseline(),
    )
    .unwrap();
    let ids = (0..samples)
        .map(|i| format!("{i:064x}"))
        .collect::<Vec<_>>();
    let rows = ids
        .iter()
        .enumerate()
        .map(|(i, id)| ValidationPavObservation {
            ordinal: i,
            sample_id: id,
            score: "0",
            positive: i < positive,
        })
        .collect::<Vec<_>>();
    fit_validation_pav(&policy, &rows, &ValidationRules::baseline(), 0, &|| {
        Ok::<(), DomainError>(())
    })
    .unwrap()
}
fn assess(
    fit: &ValidationPavFit,
    groups: usize,
    thresholds: &ValidationSupportThresholds,
) -> ValidationCalibrationSupport {
    assess_calibration_support(fit, groups, thresholds, &ValidationRules::baseline()).unwrap()
}
fn shortfalls(
    r: &ValidationCalibrationSupport,
) -> Vec<(ValidationCalibrationSupportDimension, usize, usize)> {
    r.shortfalls
        .iter()
        .map(|s| (s.dimension, s.actual, s.minimum))
        .collect()
}

#[test]
fn exact_registered_boundaries_and_each_independent_shortfall_keep_original_counts() {
    for (samples, groups, positive, expected) in [
        (64, 20, 32, None),
        (65, 21, 33, None),
        (63, 20, 31, Some((Samples, 63, 64))),
        (64, 19, 32, Some((CombinedGroups, 19, 20))),
        (64, 20, 15, Some((PositiveSamples, 15, 16))),
        (64, 20, 49, Some((NegativeSamples, 15, 16))),
        (64, 20, 16, None),
        (64, 20, 48, None),
    ] {
        let fit = fit(samples, positive, true);
        let r = assess(&fit, groups, &limits());
        assert_eq!(
            (
                r.eligible_samples,
                r.combined_groups,
                r.positive_samples,
                r.negative_samples
            ),
            (samples, groups, positive, samples - positive)
        );
        assert_eq!(r.fit_status, ValidationPavStatus::Fitted);
        assert_eq!(shortfalls(&r), expected.into_iter().collect::<Vec<_>>());
        assert_eq!(
            r.status,
            if expected.is_none() {
                S::Supported
            } else {
                S::Insufficient
            }
        );
    }
}

#[test]
fn stricter_declarations_never_fall_back_and_all_failures_have_stable_order() {
    let fit = fit(64, 32, true);
    let stricter = ValidationSupportThresholds {
        minimum_samples: 65,
        minimum_groups: 21,
        minimum_positive_samples: 33,
        minimum_negative_samples: 33,
    };
    let r = assess(&fit, 20, &stricter);
    assert_eq!(r.thresholds, stricter);
    assert_eq!(
        shortfalls(&r),
        vec![
            (Samples, 64, 65),
            (CombinedGroups, 20, 21),
            (PositiveSamples, 32, 33),
            (NegativeSamples, 32, 33)
        ]
    );
    assert_eq!(r.status, S::Insufficient);
    assert_eq!(assess(&fit, 20, &limits()).status, S::Supported);
    // Class/group minima are independent: they may exceed the declared minimum sample count.
    let mut independent = limits();
    independent.minimum_groups = 65;
    independent.minimum_positive_samples = 65;
    let r = assess(&fit, 20, &independent);
    assert_eq!(
        shortfalls(&r),
        vec![(CombinedGroups, 20, 65), (PositiveSamples, 32, 65)]
    );
}

#[test]
fn empty_each_single_class_and_undefined_event_preserve_distinct_original_status() {
    for (n, p, event, groups, status, failures) in [
        (
            0,
            0,
            true,
            0,
            ValidationPavStatus::NoEligibleSamples,
            vec![
                (Samples, 0, 64),
                (CombinedGroups, 0, 20),
                (PositiveSamples, 0, 16),
                (NegativeSamples, 0, 16),
            ],
        ),
        (
            64,
            64,
            true,
            20,
            ValidationPavStatus::PositiveOnly,
            vec![(NegativeSamples, 0, 16)],
        ),
        (
            64,
            0,
            true,
            20,
            ValidationPavStatus::NegativeOnly,
            vec![(PositiveSamples, 0, 16)],
        ),
        (0, 0, false, 0, ValidationPavStatus::NotApplicable, vec![]),
    ] {
        let fit = fit(n, p, event);
        let before = serde_json::to_vec(&fit).unwrap();
        let r = assess(&fit, groups, &limits());
        assert_eq!(r.fit_status, status);
        assert_eq!(shortfalls(&r), failures);
        assert_eq!(
            r.status,
            if event {
                S::Insufficient
            } else {
                S::NotApplicable
            }
        );
        assert!(fit.blocks().is_empty());
        assert_eq!(serde_json::to_vec(&fit).unwrap(), before);
    }
}

#[test]
fn malformed_thresholds_rules_or_dependency_counts_are_errors_not_insufficiency() {
    let nonempty = fit(64, 32, true);
    let rules = ValidationRules::baseline();
    for groups in [0, 65, usize::MAX] {
        assert!(assess_calibration_support(&nonempty, groups, &limits(), &rules).is_err());
    }
    for dimension in 0..4 {
        let mut t = limits();
        match dimension {
            0 => t.minimum_samples = 63,
            1 => t.minimum_groups = 19,
            2 => t.minimum_positive_samples = 15,
            _ => t.minimum_negative_samples = 15,
        }
        assert!(assess_calibration_support(&nonempty, 20, &t, &rules).is_err());
    }
    for dimension in 0..4 {
        let mut t = limits();
        match dimension {
            0 => t.minimum_samples = usize::MAX,
            1 => t.minimum_groups = usize::MAX,
            2 => t.minimum_positive_samples = usize::MAX,
            _ => t.minimum_negative_samples = usize::MAX,
        }
        assert!(assess_calibration_support(&nonempty, 20, &t, &rules).is_err());
    }
    let mut wrong = rules.clone();
    wrong.minimum_groups = 1;
    assert!(assess_calibration_support(&nonempty, 20, &limits(), &wrong).is_err());
    assert!(assess_calibration_support(&fit(0, 0, true), 1, &limits(), &rules).is_err());
}
