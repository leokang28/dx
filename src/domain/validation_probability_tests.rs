use super::*;
use ValidationProbabilityRowStatus as R;
use ValidationProbabilityStatus as S;
use serde::Deserialize;
use std::cell::Cell;

fn check() -> Result<()> {
    Ok(())
}
fn accumulator(event: bool) -> ValidationProbabilityAccumulator {
    ValidationProbabilityAccumulator::new(event, &ValidationRules::baseline(), &check).unwrap()
}
fn finite(value: &Option<ValidationProbabilityLoss>) -> Option<&str> {
    match value {
        Some(ValidationProbabilityLoss::Finite { value }) => Some(value),
        _ => None,
    }
}
fn score(p: &str, y: bool) -> ValidationProbabilityRow {
    accumulator(true)
        .observe(0, Some(p), Some(y), &check)
        .unwrap()
}

#[test]
fn scoring_matches_independent_exact_brier_and_high_precision_logarithms() {
    #[derive(Deserialize)]
    struct Case {
        probability: String,
        positive: bool,
        brier: Option<String>,
        log_loss: Option<String>,
        infinite: bool,
        log_ambiguous: bool,
    }
    #[derive(Deserialize)]
    struct Reference {
        cases: Vec<Case>,
    }
    let reference: Reference = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_probability_reference.json"
    ))
    .unwrap();
    let mut acc = accumulator(true);
    for (ordinal, c) in reference.cases.iter().enumerate() {
        let row = acc
            .observe(ordinal, Some(&c.probability), Some(c.positive), &check)
            .unwrap();
        assert_eq!(row.status, R::Evaluated);
        assert_eq!(
            finite(&row.brier),
            c.brier.as_deref(),
            "{} {}",
            c.probability,
            c.positive
        );
        if c.brier.is_none() {
            assert!(matches!(
                row.brier,
                Some(ValidationProbabilityLoss::NumericalFailure { .. })
            ));
        }
        if c.infinite {
            assert_eq!(
                row.log_loss,
                Some(ValidationProbabilityLoss::PositiveInfinity)
            );
            assert!(row.logarithm.is_none());
        } else if c.log_ambiguous {
            assert!(matches!(
                row.log_loss,
                Some(ValidationProbabilityLoss::NumericalFailure { .. })
            ));
            let log = row.logarithm.unwrap();
            assert!(log.value.is_none());
            assert_eq!(log.terms, 256);
        } else {
            assert_eq!(
                finite(&row.log_loss),
                c.log_loss.as_deref(),
                "{} {}",
                c.probability,
                c.positive
            );
        }
    }
    let result = acc.finish();
    assert_eq!(result.counts.eligible_samples, reference.cases.len());
    for metric in [&result.brier, &result.log_loss] {
        assert_eq!(
            metric.finite_samples + metric.infinite_samples + metric.failed_samples,
            reference.cases.len()
        );
    }
}

#[test]
fn positive_negative_and_boundary_losses_have_the_expected_direction_and_identity() {
    for (p, y) in [("0", false), ("1", true)] {
        let row = score(p, y);
        assert_eq!(finite(&row.brier), Some("0"));
        assert_eq!(finite(&row.log_loss), Some("0"));
    }
    for (p, y) in [("0", true), ("1", false)] {
        let row = score(p, y);
        assert_eq!(finite(&row.brier), Some("1"));
        assert_eq!(
            row.log_loss,
            Some(ValidationProbabilityLoss::PositiveInfinity)
        );
    }
    let negative = score("0.25", false);
    let positive = score("0.75", true);
    assert_eq!(negative.brier, positive.brier);
    assert_eq!(negative.log_loss, positive.log_loss);
    assert_eq!(negative.probability.as_deref(), Some("0.25"));
    assert_eq!(negative.logarithm.unwrap().probability, "0.75");
    assert_eq!(finite(&score("0.25", true).brier), Some("0.5625"));
    assert_eq!(finite(&score("0.25", true).log_loss), Some("1.38629436112"));
    let equivalent = score("0.250000000000", false);
    assert_eq!(equivalent.brier, negative.brier);
    assert_eq!(equivalent.log_loss, negative.log_loss);
    assert_eq!(equivalent.probability.as_deref(), Some("0.25"));
}

#[test]
fn hand_computed_complete_sum_and_mean_use_each_original_row_once() {
    let mut acc = accumulator(true);
    for (i, (p, y)) in [("0.25", false), ("0.75", true), ("0.5", true)]
        .into_iter()
        .enumerate()
    {
        acc.observe(i, Some(p), Some(y), &check).unwrap();
    }
    let result = acc.finish();
    assert_eq!(result.brier.unit, ValidationProbabilityUnit::Dimensionless);
    assert_eq!(result.log_loss.unit, ValidationProbabilityUnit::Nats);
    assert_eq!(
        (result.brier.sum.as_deref(), result.brier.mean.as_deref()),
        (Some("0.375"), Some("0.125"))
    );
    assert_eq!(
        (
            result.log_loss.sum.as_deref(),
            result.log_loss.mean.as_deref()
        ),
        (Some("1.268511325464"), Some("0.422837108488"))
    );
    assert_eq!(
        (
            result.counts.eligible_positive,
            result.counts.eligible_negative
        ),
        (2, 1)
    );
    for m in [&result.brier, &result.log_loss] {
        assert_eq!(m.status, S::Scored);
        assert_eq!(
            (m.eligible_samples, m.finite_samples, m.failed_samples),
            (3, 3, 0)
        );
    }
}

#[test]
fn squaring_precedes_row_rounding_and_final_mean_has_its_own_ties_even_boundary() {
    assert_eq!(
        finite(&score("0.7000000000005", false).brier),
        Some("0.490000000001")
    );
    for (ps, expected) in [
        (["0.0000007", "0.0000008"], "0"),
        (["0.000001", "0.000001414214"], "0.000000000002"),
    ] {
        let mut acc = accumulator(true);
        for (i, p) in ps.into_iter().enumerate() {
            acc.observe(i, Some(p), Some(false), &check).unwrap();
        }
        assert_eq!(acc.finish().brier.mean.as_deref(), Some(expected));
    }
    // The first pair's exact unquantized mean is5.65e-13; rounding only after averaging would give1e-12.
}

#[test]
fn all_missing_combinations_keep_overlapping_counts_and_defined_denominator() {
    let mut acc = accumulator(true);
    let rows = [
        (Some("0.25"), Some(false)),
        (Some("0.75"), Some(true)),
        (None, Some(true)),
        (Some("0.5"), None),
        (None, None),
        (Some("0"), Some(false)),
    ];
    let expected = [
        R::Evaluated,
        R::Evaluated,
        R::MissingProbability,
        R::UnknownEvent,
        R::MissingProbabilityAndUnknownEvent,
        R::Evaluated,
    ];
    for (i, ((p, y), status)) in rows.into_iter().zip(expected).enumerate() {
        let row = acc.observe(i, p, y, &check).unwrap();
        assert_eq!(row.status, status);
        if p.is_none() || y.is_none() {
            assert!(row.brier.is_none() && row.log_loss.is_none() && row.logarithm.is_none());
        }
    }
    let r = acc.finish();
    let c = r.counts;
    assert_eq!(
        (
            c.registered_samples,
            c.known_events,
            c.unknown_events,
            c.probabilities,
            c.missing_probabilities
        ),
        (6, 4, 2, 4, 2)
    );
    assert_eq!(
        (c.eligible_samples, c.eligible_positive, c.eligible_negative),
        (3, 1, 2)
    );
    assert_eq!(r.brier.mean.as_deref(), Some("0.041666666667"));
    assert_eq!(
        (r.brier.eligible_samples, r.log_loss.eligible_samples),
        (3, 3)
    );
}

#[test]
fn empty_undefined_missing_and_zero_are_distinct_without_fabricated_probabilities() {
    let mut acc = accumulator(true);
    assert_eq!(acc.finish().brier.status, S::NoSamples);
    acc.observe(0, None, Some(true), &check).unwrap();
    assert_eq!(acc.finish().brier.status, S::NoProbabilities);
    acc.observe(1, Some("0.5"), None, &check).unwrap();
    assert_eq!(acc.finish().brier.status, S::NoJointEligibleSamples);
    let mut unknown = accumulator(true);
    unknown.observe(0, Some("0.5"), None, &check).unwrap();
    assert_eq!(unknown.finish().brier.status, S::NoKnownEvents);
    let mut na = accumulator(false);
    assert_eq!(na.finish().brier.status, S::NotApplicable);
    na.observe(0, None, None, &check).unwrap();
    let unchanged = na.finish();
    assert_eq!(
        (
            unchanged.counts.registered_samples,
            unchanged.counts.not_applicable_samples,
            unchanged.counts.unknown_events
        ),
        (1, 1, 0)
    );
    for (p, y) in [(Some("0.5"), None), (None, Some(false))] {
        assert!(na.observe(1, p, y, &check).is_err());
        assert_eq!(na.finish(), unchanged);
    }
    let mut zero = accumulator(true);
    zero.observe(0, Some("0"), Some(false), &check).unwrap();
    assert_eq!(zero.finish().brier.status, S::Scored);
}

#[test]
fn exact_product_failures_keep_finite_log_loss_and_all_original_counts() {
    let mut acc = accumulator(true);
    let row = acc
        .observe(
            4,
            Some("0.0000000000000000000000000001"),
            Some(true),
            &check,
        )
        .unwrap();
    assert!(matches!(
        row.brier,
        Some(ValidationProbabilityLoss::NumericalFailure { .. })
    ));
    assert_eq!(finite(&row.log_loss), Some("64.472382603833"));
    acc.observe(7, Some("1"), Some(true), &check).unwrap();
    let r = acc.finish();
    assert_eq!(r.brier.status, S::NumericalFailure);
    assert!(r.brier.sum.is_none() && r.brier.mean.is_none());
    assert_eq!(
        (
            r.brier.eligible_samples,
            r.brier.finite_samples,
            r.brier.failed_samples
        ),
        (2, 1, 1)
    );
    assert_eq!(r.brier.first_row_failure.unwrap().ordinal, Some(4));
    assert_eq!(r.log_loss.status, S::Scored);
    assert_eq!(r.log_loss.mean.as_deref(), Some("32.236191301916"));
}

#[test]
fn infinite_loss_and_numeric_failure_remain_visible_without_a_successful_subset_mean() {
    let mut acc = accumulator(true);
    acc.observe(0, Some("0.5"), Some(true), &check).unwrap();
    acc.observe(3, Some("0"), Some(true), &check).unwrap();
    let before = acc.finish();
    assert_eq!(before.log_loss.status, S::PositiveInfinity);
    assert_eq!(before.log_loss.first_infinite_ordinal, Some(3));
    assert!(before.log_loss.sum.is_none() && before.log_loss.mean.is_none());
    assert_eq!(before.brier.status, S::Scored);
    let row = acc
        .observe(
            5,
            Some("0.8838598328751135492973542691"),
            Some(true),
            &check,
        )
        .unwrap();
    assert_eq!(row.logarithm.unwrap().terms, 256);
    let after = acc.finish();
    let m = after.log_loss;
    assert_eq!(m.status, S::NumericalFailure);
    assert_eq!(
        (
            m.eligible_samples,
            m.finite_samples,
            m.infinite_samples,
            m.failed_samples
        ),
        (3, 1, 1, 1)
    );
    assert_eq!(m.first_infinite_ordinal, Some(3));
    assert_eq!(m.first_row_failure.unwrap().ordinal, Some(5));
    assert!(m.sum.is_none() && m.mean.is_none());
}

#[test]
fn invalid_inputs_and_order_fail_before_mutating_the_accumulator() {
    let mut acc = accumulator(true);
    let before = acc.finish();
    for p in [
        "-0.1",
        "1.0000000000000000000000000001",
        "NaN",
        "1e-3",
        "0.00000000000000000000000000001",
        "01",
        "0.",
        "",
    ] {
        assert!(acc.observe(0, Some(p), None, &check).is_err(), "{p}");
        assert_eq!(acc.finish(), before);
    }
    acc.observe(4, Some("0.5"), Some(true), &check).unwrap();
    let before = acc.finish();
    for i in [0, 4, ValidationRules::baseline().maximum_total_samples] {
        assert!(acc.observe(i, None, None, &check).is_err());
        assert_eq!(acc.finish(), before);
    }
    acc.observe(5, None, None, &check).unwrap();
    assert_eq!(acc.finish().counts.registered_samples, 2);
}

#[test]
fn complete_registered_capacity_is_accepted_and_the_next_row_is_rejected() {
    let maximum = ValidationRules::baseline().maximum_total_samples;
    let mut acc = accumulator(true);
    for i in 0..maximum {
        acc.observe(i, None, None, &check).unwrap();
    }
    let before = acc.finish();
    assert_eq!(before.counts.registered_samples, maximum);
    assert_eq!(before.counts.unknown_events, maximum);
    assert_eq!(
        acc.observe(maximum, None, None, &check).unwrap_err().code,
        "capacity_exceeded"
    );
    assert_eq!(acc.finish(), before);
}

#[test]
fn cancellation_preserves_exact_state_and_is_not_reclassified_as_numeric_failure() {
    let p = "0.8838598328751135492973542691";
    let calls = Cell::new(0);
    let mut baseline = accumulator(true);
    baseline
        .observe(0, Some(p), Some(true), &|| {
            calls.set(calls.get() + 1);
            check()
        })
        .unwrap();
    let final_call = calls.get() - 1;
    for at in [0, 1, 32, final_call] {
        let mut acc = accumulator(true);
        let before = acc.finish();
        calls.set(0);
        let error = DomainError::new(
            "numerical_failure",
            "caller_cancellation",
            "caller error must escape even with same code",
        );
        let output = acc.observe(0, Some(p), Some(true), &|| {
            let old = calls.get();
            calls.set(old + 1);
            if old == at {
                Err(error.clone())
            } else {
                Ok(())
            }
        });
        assert_eq!(output.unwrap_err(), error);
        assert_eq!(acc.finish(), before);
        acc.observe(0, Some(p), Some(true), &check).unwrap();
        assert_eq!(acc.finish(), baseline.finish());
    }
}
