use super::*;

fn counts(pool: usize, confirmation: [usize; 3], response: [usize; 3]) -> ComparisonMemberCounts {
    ComparisonMemberCounts {
        original_pool: pool,
        independently_confirmed: confirmation[0],
        independently_failed: confirmation[1],
        unknown: confirmation[2],
        response_passed: response[0],
        response_failed: response[1],
        response_unknown: response[2],
    }
}
fn observed(numerator: usize, denominator: usize, value: &str) -> AttributionRatio {
    AttributionRatio::Observed {
        numerator,
        denominator,
        value: value.into(),
    }
}
fn unavailable(selected: bool, reason: AttributionRatioAbsence) -> AttributionRatio {
    AttributionRatio::Unavailable {
        numerator: selected.then_some(0),
        denominator: selected.then_some(0),
        reason,
    }
}

#[test]
fn confirmation_and_response_unknowns_have_separate_complete_pool_denominators() {
    let rates = attribution_member_rates(&counts(4, [1, 1, 2], [1, 2, 1]), true).unwrap();
    assert_eq!(rates.confirmation_unknown_fraction, observed(2, 4, "0.5"));
    assert_eq!(rates.response_unknown_fraction, observed(1, 4, "0.25"));
    assert_eq!(
        rates.known_response_pass_fraction,
        observed(1, 3, "0.333333333333")
    );
}

#[test]
fn no_selected_run_and_selected_empty_pool_are_distinct_from_observed_zero() {
    for selected in [false, true] {
        let rates = attribution_member_rates(&counts(0, [0; 3], [0; 3]), selected).unwrap();
        let reason = if selected {
            AttributionRatioAbsence::EmptyOriginalPool
        } else {
            AttributionRatioAbsence::NoSelectedMemberRun
        };
        for rate in [
            rates.confirmation_unknown_fraction,
            rates.response_unknown_fraction,
            rates.known_response_pass_fraction,
        ] {
            assert_eq!(rate, unavailable(selected, reason));
        }
    }
}

#[test]
fn unknown_responses_are_not_failed_trials_or_zero_known_pass_rate() {
    let rates = attribution_member_rates(&counts(3, [0, 0, 3], [0, 0, 3]), true).unwrap();
    assert_eq!(rates.confirmation_unknown_fraction, observed(3, 3, "1"));
    assert_eq!(rates.response_unknown_fraction, observed(3, 3, "1"));
    assert_eq!(
        rates.known_response_pass_fraction,
        unavailable(true, AttributionRatioAbsence::NoAssessedResponses)
    );
}

#[test]
fn known_pass_rate_keeps_zero_one_and_rounds_only_the_final_integer_ratio() {
    for (passed, failed, expected) in [
        (0, 6, "0"),
        (6, 0, "1"),
        (1, 5, "0.166666666667"),
        (5, 1, "0.833333333333"),
    ] {
        let rates =
            attribution_member_rates(&counts(6, [6, 0, 0], [passed, failed, 0]), true).unwrap();
        assert_eq!(rates.confirmation_unknown_fraction, observed(0, 6, "0"));
        assert_eq!(rates.response_unknown_fraction, observed(0, 6, "0"));
        assert_eq!(
            rates.known_response_pass_fraction,
            observed(passed, 6, expected)
        );
    }
    // Exact half at Q12; ties go to even, without using a rounded percentage as input.
    for (passed, expected) in [(1, "0"), (3, "0.000000000002")] {
        let pool = 2_000_000_000_000;
        let rates = attribution_member_rates(
            &counts(pool, [pool, 0, 0], [passed, pool - passed, 0]),
            true,
        )
        .unwrap();
        assert_eq!(
            rates.known_response_pass_fraction,
            observed(passed, pool, expected)
        );
    }
}

#[test]
fn incomplete_inconsistent_or_overflowing_counts_are_rejected() {
    for value in [
        counts(3, [1, 1, 0], [1, 1, 1]),
        counts(3, [1, 1, 1], [1, 1, 0]),
        counts(3, [1, 1, 1], [2, 2, 0]),
        counts(usize::MAX, [usize::MAX, 1, 0], [0, 0, usize::MAX]),
        counts(usize::MAX, [0, 0, usize::MAX], [usize::MAX, 1, 0]),
        counts(usize::MAX, [0, 0, usize::MAX], [usize::MAX, 0, 1]),
    ] {
        assert_eq!(
            attribution_member_rates(&value, true).unwrap_err().code,
            "context_conflict"
        );
    }
    assert!(attribution_member_rates(&counts(1, [1, 0, 0], [1, 0, 0]), false).is_err());
}

#[test]
fn supported_large_counts_preserve_integer_facts_without_float_conversion() {
    let pool = usize::MAX;
    let rates = attribution_member_rates(&counts(pool, [0, 0, pool], [pool, 0, 0]), true).unwrap();
    assert_eq!(
        rates.confirmation_unknown_fraction,
        observed(pool, pool, "1")
    );
    assert_eq!(
        rates.known_response_pass_fraction,
        observed(pool, pool, "1")
    );
}
