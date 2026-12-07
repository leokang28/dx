use super::*;
use crate::domain::{
    outcome_access::OutcomeTarget,
    research_request::{FrozenPoolMetric, ResearchComparison, ResearchMetric},
};
use ValidationContinuousStatus as S;

fn target() -> ResearchTarget {
    ResearchTarget {
        horizon: 3,
        metric: ResearchMetric::Outcome {
            target: OutcomeTarget::AnalysisPriceReturn,
        },
        response: ResearchResponse::Continuous {},
    }
}
fn label(value: &str) -> ResearchLabelValue {
    ResearchLabelValue::Continuous {
        value: value.into(),
    }
}
fn accumulator() -> ValidationContinuousAccumulator {
    ValidationContinuousAccumulator::new(&target(), &ValidationRules::baseline()).unwrap()
}
fn values(pairs: &[(&str, &str)]) -> ValidationContinuousMetrics {
    let mut acc = accumulator();
    for (i, (p, y)) in pairs.iter().enumerate() {
        acc.observe(i, p, &label(y)).unwrap();
    }
    acc.finish()
}
fn means(result: &ValidationContinuousMetrics) -> [Option<&str>; 3] {
    [
        result.absolute_error().mean.as_deref(),
        result.squared_error().mean.as_deref(),
        result.bias().mean.as_deref(),
    ]
}

#[test]
fn signed_zero_positive_errors_have_independent_hand_computed_sums_and_units() {
    let result = values(&[("1", "0"), ("2", "4"), ("5", "2"), ("-1", "-1")]);
    assert_eq!(means(&result), [Some("1.5"), Some("3.5"), Some("0.5")]);
    for (metric, total) in [
        (result.absolute_error(), "6"),
        (result.squared_error(), "14"),
        (result.bias(), "2"),
    ] {
        assert_eq!(metric.sum.as_deref(), Some(total));
        assert_eq!(metric.status, S::Scored);
        assert_eq!(
            (
                metric.eligible_samples,
                metric.computed_samples,
                metric.failed_samples
            ),
            (4, 4, 0)
        );
        assert!(metric.first_row_failure.is_none() && metric.aggregate_failure.is_none());
    }
    assert_eq!(
        result.absolute_error().unit,
        ValidationContinuousUnit::OriginalResponse
    );
    assert_eq!(
        result.bias().unit,
        ValidationContinuousUnit::OriginalResponse
    );
    assert_eq!(
        result.squared_error().unit,
        ValidationContinuousUnit::SquaredOriginalResponse
    );
    assert_eq!(result.target(), &target());
}

#[test]
fn empty_valid_zero_and_binary_not_applicable_remain_distinct() {
    let empty = values(&[]);
    assert_eq!(empty.eligible_samples(), 0);
    assert_eq!(means(&empty), [None; 3]);
    assert_eq!(empty.absolute_error().status, S::NoEligibleSamples);
    let zero = values(&[("-2.5", "-2.5")]);
    assert_eq!(means(&zero), [Some("0"); 3]);
    assert_eq!(zero.absolute_error().status, S::Scored);
    let mut binary = target();
    binary.response = ResearchResponse::Binary {
        comparison: ResearchComparison::Ge,
        threshold: "0.50".into(),
    };
    let mut acc =
        ValidationContinuousAccumulator::new(&binary, &ValidationRules::baseline()).unwrap();
    assert_eq!(acc.finish().absolute_error().status, S::NotApplicable);
    acc.observe(
        0,
        "0.75",
        &ResearchLabelValue::Binary {
            measurement: "-5".into(),
            positive: false,
        },
    )
    .unwrap();
    let result = acc.finish();
    assert_eq!(means(&result), [None; 3]);
    assert_eq!(result.eligible_samples(), 1);
    for metric in [
        result.absolute_error(),
        result.squared_error(),
        result.bias(),
    ] {
        assert_eq!(metric.status, S::NotApplicable);
        assert_eq!((metric.computed_samples, metric.failed_samples), (0, 0));
    }
    assert_eq!(
        result.target().response,
        ResearchResponse::Binary {
            comparison: ResearchComparison::Ge,
            threshold: "0.5".into()
        }
    );
}

#[test]
fn complete_sum_is_divided_once_with_exact_thirds_and_negative_bias() {
    let result = values(&[("-1", "0"), ("0", "0"), ("0", "0")]);
    assert_eq!(
        means(&result),
        [
            Some("0.333333333333"),
            Some("0.333333333333"),
            Some("-0.333333333333")
        ]
    );
    // Averaging the mean of a two-row page and a one-row page would incorrectly give 0.25.
    assert_eq!(result.absolute_error().sum.as_deref(), Some("1"));
}

#[test]
fn row_ties_are_even_and_the_square_uses_the_unrounded_difference() {
    for (prediction, expected) in [
        ("0.0000000000005", ["0", "0", "0"]),
        ("-0.0000000000005", ["0", "0", "0"]),
        ("0.0000000000015", ["0.000000000002", "0", "0.000000000002"]),
        (
            "-0.0000000000015",
            ["0.000000000002", "0", "-0.000000000002"],
        ),
        ("0.7000000000005", ["0.7", "0.490000000001", "0.7"]),
        ("1.0000000000005", ["1", "1.000000000001", "1"]),
    ] {
        let actual = values(&[(prediction, "0")]);
        assert_eq!(means(&actual), expected.map(Some), "{prediction}");
    }
    // Quantization is per observation, not postponed until a differently partitioned page sum.
    let result = values(&[("0.0000000000005", "0"), ("0.0000000000015", "0")]);
    assert_eq!(
        result.absolute_error().sum.as_deref(),
        Some("0.000000000002")
    );
    assert_eq!(
        result.absolute_error().mean.as_deref(),
        Some("0.000000000001")
    );
}

#[test]
fn square_overflow_and_unrepresentable_tiny_products_do_not_erase_other_metrics() {
    for (prediction, other) in [
        (
            "79228162514264337593543950335",
            "79228162514264337593543950335",
        ),
        ("0.000000000000001", "0"),
    ] {
        let result = values(&[(prediction, "0")]);
        assert_eq!(means(&result), [Some(other), None, Some(other)]);
        let squared = result.squared_error();
        assert_eq!(squared.status, S::NumericalFailure);
        assert_eq!(
            (
                squared.eligible_samples,
                squared.computed_samples,
                squared.failed_samples
            ),
            (1, 0, 1)
        );
        let failed = squared.first_row_failure.as_ref().unwrap();
        assert_eq!(failed.ordinal, Some(0));
        assert_eq!(failed.error.code, "numerical_failure");
        assert!(squared.aggregate_failure.is_none() && squared.sum.is_none());
    }
}

#[test]
fn exact_difference_failure_keeps_later_success_and_the_full_failed_denominator() {
    let mut acc = accumulator();
    acc.observe(3, "79228162514264337593543950335", &label("-1"))
        .unwrap();
    acc.observe(5, "2", &label("1")).unwrap();
    let result = acc.finish();
    for metric in [
        result.absolute_error(),
        result.squared_error(),
        result.bias(),
    ] {
        assert_eq!(metric.status, S::NumericalFailure);
        assert_eq!(
            (
                metric.eligible_samples,
                metric.computed_samples,
                metric.failed_samples
            ),
            (2, 1, 1)
        );
        assert_eq!(metric.first_row_failure.as_ref().unwrap().ordinal, Some(3));
        assert!(metric.mean.is_none() && metric.sum.is_none());
    }
    let precision_loss = values(&[("79228162514264337593543950335", "0.1")]);
    assert_eq!(precision_loss.bias().status, S::NumericalFailure);
}

#[test]
fn cumulative_overflow_is_separate_from_row_failure_and_does_not_destroy_valid_bias() {
    let result = values(&[
        ("79228162514264337593543950335", "0"),
        ("-79228162514264337593543950335", "0"),
    ]);
    let absolute = result.absolute_error();
    assert_eq!(absolute.status, S::NumericalFailure);
    assert_eq!((absolute.computed_samples, absolute.failed_samples), (2, 0));
    assert!(absolute.first_row_failure.is_none() && absolute.mean.is_none());
    assert_eq!(
        absolute.aggregate_failure.as_ref().unwrap().ordinal,
        Some(1)
    );
    assert_eq!(result.squared_error().failed_samples, 2);
    assert_eq!(result.bias().status, S::Scored);
    assert_eq!(result.bias().mean.as_deref(), Some("0"));
}

#[test]
fn malformed_mixed_and_duplicate_inputs_do_not_advance_numeric_state() {
    let mut acc = accumulator();
    acc.observe(2, "2", &label("1")).unwrap();
    let before = serde_json::to_vec(&acc.finish()).unwrap();
    for (ordinal, prediction, response) in [
        (3, "NaN", label("1")),
        (3, "1e2", label("1")),
        (3, "1", label("0.00000000000000000000000000001")),
        (
            3,
            "1",
            ResearchLabelValue::Binary {
                measurement: "1".into(),
                positive: true,
            },
        ),
        (2, "1", label("1")),
        (1, "1", label("1")),
    ] {
        assert!(acc.observe(ordinal, prediction, &response).is_err());
        assert_eq!(serde_json::to_vec(&acc.finish()).unwrap(), before);
    }
    acc.observe(3, "0", &label("1")).unwrap();
    assert_eq!(means(&acc.finish()), [Some("1"), Some("1"), Some("0")]);
    let mut wrong = target();
    wrong.horizon = 2;
    assert!(ValidationContinuousAccumulator::new(&wrong, &ValidationRules::baseline()).is_err());
    let mut rules = ValidationRules::baseline();
    rules.decimal_places = 11;
    assert!(ValidationContinuousAccumulator::new(&target(), &rules).is_err());
}

#[test]
fn original_target_variants_remain_explicit_without_conversion_or_relabeling() {
    let metrics = OutcomeTarget::ALL
        .into_iter()
        .map(|target| ResearchMetric::Outcome { target })
        .chain(
            [
                FrozenPoolMetric::ActivityRate,
                FrozenPoolMetric::ContinuousActiveRate,
                FrozenPoolMetric::MeanResidual,
            ]
            .map(|metric| ResearchMetric::FrozenPool { metric }),
        );
    for metric in metrics {
        let mut original = target();
        original.metric = metric;
        let mut acc =
            ValidationContinuousAccumulator::new(&original, &ValidationRules::baseline()).unwrap();
        acc.observe(0, "0.25", &label("0.5")).unwrap();
        let result = acc.finish();
        assert_eq!(result.target(), &original);
        assert_eq!(
            means(&result),
            [Some("0.25"), Some("0.0625"), Some("-0.25")]
        );
    }
}

#[test]
fn original_order_and_scalar_state_are_independent_of_page_boundaries_and_bounded() {
    let rows = [
        ("1", "0"),
        ("2", "1"),
        ("-1", "2"),
        ("0.7", "0"),
        ("0", "0"),
    ];
    let expected = values(&rows);
    for size in [1, 2, 3, 5] {
        let mut acc = accumulator();
        let mut ordinal = 0;
        for chunk in rows.chunks(size) {
            for (p, y) in chunk {
                acc.observe(ordinal, p, &label(y)).unwrap();
                ordinal += 1;
            }
        }
        assert_eq!(acc.finish(), expected);
    }
    let mut acc = accumulator();
    let last = ValidationRules::baseline().maximum_total_samples - 1;
    acc.observe(last, "1", &label("0")).unwrap();
    let before = acc.finish();
    assert_eq!(
        acc.observe(last + 1, "1", &label("0")).unwrap_err().code,
        "capacity_exceeded"
    );
    assert_eq!(acc.finish(), before);
}
