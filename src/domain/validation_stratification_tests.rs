use super::*;
use ValidationStratumBand::{High, Low, Middle, Unknown};

fn policy() -> ValidationStratification {
    ValidationStratification {
        market_return_5_boundaries: ["-0.02".into(), "0.02".into()],
        member_mean_amount_cny_boundaries: ["1".into(), "2".into()],
    }
}
fn observed(value: &str) -> ComparisonFeatureValue {
    ComparisonFeatureValue::Observed {
        value: value.into(),
    }
}

#[test]
fn exact_market_boundaries_have_explicit_half_open_membership() {
    let bounds = ValidationStrataBoundaries::new(&policy()).unwrap();
    for (raw, expected) in [
        ("-0.0200000000000000000000000001", Low),
        ("-0.02", Middle),
        ("-0.0199999999999999999999999999", Middle),
        ("0", Middle),
        ("0.0199999999999999999999999999", Middle),
        ("0.02", High),
        ("0.0200000000000000000000000001", High),
    ] {
        assert_eq!(bounds.market(&observed(raw)).unwrap(), expected, "{raw}");
    }
    for missing in [
        ComparisonFeatureValue::Missing {
            reason: "original coverage failure".into(),
        },
        ComparisonFeatureValue::KnownAbsence {
            reason: "original known absence".into(),
        },
        ComparisonFeatureValue::NotApplicable {
            reason: "original inapplicable".into(),
        },
    ] {
        assert_eq!(bounds.market(&missing).unwrap(), Unknown);
    }
}

#[test]
fn mean_classification_never_uses_a_rounded_mean() {
    let bounds = ValidationStrataBoundaries::new(&policy()).unwrap();
    // First average is 1 - 10^-28/3. Decimal division rounds it to the boundary.
    for (raw, expected) in [
        ("2.9999999999999999999999999999", Low),
        ("3", Middle),
        ("3.0000000000000000000000000001", Middle),
        ("5.9999999999999999999999999999", Middle),
        ("6", High),
        ("6.0000000000000000000000000001", High),
    ] {
        let result = bounds
            .liquidity(&[Some(raw), Some("0"), Some("0")])
            .unwrap();
        assert_eq!(result.band, expected, "total {raw} / 3");
        assert_eq!(result.exact_total_cny.as_deref(), Some(raw));
        assert_eq!((result.expected_members, result.observed_members), (3, 3));
    }
    let rounded = n::number("2.9999999999999999999999999999").unwrap() / Decimal::from(3u32);
    assert_eq!(rounded, Decimal::ONE, "fixture must expose early rounding");
}

#[test]
fn member_order_does_not_change_exact_nonnegative_amount_classification() {
    let bounds = ValidationStrataBoundaries::new(&policy()).unwrap();
    for a in 0..=8u32 {
        for b in 0..=8u32 {
            let (left, right) = (
                (Decimal::from(a) / Decimal::from(4)).to_string(),
                (Decimal::from(b) / Decimal::from(4)).to_string(),
            );
            // Independent integer arithmetic: average is (a+b)/8 CNY.
            let expected = if a + b < 8 {
                Low
            } else if a + b < 16 {
                Middle
            } else {
                High
            };
            let result = bounds.liquidity(&[Some(&left), Some(&right)]).unwrap();
            assert_eq!(result.band, expected);
            assert_eq!(
                result,
                bounds.liquidity(&[Some(&right), Some(&left)]).unwrap()
            );
        }
    }
}

#[test]
fn missing_empty_and_zero_have_distinct_full_denominators() {
    let bounds = ValidationStrataBoundaries::new(&policy()).unwrap();
    for (values, observed, reason) in [
        (vec![], 0, "no_original_members"),
        (vec![None], 0, "incomplete_original_member_amounts"),
        (
            vec![Some("9"), None, Some("0")],
            2,
            "incomplete_original_member_amounts",
        ),
    ] {
        let result = bounds.liquidity(&values).unwrap();
        assert_eq!(result.expected_members, values.len());
        assert_eq!(result.observed_members, observed);
        assert_eq!(result.band, Unknown);
        assert_eq!(result.reason.as_deref(), Some(reason));
        assert_eq!(result.exact_total_cny, None);
        assert_eq!(result.numerical_error, None);
    }
    let zero = bounds.liquidity(&[Some("0"), Some("0.00")]).unwrap();
    assert_eq!(zero.band, Low);
    assert_eq!(zero.exact_total_cny.as_deref(), Some("0"));
    assert_eq!(zero.reason, None);
}

#[test]
fn exact_arithmetic_failure_preserves_members_without_guessing_a_band() {
    let bounds = ValidationStrataBoundaries::new(&policy()).unwrap();
    let raw = Decimal::MAX.to_string();
    let result = bounds.liquidity(&[Some(&raw), Some(&raw)]).unwrap();
    assert_eq!(result.band, Unknown);
    assert_eq!((result.expected_members, result.observed_members), (2, 2));
    assert_eq!(result.reason.as_deref(), Some("numerical_failure"));
    assert!(result.numerical_error.is_some());
    assert_eq!(result.exact_total_cny, None);
    let mut extreme = policy();
    extreme.member_mean_amount_cny_boundaries = ["0".into(), raw];
    assert!(
        ValidationStrataBoundaries::new(&extreme)
            .unwrap()
            .liquidity(&[Some("1"), Some("2")])
            .unwrap()
            .numerical_error
            .is_some()
    );
}

#[test]
fn explicit_policy_and_observed_values_reject_invalid_decimals_and_units() {
    for (a, b) in [
        ("1", "1"),
        ("2", "1"),
        ("1e-3", "1"),
        ("0.00000000000000000000000000001", "1"),
    ] {
        let mut bad = policy();
        bad.market_return_5_boundaries = [a.into(), b.into()];
        assert!(ValidationStrataBoundaries::new(&bad).is_err());
    }
    let mut bad = policy();
    bad.member_mean_amount_cny_boundaries[0] = "-1".into();
    assert!(ValidationStrataBoundaries::new(&bad).is_err());
    let bounds = ValidationStrataBoundaries::new(&policy()).unwrap();
    for invalid in ["-0.01", "NaN", "1e8", "", "+1", "01", "1元"] {
        assert!(
            bounds.liquidity(&[Some(invalid), None]).is_err(),
            "{invalid}"
        );
    }
    assert!(bounds.market(&observed("NaN")).is_err());
}

#[test]
fn original_member_capacity_is_bounded_and_policy_keeps_full_precision() {
    let mut request = policy();
    request.member_mean_amount_cny_boundaries = [
        "0.0000000000000000000000000001".into(),
        "0.0000000000000000000000000002".into(),
    ];
    let bounds = ValidationStrataBoundaries::new(&request).unwrap();
    let maximum = super::super::episode_contract::EpisodeRules::baseline().max_members;
    let values = vec![Some("0.0000000000000000000000000001"); maximum];
    let result = bounds.liquidity(&values).unwrap();
    assert_eq!(result.band, Middle);
    assert_eq!(result.observed_members, maximum);
    assert_eq!(
        bounds
            .liquidity(&vec![Some("0"); maximum + 1])
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}
