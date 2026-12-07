use super::*;
use serde_json::Value;
use std::cell::Cell;

fn check() -> Result<()> {
    Ok(())
}
fn acc(event: bool) -> ValidationReliabilityAccumulator {
    ValidationReliabilityAccumulator::new(event, &ValidationRules::baseline()).unwrap()
}

#[test]
fn independent_fraction_reference_covers_all_bin_edges_gaps_and_unequal_support() {
    let reference: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_reliability_reference.json"
    ))
    .unwrap();
    let cases = reference["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 39);
    for case in cases {
        let mut a = acc(case["event_defined"].as_bool().unwrap());
        for (i, row) in case["rows"].as_array().unwrap().iter().enumerate() {
            a.observe(
                i,
                row["probability"].as_str(),
                row["positive"].as_bool(),
                row["event_eligible"].as_bool().unwrap(),
                &check,
            )
            .unwrap();
        }
        let result = a.finish().unwrap();
        let actual = serde_json::to_value(&result).unwrap();
        assert_eq!(
            actual["counts"], case["expected"]["counts"],
            "{}",
            case["name"]
        );
        assert_eq!(
            actual["ece"], case["expected"]["q12_ece"],
            "{}",
            case["name"]
        );
        for (i, bin) in case["expected"]["bins"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            for (key, value) in bin.as_object().unwrap() {
                if key != "exact_probability_sum" {
                    assert_eq!(
                        &actual["bins"][i][key], value,
                        "{} bin{i} {key}",
                        case["name"]
                    );
                }
            }
            assert_eq!(result.bins[i].upper_inclusive, i == 9);
            assert_eq!(
                result.bins[i].lower,
                if i == 0 { "0".into() } else { format!("0.{i}") }
            );
            assert_eq!(
                result.bins[i].upper,
                if i == 9 {
                    "1".into()
                } else {
                    format!("0.{}", i + 1)
                }
            );
        }
        // Independent fractions show why rounded bin means cannot feed ECE.
        if case["name"] == "published_mean_rounding_counterexample" {
            assert_eq!(
                result.bins[3].mean_probability.as_deref(),
                Some("0.333333333334")
            );
            assert_eq!(result.bins[3].event_rate.as_deref(), Some("0.333333333333"));
            assert_eq!(result.absolute_deviation_sum, "0.000000000001");
            assert_eq!(result.ece.as_deref(), Some("0"));
        }
    }
}

#[test]
fn empty_unknown_missing_excluded_and_undefined_have_distinct_status_and_never_fake_zero() {
    use ValidationReliabilityStatus::*;
    for (event, input, expected) in [
        (true, None, NoSamples),
        (false, Some((None, None, false)), NotApplicable),
        (true, Some((None, Some(true), true)), NoProbabilities),
        (true, Some((Some("0.3"), None, false)), NoKnownEvents),
        (
            true,
            Some((Some("0.3"), Some(true), false)),
            NoJointEligibleSamples,
        ),
    ] {
        let mut a = acc(event);
        if let Some((p, y, e)) = input {
            a.observe(0, p, y, e, &check).unwrap();
        }
        let result = a.finish().unwrap();
        assert_eq!(result.status, expected);
        assert!(result.ece.is_none());
        assert!(
            result
                .bins
                .iter()
                .all(|b| b.mean_probability.is_none() && b.event_rate.is_none())
        );
        assert_eq!(
            result.bins.iter().map(|b| b.probabilities).sum::<usize>(),
            result.counts.probabilities
        );
        assert_eq!(result.counts.not_applicable, usize::from(!event));
    }
}

#[test]
fn event_risk_single_class_and_exact_ties_are_not_classification_accuracy_or_early_rounding() {
    for (p, y, ece) in [
        ("0.1", true, "0.9"),
        ("0", true, "1"),
        ("1", false, "1"),
        ("1", true, "0"),
    ] {
        let mut a = acc(true);
        a.observe(0, Some(p), Some(y), true, &check).unwrap();
        let result = a.finish().unwrap();
        assert_eq!(result.ece.as_deref(), Some(ece));
        assert_eq!(result.status, ValidationReliabilityStatus::Scored);
        assert_eq!(
            result.bins.iter().map(|b| b.positive).sum::<usize>(),
            usize::from(y)
        );
    }
    for (p, expected) in [
        ("0.000000000001", "0"),
        ("0.000000000003", "0.000000000002"),
    ] {
        let mut a = acc(true);
        a.observe(0, Some("0"), Some(false), true, &check).unwrap();
        a.observe(1, Some(p), Some(false), true, &check).unwrap();
        assert_eq!(a.finish().unwrap().ece.as_deref(), Some(expected));
    }
}

#[test]
fn invalid_precision_eligibility_order_and_each_cancellation_point_leave_state_unchanged() {
    let mut a = acc(true);
    a.observe(
        3,
        Some("0.1000000000000000000000000000"),
        Some(true),
        true,
        &check,
    )
    .unwrap();
    let before = a.finish().unwrap();
    for p in ["-0.1", "1.000000000001", "0.1000000000001", "1e-1", "NaN"] {
        assert!(a.observe(4, Some(p), Some(true), true, &check).is_err());
        assert_eq!(a.finish().unwrap(), before);
    }
    assert!(a.observe(4, Some("0.1"), None, true, &check).is_err());
    assert!(a.observe(3, Some("0.1"), Some(true), true, &check).is_err());
    for fail_at in 0..2 {
        let calls = Cell::new(0);
        let error = a
            .observe(4, Some("0.9"), Some(false), true, &|| {
                let call = calls.get();
                calls.set(call + 1);
                if call == fail_at {
                    Err(DomainError::new("cancelled", "test", "synthetic"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
        assert_eq!(error.code, "cancelled");
        assert_eq!(a.finish().unwrap(), before);
    }
    a.observe(4, Some("0.9"), Some(false), true, &check)
        .unwrap();
    assert_eq!(a.finish().unwrap().counts.registered, 2);
    let mut no_event = acc(false);
    for (p, y, e) in [
        (Some("0"), None, false),
        (None, Some(false), false),
        (None, None, true),
    ] {
        assert!(no_event.observe(0, p, y, e, &check).is_err());
        assert_eq!(no_event.finish().unwrap().counts.registered, 0);
    }
    let mut rules = ValidationRules::baseline();
    rules.reliability_bins = 9;
    assert!(ValidationReliabilityAccumulator::new(true, &rules).is_err());
}

#[test]
fn maximum_original_population_is_constant_space_and_keeps_all_exact_units() {
    let mut a = acc(true);
    let maximum = ValidationRules::baseline().maximum_total_samples;
    let bytes = std::mem::size_of_val(&a);
    for i in 0..maximum {
        a.observe(i, Some("1"), Some(false), true, &check).unwrap();
    }
    let r = a.finish().unwrap();
    assert_eq!(r.counts.eligible_samples, maximum);
    assert_eq!(r.bins[9].eligible_probability_sum, maximum.to_string());
    assert_eq!(r.absolute_deviation_sum, maximum.to_string());
    assert_eq!(r.ece.as_deref(), Some("1"));
    assert_eq!(std::mem::size_of_val(&a), bytes);
    assert_eq!(
        a.observe(maximum, Some("1"), Some(false), true, &check)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert_eq!(a.finish().unwrap(), r);
}
