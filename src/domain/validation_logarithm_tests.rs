//! Independent high-precision ln brackets and Python integer quotients, never float tolerances.
use super::*;
use serde::Deserialize;
use std::{cell::Cell, sync::OnceLock};

#[derive(Deserialize)]
struct LogCase {
    probability: String,
    floor_q28: String,
    ceil_q28: String,
    rounded_q12: String,
    must_certify: bool,
    must_fail: bool,
}
#[derive(Deserialize)]
struct WideCase {
    a: String,
    b: String,
    denominator: String,
    lower: Option<String>,
    upper: Option<String>,
}
#[derive(Deserialize)]
struct Reference {
    probabilities: Vec<LogCase>,
    wide_quotients: Vec<WideCase>,
}
fn reference() -> &'static Reference {
    static VALUE: OnceLock<Reference> = OnceLock::new();
    VALUE.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../tests/fixtures/validation_logarithm_reference.json"
        ))
        .unwrap()
    })
}
fn decimal(value: &str) -> Decimal {
    Decimal::from_str_exact(value).unwrap()
}
fn context() -> ProbabilityLogContext {
    ProbabilityLogContext::new(&ValidationRules::baseline(), &|| Ok::<_, DomainError>(())).unwrap()
}
fn calculate(context: &ProbabilityLogContext, value: &str) -> ValidationProbabilityLog {
    context
        .ln(decimal(value), &|| Ok::<_, DomainError>(()))
        .unwrap()
}

#[test]
fn all_reference_probabilities_are_enclosed_and_only_certified_rounding_is_returned() {
    let context = context();
    let mut certified = 0;
    let mut failed = 0;
    assert_eq!(reference().probabilities.len(), 563);
    for case in &reference().probabilities {
        let result = calculate(&context, &case.probability);
        let lower: i128 = result.lower_coefficient.parse().unwrap();
        let upper: i128 = result.upper_coefficient.parse().unwrap();
        assert!(
            lower <= case.floor_q28.parse().unwrap() && upper >= case.ceil_q28.parse().unwrap(),
            "{}: {result:?}",
            case.probability
        );
        assert!(-MAX_ENDPOINT <= lower && lower <= upper && upper <= 0);
        assert!(result.reductions <= MAX_REDUCTIONS && result.terms <= MAX_TERMS);
        assert_eq!(result.value.is_none(), result.error.is_some());
        if let Some(value) = &result.value {
            assert_eq!(value, &case.rounded_q12, "{}", case.probability);
            assert_eq!(rounded(lower).unwrap(), rounded(upper).unwrap());
            certified += 1;
        } else {
            assert_eq!(result.error.as_ref().unwrap().code, "numerical_failure");
            assert_ne!(rounded(lower).unwrap(), rounded(upper).unwrap());
            assert_eq!(result.terms, MAX_TERMS);
            failed += 1;
        }
        if case.must_certify {
            assert!(result.value.is_some(), "{}", case.probability);
        }
        if case.must_fail {
            assert!(result.value.is_none(), "{}", case.probability);
        }
    }
    assert!(certified >= 560 && failed >= 1);
}

#[test]
fn smallest_probability_uses_i128_endpoints_and_exact_maximum_reduction_count() {
    let result = calculate(&context(), "0.0000000000000000000000000001");
    assert_eq!(result.value.as_deref(), Some("-64.472382603833"));
    assert_eq!(result.reductions, 94);
    let endpoint: i128 = result.lower_coefficient.parse().unwrap();
    assert!(endpoint.unsigned_abs() > Decimal::MAX.mantissa().unsigned_abs());
    assert!(Decimal::try_from_i128_with_scale(endpoint, 28).is_err());
    assert!(result.error.is_none());
}

#[test]
fn one_is_exact_zero_and_decimal_scale_never_changes_the_result() {
    let context = context();
    let one = calculate(&context, "1.0000000000000000000000000000");
    assert_eq!(one.value.as_deref(), Some("0"));
    assert_eq!(
        (&*one.lower_coefficient, &*one.upper_coefficient),
        ("0", "0")
    );
    assert_eq!((one.reductions, one.terms), (0, 0));
    assert_eq!(one, calculate(&context, "1"));
    for p in ["0.5", "0.5000", "0.5000000000000000000000000000"] {
        assert_eq!(calculate(&context, p), calculate(&context, "0.5"));
    }
}

#[test]
fn half_quantum_ambiguity_keeps_the_original_interval_and_never_guesses() {
    let context = context();
    let result = calculate(&context, "0.8838598328751135492973542691");
    assert!(result.value.is_none());
    assert_eq!(result.error.unwrap().code, "numerical_failure");
    assert_eq!(result.terms, 256);
    let (lower, upper) = (
        result.lower_coefficient.parse().unwrap(),
        result.upper_coefficient.parse().unwrap(),
    );
    assert_eq!(rounded(lower).unwrap(), -123456789013);
    assert_eq!(rounded(upper).unwrap(), -123456789012);
    for p in [
        "0.8838598328751134492973542691",
        "0.8838598328751136492973542691",
    ] {
        assert!(calculate(&context, p).value.is_some());
    }
}

#[test]
fn wide_products_match_independent_integer_division_including_sixty_two_digits() {
    assert_eq!(reference().wide_quotients.len(), 166);
    for case in &reference().wide_quotients {
        let actual = wide::product_quotient(
            case.a.parse().unwrap(),
            case.b.parse().unwrap(),
            case.denominator.parse().unwrap(),
        );
        match (&case.lower, &case.upper) {
            (Some(lower), Some(upper)) => assert_eq!(
                actual.unwrap(),
                (lower.parse().unwrap(), upper.parse().unwrap())
            ),
            (None, None) => assert_eq!(actual.unwrap_err().code, "numerical_failure"),
            _ => panic!("reference bounds must be paired"),
        }
    }
    for (a, b, d) in [
        (10u128.pow(31), 0, 1),
        (0, 10u128.pow(31), 1),
        (1, 1, 0),
        (1, 1, MAX_DENOMINATOR as u128 + 1),
    ] {
        assert!(wide::product_quotient(a, b, d).is_err());
    }
}

#[test]
fn interval_operations_round_outward_and_enforce_registered_bounds() {
    let third = Interval::ratio(1, 3).unwrap();
    assert_eq!((third.lower, third.upper), (SCALE / 3, SCALE / 3 + 1));
    let square = third.product(third).unwrap();
    assert!(square.lower <= SCALE / 9 && square.upper > SCALE / 9);
    let span = Interval::new(1, 2).unwrap().product(third).unwrap();
    assert_eq!(span, Interval::new(0, 1).unwrap());
    assert_eq!(
        Interval::new(4, 5)
            .unwrap()
            .subtract(Interval::new(7, 9).unwrap())
            .unwrap(),
        Interval::new(-5, -2).unwrap()
    );
    assert!(Interval::new(-MAX_ENDPOINT - 1, 0).is_err());
    assert!(Interval::new(0, MAX_ENDPOINT + 1).is_err());
    assert!(Interval::new(1, 0).is_err());
    assert!(
        Interval::new(MAX_ENDPOINT, MAX_ENDPOINT)
            .unwrap()
            .scale(2)
            .is_err()
    );
    assert!(
        Interval::new(MAX_ENDPOINT, MAX_ENDPOINT)
            .unwrap()
            .add(Interval::new(1, 1).unwrap())
            .is_err()
    );
    assert!(Interval::new(-1, 0).unwrap().product(third).is_err());
    for (n, d) in [(-1, 1), (1, 0), (1, -1)] {
        assert!(Interval::ratio(n, d).is_err());
    }
}

#[test]
fn final_signed_rounding_uses_exact_half_even_and_not_truncation() {
    for base in [0, 1, 2, 64_000_000_000_000] {
        let halfway = base * OUTPUT_DIVISOR + OUTPUT_DIVISOR / 2;
        for (offset, expected) in [(-1, base), (0, base + base % 2), (1, base + 1)] {
            assert_eq!(rounded(halfway + offset).unwrap(), expected);
            assert_eq!(rounded(-(halfway + offset)).unwrap(), -expected);
        }
    }
    assert!(rounded(MAX_ENDPOINT + 1).is_err());
}

#[test]
fn every_series_prefix_encloses_ln_two_and_full_terms_remain_bounded() {
    let half = reference()
        .probabilities
        .iter()
        .find(|c| c.probability == "0.5")
        .unwrap();
    let lower = -half.ceil_q28.parse::<i128>().unwrap();
    let upper = -half.floor_q28.parse::<i128>().unwrap();
    let mut series = Series::new(2 * SCALE).unwrap();
    for terms in 1..=MAX_TERMS {
        let interval = series.next().unwrap();
        assert!(
            interval.lower <= lower && interval.upper >= upper,
            "term{terms}: {interval:?}"
        );
        assert_eq!(series.terms, terms);
    }
    assert!(series.next().is_err());
    let mut exact = Series::new(SCALE).unwrap();
    assert_eq!(exact.next().unwrap(), Interval::new(0, 0).unwrap());
    assert!(Series::new(SCALE - 1).is_err());
    assert!(Series::new(2 * SCALE + 1).is_err());
}

#[test]
fn registered_policy_constants_and_complete_ln_two_preparation_are_fixed() {
    let rules = ValidationRules::baseline();
    assert_eq!(POLICY, rules.logarithm_policy);
    assert_eq!(SCALE, 10i128.pow(rules.logarithm_scale));
    assert_eq!(
        OUTPUT_DIVISOR,
        10i128.pow(rules.logarithm_scale - rules.decimal_places)
    );
    assert_eq!(
        MAX_ENDPOINT,
        i128::from(rules.maximum_logarithm_endpoint_multiplier) * SCALE
    );
    assert_eq!(
        MAX_DENOMINATOR,
        i128::from(rules.maximum_logarithm_denominator_multiplier) * SCALE
    );
    assert_eq!(MAX_TERMS, rules.maximum_logarithm_terms);
    assert_eq!(MAX_REDUCTIONS, rules.maximum_logarithm_reductions);
    assert_eq!(rules.maximum_logarithm_product_digits, 62);
    let calls = Cell::new(0);
    let context = ProbabilityLogContext::new(&rules, &|| {
        calls.set(calls.get() + 1);
        Ok::<_, DomainError>(())
    })
    .unwrap();
    assert_eq!(calls.get(), MAX_TERMS + 2);
    let original = context.ln2;
    for p in ["0.1", "0.9999999999999999999999999999", "0.5", "1"] {
        calls.set(0);
        context
            .ln(decimal(p), &|| {
                calls.set(calls.get() + 1);
                Ok::<_, DomainError>(())
            })
            .unwrap();
        assert!(calls.get() <= MAX_REDUCTIONS as usize + MAX_TERMS + 2);
        assert_eq!(context.ln2, original);
    }
}

#[test]
fn invalid_probability_and_changed_policy_are_rejected_without_epsilon_clipping() {
    let context = context();
    for p in [
        Decimal::MIN,
        decimal("-0.1"),
        Decimal::ZERO,
        decimal("1.0000000000000000000000000001"),
        Decimal::MAX,
    ] {
        assert_eq!(
            context
                .ln(p, &|| Ok::<_, DomainError>(()))
                .unwrap_err()
                .code,
            "invalid_schema"
        );
    }
    let mut rules = ValidationRules::baseline();
    rules.maximum_logarithm_terms -= 1;
    assert!(ProbabilityLogContext::new(&rules, &|| Ok::<_, DomainError>(())).is_err());
}

#[test]
fn cancellation_preserves_callers_error_and_context_without_returning_partial_values() {
    #[derive(Debug, PartialEq)]
    enum Cancel {
        Domain(DomainError),
        Requested,
    }
    impl From<DomainError> for Cancel {
        fn from(value: DomainError) -> Self {
            Self::Domain(value)
        }
    }
    let calls = Cell::new(0);
    for cancel_at in [0, 128, MAX_TERMS + 1] {
        calls.set(0);
        let result = ProbabilityLogContext::new(&ValidationRules::baseline(), &|| {
            let old = calls.get();
            calls.set(old + 1);
            if old == cancel_at {
                Err(Cancel::Requested)
            } else {
                Ok(())
            }
        });
        assert!(matches!(result, Err(Cancel::Requested)));
    }
    let context = context();
    let p = decimal("0.8838598328751135492973542691");
    calls.set(0);
    let baseline = context
        .ln(p, &|| {
            calls.set(calls.get() + 1);
            Ok::<_, Cancel>(())
        })
        .unwrap();
    let final_call = calls.get() - 1;
    for cancel_at in [0, 1, 32, final_call] {
        calls.set(0);
        let result = context.ln(p, &|| {
            let old = calls.get();
            calls.set(old + 1);
            if old == cancel_at {
                Err(Cancel::Requested)
            } else {
                Ok(())
            }
        });
        assert_eq!(result.unwrap_err(), Cancel::Requested);
        assert_eq!(context.ln(p, &|| Ok::<_, Cancel>(())).unwrap(), baseline);
    }
}
