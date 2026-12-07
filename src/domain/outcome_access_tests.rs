//! Synthetic frozen windows preserve the existing result-reader qualification contract.
use super::{OutcomeTarget, window_eligibility};
use crate::domain::{
    outcome_clock::{OutcomeCensoring, OutcomeClockStatus, OutcomeWindowClock},
    outcome_context::OutcomeContexts,
    outcome_input_tests::fixture,
    outcome_measure::{OutcomeMeasure, OutcomeStatus},
    outcome_result::{OutcomeResult, calculate_outcomes},
    outcome_returns::{OutcomePathMeasures, OutcomeWindowReturns},
    outcome_rules::OutcomeRules,
    outcome_version::{OutcomeData, OutcomeRevisionKind, OutcomeVersion},
};
use chrono::{Duration, Utc};
use rust_decimal::Decimal;

fn result(data: OutcomeData) -> OutcomeResult {
    let version = OutcomeVersion {
        kind: OutcomeRevisionKind::Initial,
        previous: None,
        visible_from: data.input.evaluation_as_of,
        correction_known_at: None,
        reason: "synthetic eligibility extraction fixture".into(),
    };
    calculate_outcomes(&data, &version, &OutcomeRules::baseline(), &mut || Ok(())).unwrap()
}

fn window_with_measure(clock: OutcomeWindowClock, measure: OutcomeMeasure) -> OutcomeWindowReturns {
    let path = OutcomePathMeasures {
        endpoint_return: measure.clone(),
        close_mfe: measure.clone(),
        close_mae: measure.clone(),
        close_max_drawdown: measure.clone(),
    };
    OutcomeWindowReturns {
        clock,
        total_return: path.clone(),
        analysis_price: path,
        benchmark_return: measure.clone(),
        excess_return: measure,
    }
}

#[test]
fn window_eligibility_matches_result_reader_for_all_ten_targets() {
    let result = result(OutcomeData {
        input: fixture(),
        contexts: OutcomeContexts::default(),
    });
    for window in &result.returns.windows {
        for as_of in [
            result.version.visible_from,
            result.version.visible_from + Duration::days(30),
        ] {
            let read = result.window_at(window.clock.horizon, as_of).unwrap();
            let eligibility = window_eligibility(window, as_of).unwrap();
            assert_eq!(eligibility.len(), OutcomeTarget::ALL.len());
            assert!(
                OutcomeTarget::ALL
                    .iter()
                    .all(|target| eligibility.contains_key(target))
            );
            assert_eq!(
                serde_json::to_value(&eligibility).unwrap(),
                serde_json::to_value(&read.eligibility).unwrap()
            );
            assert!(eligibility[&OutcomeTarget::AnalysisPriceReturn].temporal_eligible);
            assert!(!eligibility[&OutcomeTarget::BenchmarkReturn].temporal_eligible);
            assert!(eligibility.values().all(|value| !value.research_eligible));
        }
    }
    // The public result reader still enforces the independent version clock.
    assert_eq!(
        result
            .window_at(1, result.version.visible_from - Duration::microseconds(1))
            .unwrap_err()
            .code,
        "version_not_visible"
    );
    assert_eq!(
        result
            .window_at(2, result.version.visible_from)
            .unwrap_err()
            .field,
        "outcome_horizon"
    );
}

#[test]
fn later_query_does_not_mature_pending_or_unknown_calendar_windows() {
    let mut input = fixture();
    input.evaluation_as_of = input.days[1].report.as_ref().unwrap().as_of;
    input.days.truncate(2);
    let result = result(OutcomeData {
        input,
        contexts: OutcomeContexts::default(),
    });
    let window = result
        .returns
        .windows
        .iter()
        .find(|window| window.clock.horizon == 10)
        .unwrap();
    assert_eq!(
        window.analysis_price.endpoint_return.status,
        OutcomeStatus::Pending
    );
    let initial = window_eligibility(window, result.version.visible_from).unwrap();
    let later =
        window_eligibility(window, result.version.visible_from + Duration::days(30)).unwrap();
    assert_eq!(
        serde_json::to_value(initial).unwrap(),
        serde_json::to_value(&later).unwrap()
    );
    assert!(
        later
            .values()
            .all(|value| !value.temporal_eligible && !value.research_eligible)
    );

    // This synthetic window has no known endpoint; advancing only the read clock
    // supplies neither a calendar nor a newer immutable outcome version.
    let mut clock = window.clock.clone();
    clock.status = OutcomeClockStatus::CalendarPending;
    clock.censoring = OutcomeCensoring::CalendarUnknown;
    clock.window_end = None;
    clock.reasons = vec!["window_calendar_missing".into()];
    let missing = OutcomeMeasure::missing(&clock, 0, 3, "future_prices_unknown");
    let unknown = window_with_measure(clock, missing);
    let eligibility =
        window_eligibility(&unknown, result.version.visible_from + Duration::days(30)).unwrap();
    assert_eq!(eligibility.len(), 10);
    assert!(eligibility.values().all(|value| {
        !value.temporal_eligible
            && !value.research_eligible
            && value
                .reasons
                .iter()
                .any(|reason| reason == "window_calendar_missing")
    }));
}

#[test]
fn observed_metric_becomes_eligible_at_exact_availability_and_unknowns_stay_ineligible() {
    let available = "2026-11-19T07:30:00Z"
        .parse::<chrono::DateTime<Utc>>()
        .unwrap();
    let clock = OutcomeWindowClock {
        horizon: 1,
        evaluation_as_of: available + Duration::hours(1),
        planned_anchor_at: Some(available - Duration::days(1)),
        window_end: Some(available - Duration::minutes(30)),
        status: OutcomeClockStatus::Ended,
        censoring: OutcomeCensoring::None,
        reasons: vec![],
    };
    let mut observed = OutcomeMeasure::observed(Decimal::ZERO, available, 3, 3, &clock).unwrap();
    observed.reasons = vec!["z_reason".into(), "shared_reason".into()];
    observed.time_limitations = vec![
        "shared_reason".into(),
        "exploratory_not_research_eligible".into(),
    ];
    let missing = OutcomeMeasure::missing(&clock, 0, 1, "index_unknown");
    let mut window = window_with_measure(clock, observed);
    window.benchmark_return = missing.clone();
    window.excess_return = missing;

    let before = window_eligibility(&window, available - Duration::microseconds(1)).unwrap();
    let at = window_eligibility(&window, available).unwrap();
    for target in OutcomeTarget::ALL {
        assert!(!before[&target].temporal_eligible);
        assert_eq!(
            at[&target].temporal_eligible,
            !matches!(
                target,
                OutcomeTarget::BenchmarkReturn | OutcomeTarget::ExcessReturn
            )
        );
        assert!(!at[&target].research_eligible);
    }
    assert_eq!(
        at[&OutcomeTarget::AnalysisPriceReturn].reasons,
        [
            "exploratory_not_research_eligible",
            "shared_reason",
            "z_reason"
        ]
    );
    assert_eq!(
        before[&OutcomeTarget::AnalysisPriceReturn].reasons,
        [
            "exploratory_not_research_eligible",
            "mature_visible_numeric_label_required",
            "shared_reason",
            "z_reason"
        ]
    );
    let later = window_eligibility(&window, available + Duration::days(30)).unwrap();
    assert!(!later[&OutcomeTarget::BenchmarkReturn].temporal_eligible);
    assert!(!later[&OutcomeTarget::ExcessReturn].temporal_eligible);
    let invalid = window_eligibility(&window, available + Duration::nanoseconds(1)).unwrap_err();
    assert_eq!(invalid.code, "invalid_timestamp");
    assert_eq!(invalid.field, "outcome_read_as_of");
}
