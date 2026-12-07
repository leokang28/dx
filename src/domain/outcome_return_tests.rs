//! Synthetic end-to-end domain accounting examples, not real research evidence.
use crate::domain::{
    error::DomainError,
    outcome_clock::{OutcomeCensoring, OutcomeClockStatus},
    outcome_input_tests::fixture,
    outcome_inputs::{
        OutcomeActionEvent, OutcomeBenchmarkPoint, OutcomeInputs, OutcomeSpecialValuation,
    },
    outcome_measure::{OutcomeMeasure, OutcomeStatus},
    outcome_plan::{OutcomeBenchmark, OutcomePlan, session_close},
    outcome_returns::{
        OutcomePathMeasures, OutcomeReturns, OutcomeWindowReturns, calculate_returns,
    },
    outcome_rules::OutcomeRules,
    policy::content_hash,
    time::TimeEvidence,
};
use chrono::Duration;

fn calculate(input: &OutcomeInputs) -> OutcomeReturns {
    calculate_returns(input, &OutcomeRules::baseline(), &mut || Ok(())).unwrap()
}

fn window(result: &OutcomeReturns, horizon: usize) -> &OutcomeWindowReturns {
    result
        .windows
        .iter()
        .find(|window| window.clock.horizon == horizon)
        .unwrap()
}

fn metrics(path: &OutcomePathMeasures) -> [&OutcomeMeasure; 4] {
    [
        &path.endpoint_return,
        &path.close_mfe,
        &path.close_mae,
        &path.close_max_drawdown,
    ]
}

fn observed(measure: &OutcomeMeasure, value: &str, denominator: usize) {
    assert_eq!(measure.status, OutcomeStatus::Observed);
    assert_eq!(measure.value.as_deref(), Some(value));
    assert_eq!(measure.sample_count, denominator);
    assert_eq!(measure.denominator, denominator);
    assert!(measure.outcome_available_at.is_some());
    assert!(measure.required_evidence_available_at.is_some());
    assert!(measure.latest_received_at.is_some());
    assert!(
        measure
            .time_limitations
            .iter()
            .any(|reason| reason == "exploratory_not_research_eligible")
    );
}

fn missing(measure: &OutcomeMeasure, status: OutcomeStatus, count: usize, denominator: usize) {
    assert_eq!(measure.status, status);
    assert_eq!(measure.value, None);
    assert_eq!(measure.sample_count, count);
    assert_eq!(measure.denominator, denominator);
    assert_eq!(measure.outcome_available_at, None);
    assert_eq!(measure.required_evidence_available_at, None);
    assert_eq!(measure.latest_received_at, None);
    assert!(!measure.reasons.is_empty());
}

fn set_prices(input: &mut OutcomeInputs, index: usize, close: &str) {
    let day = &mut input.days[index];
    for row in &mut day.observations {
        let quote = row.quote.as_mut().unwrap();
        quote.raw_close = close.into();
        let hash = content_hash(&(
            "synthetic-return-quote",
            day.session_date,
            &row.security_id,
            close,
            &quote.adj_factor,
        ))
        .unwrap();
        quote.evidence.source_hash = hash.clone();
        quote.reference.source_content_hash = hash;
    }
}

fn rebuild_plan(input: &mut OutcomeInputs) {
    input.plan = OutcomePlan::new(
        input.plan.candidate.clone(),
        input.plan.calendar.clone(),
        input.plan.available_closes.clone(),
        &OutcomeRules::baseline(),
    )
    .unwrap();
}

#[test]
fn complete_constant_path_observes_zero_without_inventing_a_benchmark() {
    let input = fixture();
    let result = calculate(&input);
    assert_eq!(result.frames.len(), 11);
    assert_eq!(result.windows.len(), 4);
    for frame in &result.frames {
        observed(&frame.total_return_factor, "1", 3);
        observed(&frame.analysis_price_factor, "1", 3);
    }
    for window in &result.windows {
        assert_eq!(window.clock.status, OutcomeClockStatus::Ended);
        assert_eq!(window.clock.censoring, OutcomeCensoring::None);
        let end = window.clock.window_end.unwrap();
        for path in [&window.total_return, &window.analysis_price] {
            for measure in metrics(path) {
                observed(measure, "0", 3);
                assert_eq!(measure.outcome_available_at, Some(end));
                assert_eq!(measure.required_evidence_available_at, Some(end));
                assert_eq!(measure.latest_received_at, Some(end + Duration::days(2)));
            }
        }
        missing(&window.benchmark_return, OutcomeStatus::Incomplete, 0, 1);
        missing(&window.excess_return, OutcomeStatus::Incomplete, 0, 3);
    }
}

#[test]
fn adjustment_factors_never_replace_missing_or_incomplete_corporate_actions() {
    for missing_coverage in [true, false] {
        let mut input = fixture();
        for day in input.days.iter_mut().skip(1) {
            let quote = day.observations[0].quote.as_mut().unwrap();
            quote.raw_close = "50".into();
            quote.adj_factor = Some("2".into());
        }
        if missing_coverage {
            input.days[1].observations[0].actions = None;
        } else {
            input.days[1].observations[0]
                .actions
                .as_mut()
                .unwrap()
                .complete = false;
        }
        let result = calculate(&input);
        observed(&result.frames[0].total_return_factor, "1", 3);
        for window in &result.windows {
            for measure in metrics(&window.total_return) {
                missing(measure, OutcomeStatus::Incomplete, 2, 3);
            }
            for measure in metrics(&window.analysis_price) {
                observed(measure, "0", 3);
            }
        }
        // Complete coverage on later sessions cannot repair the lost share history.
        missing(
            &result.frames[10].total_return_factor,
            OutcomeStatus::Incomplete,
            2,
            3,
        );
        observed(&result.frames[10].analysis_price_factor, "1", 3);
    }
}

#[test]
fn intermediate_quote_gap_preserves_endpoint_return_but_not_path_risk() {
    let mut input = fixture();
    input.days[2].observations[0].quote = None;
    assert!(
        input.days[2].observations[0]
            .actions
            .as_ref()
            .unwrap()
            .complete
    );
    set_prices(&mut input, 3, "120");
    let result = calculate(&input);
    for measure in metrics(&window(&result, 1).total_return) {
        observed(measure, "0", 3);
    }
    missing(
        &result.frames[2].total_return_factor,
        OutcomeStatus::Incomplete,
        2,
        3,
    );
    let h3 = window(&result, 3);
    for path in [&h3.total_return, &h3.analysis_price] {
        observed(&path.endpoint_return, "0.2", 3);
        assert_eq!(
            path.endpoint_return.outcome_available_at,
            h3.clock.window_end
        );
        for measure in [&path.close_mfe, &path.close_mae, &path.close_max_drawdown] {
            missing(measure, OutcomeStatus::Incomplete, 2, 3);
        }
    }
}

#[test]
fn ordered_split_and_cash_events_preserve_initial_shares_and_unreinvested_cash() {
    let mut input = fixture();
    set_prices(&mut input, 1, "80");
    for index in 2..input.days.len() {
        set_prices(&mut input, index, "160");
    }
    for row in &mut input.days[1].observations {
        row.actions.as_mut().unwrap().events = vec![
            OutcomeActionEvent {
                sequence: 0,
                share_multiplier: "2".into(),
                cash_per_pre_action_share: "10".into(),
            },
            OutcomeActionEvent {
                sequence: 1,
                share_multiplier: "0.5".into(),
                cash_per_pre_action_share: "5".into(),
            },
        ];
    }
    // Each original 100-value share receives 10 then 2*5 cash, ending with one
    // share and 20 cash. At 80 its factor is 1; at 160 it is 1.8, not 2.
    let result = calculate(&input);
    observed(&result.frames[1].total_return_factor, "1", 3);
    observed(&result.frames[2].total_return_factor, "1.8", 3);
    observed(&window(&result, 1).total_return.endpoint_return, "0", 3);
    let h3 = window(&result, 3);
    observed(&h3.total_return.endpoint_return, "0.8", 3);
    observed(&h3.total_return.close_mfe, "0.8", 3);
    observed(&h3.total_return.close_mae, "0", 3);
    observed(&h3.total_return.close_max_drawdown, "0", 3);
    observed(&h3.analysis_price.endpoint_return, "0.6", 3);
    observed(&h3.analysis_price.close_mfe, "0.6", 3);
    observed(&h3.analysis_price.close_mae, "0.2", 3);
    observed(&h3.analysis_price.close_max_drawdown, "0.2", 3);
}

#[test]
fn excess_return_uses_the_frozen_total_return_index_and_rejects_a_market_proxy() {
    let mut input = fixture();
    input.plan.candidate.benchmark = OutcomeBenchmark::TotalReturnIndex {
        instrument_id: "TEST.total-return-index".into(),
        policy_version: "m3-outcome-index-total-return-v1".into(),
        contract_hash: "f".repeat(64),
    };
    rebuild_plan(&mut input);
    for index in 1..input.days.len() {
        set_prices(&mut input, index, "120");
    }
    for (index, day) in input.days.iter_mut().enumerate() {
        let mut evidence = day.observations[0].quote.as_ref().unwrap().evidence.clone();
        evidence.source_hash =
            content_hash(&("synthetic-total-return-index", day.session_date)).unwrap();
        day.benchmark = Some(OutcomeBenchmarkPoint {
            instrument_id: "TEST.total-return-index".into(),
            contract_hash: "f".repeat(64),
            total_return_level: if index == 0 { "100" } else { "110" }.into(),
            evidence,
        });
    }
    let result = calculate(&input);
    for window in &result.windows {
        observed(&window.total_return.endpoint_return, "0.2", 3);
        observed(&window.benchmark_return, "0.1", 1);
        observed(&window.excess_return, "0.1", 3);
        assert_eq!(
            window.excess_return.outcome_available_at,
            window.clock.window_end
        );
    }
    input.days[1].benchmark.as_mut().unwrap().instrument_id = "TEST.market-proxy".into();
    let error = calculate_returns(&input, &OutcomeRules::baseline(), &mut || Ok(())).unwrap_err();
    assert_eq!(error.field, "outcome_benchmark_identity");
}

#[test]
fn suspension_mark_is_evidence_for_total_return_only_and_never_an_inferred_quote() {
    let mut marked = fixture();
    let marked_from_date = marked.days[0].session_date;
    let row = &mut marked.days[1].observations[0];
    let evidence = row.quote.take().unwrap().evidence;
    row.special = Some(OutcomeSpecialValuation::SuspendedMarked {
        raw_mark: "100".into(),
        marked_from_date,
        historical_status_hash: "a".repeat(64),
        valuation_source_hash: "b".repeat(64),
        policy_version: "m3-outcome-suspension-mark-v1".into(),
        evidence,
    });
    let result = calculate(&marked);
    for horizon in [1, 3] {
        for measure in metrics(&window(&result, horizon).total_return) {
            observed(measure, "0", 3);
        }
    }
    missing(
        &window(&result, 1).analysis_price.endpoint_return,
        OutcomeStatus::Incomplete,
        2,
        3,
    );
    observed(&window(&result, 3).analysis_price.endpoint_return, "0", 3);
    missing(
        &window(&result, 3).analysis_price.close_mae,
        OutcomeStatus::Incomplete,
        2,
        3,
    );

    let mut unknown = marked;
    unknown.days[1].observations[0].special = None;
    let result = calculate(&unknown);
    missing(
        &window(&result, 1).total_return.endpoint_return,
        OutcomeStatus::Incomplete,
        2,
        3,
    );
    observed(&window(&result, 3).total_return.endpoint_return, "0", 3);
    missing(
        &window(&result, 3).total_return.close_max_drawdown,
        OutcomeStatus::Incomplete,
        2,
        3,
    );
}

fn settled_input(distribution: &str) -> OutcomeInputs {
    let mut input = fixture();
    for (index, day) in input.days.iter_mut().enumerate().skip(1) {
        for row in &mut day.observations {
            let evidence = row.quote.take().unwrap().evidence;
            row.derived = None;
            if index == 1 {
                row.actions.as_mut().unwrap().events = vec![OutcomeActionEvent {
                    sequence: 0,
                    share_multiplier: "1".into(),
                    cash_per_pre_action_share: distribution.into(),
                }];
                row.special = Some(OutcomeSpecialValuation::CashSettled {
                    cash_per_current_share: "0".into(),
                    historical_status_hash: "a".repeat(64),
                    settlement_source_hash: "b".repeat(64),
                    evidence,
                });
            } else {
                row.actions = None;
                row.special = None;
            }
        }
    }
    input
}

#[test]
fn zero_settlement_carries_cash_to_every_endpoint_while_unknown_recovery_stays_missing() {
    for (cash, factor, loss, adverse) in [("0", "0", "-1", "1"), ("10", "0.1", "-0.9", "0.9")] {
        let input = settled_input(cash);
        let result = calculate(&input);
        let settlement_close = session_close(input.days[1].session_date).unwrap();
        for frame in result.frames.iter().skip(1) {
            observed(&frame.total_return_factor, factor, 3);
        }
        for window in &result.windows {
            observed(&window.total_return.endpoint_return, loss, 3);
            observed(&window.total_return.close_mfe, "0", 3);
            observed(&window.total_return.close_mae, adverse, 3);
            observed(&window.total_return.close_max_drawdown, adverse, 3);
            assert_eq!(
                window
                    .total_return
                    .endpoint_return
                    .required_evidence_available_at,
                Some(settlement_close)
            );
            assert_eq!(
                window.total_return.endpoint_return.outcome_available_at,
                window.clock.window_end
            );
            assert_eq!(
                window.total_return.endpoint_return.latest_received_at,
                Some(settlement_close + Duration::days(2))
            );
            missing(
                &window.analysis_price.endpoint_return,
                OutcomeStatus::Incomplete,
                0,
                3,
            );
        }
        let mut unknown = input;
        for row in &mut unknown.days[1].observations {
            row.special = None;
        }
        let result = calculate(&unknown);
        for window in &result.windows {
            for measure in metrics(&window.total_return) {
                missing(measure, OutcomeStatus::Incomplete, 0, 3);
            }
        }
    }
}

#[test]
fn future_publication_and_correction_knowledge_are_hidden_until_their_exact_boundary() {
    for correction in [false, true] {
        let mut input = fixture();
        input.days.truncate(4);
        input.evaluation_as_of = input.days[3].report.as_ref().unwrap().as_of;
        let available = input.evaluation_as_of + Duration::microseconds(1);
        let quote = input.days[3].observations[0].quote.as_mut().unwrap();
        quote.raw_close = "160".into();
        if correction {
            quote.evidence.correction_known_at = Some(available);
        } else {
            quote.evidence.times.version_published_at = TimeEvidence::Unverified {
                at: available,
                reason: "synthetic delayed public availability".into(),
            };
        }
        let receipt = quote.evidence.times.ingested_at;
        assert!(receipt > available);
        let before = calculate(&input);
        for path in [
            &window(&before, 3).total_return,
            &window(&before, 3).analysis_price,
        ] {
            missing(&path.endpoint_return, OutcomeStatus::Incomplete, 2, 3);
        }
        observed(&window(&before, 1).total_return.endpoint_return, "0", 3);
        input.evaluation_as_of = available;
        let after = calculate(&input);
        for path in [
            &window(&after, 3).total_return,
            &window(&after, 3).analysis_price,
        ] {
            observed(&path.endpoint_return, "0.2", 3);
            assert_eq!(
                path.endpoint_return.required_evidence_available_at,
                Some(available)
            );
            assert_eq!(path.endpoint_return.outcome_available_at, Some(available));
            assert_eq!(path.endpoint_return.latest_received_at, Some(receipt));
            if correction {
                assert!(
                    path.endpoint_return
                        .time_limitations
                        .iter()
                        .any(|reason| reason == "correction_knowledge_boundary")
                );
            }
        }
    }
}

#[test]
fn unfinished_windows_are_right_censored_without_numeric_labels() {
    let mut input = fixture();
    input.evaluation_as_of =
        session_close(input.days[1].session_date).unwrap() - Duration::microseconds(1);
    input.days.truncate(1);
    let result = calculate(&input);
    observed(&result.frames[0].total_return_factor, "1", 3);
    for window in &result.windows {
        assert_eq!(window.clock.status, OutcomeClockStatus::Pending);
        assert_eq!(window.clock.censoring, OutcomeCensoring::RightCensored);
        assert!(window.clock.window_end.unwrap() > input.evaluation_as_of);
        for path in [&window.total_return, &window.analysis_price] {
            for measure in metrics(path) {
                missing(measure, OutcomeStatus::Pending, 0, 3);
            }
        }
        missing(&window.benchmark_return, OutcomeStatus::Pending, 0, 1);
        missing(&window.excess_return, OutcomeStatus::Pending, 0, 3);
    }
}

#[test]
fn exploratory_public_anchor_retains_actual_receipt_later_than_evaluation() {
    let mut input = fixture();
    input.days.truncate(2);
    input.evaluation_as_of = input.days[1].report.as_ref().unwrap().as_of;
    let actual_receipt = input.days[1].observations[0]
        .quote
        .as_ref()
        .unwrap()
        .evidence
        .times
        .ingested_at;
    assert!(actual_receipt > input.evaluation_as_of);
    let result = calculate(&input);
    let h1 = window(&result, 1);
    for path in [&h1.total_return, &h1.analysis_price] {
        observed(&path.endpoint_return, "0", 3);
        assert_eq!(
            path.endpoint_return.latest_received_at,
            Some(actual_receipt)
        );
        assert_eq!(
            path.endpoint_return.outcome_available_at,
            h1.clock.window_end
        );
        assert!(path.endpoint_return.outcome_available_at.unwrap() <= input.evaluation_as_of);
    }
    assert_eq!(
        input.days[1].observations[0]
            .quote
            .as_ref()
            .unwrap()
            .evidence
            .times
            .ingested_at,
        actual_receipt
    );
}

#[test]
fn unmapped_candidate_remains_in_the_result_as_not_applicable() {
    let mut input = fixture();
    input.plan.candidate.securities.clear();
    rebuild_plan(&mut input);
    for day in &mut input.days {
        day.observations.clear();
    }
    let result = calculate(&input);
    assert_eq!(result.windows.len(), 4);
    assert_eq!(input.plan.total_weight_units, 0);
    for frame in &result.frames {
        missing(
            &frame.total_return_factor,
            OutcomeStatus::NotApplicable,
            0,
            0,
        );
        missing(
            &frame.analysis_price_factor,
            OutcomeStatus::NotApplicable,
            0,
            0,
        );
    }
    for window in &result.windows {
        for path in [&window.total_return, &window.analysis_price] {
            for measure in metrics(path) {
                missing(measure, OutcomeStatus::NotApplicable, 0, 0);
            }
        }
        missing(&window.excess_return, OutcomeStatus::NotApplicable, 0, 0);
    }
}

#[test]
fn cancellation_propagates_the_original_domain_error_before_returning_results() {
    let input = fixture();
    for stop_after in [1, 2] {
        let mut checks = 0;
        let cancelled = DomainError::new(
            "cancelled",
            "synthetic_outcome_check",
            "synthetic cancellation",
        );
        let error = calculate_returns(&input, &OutcomeRules::baseline(), &mut || {
            checks += 1;
            if checks == stop_after {
                Err(cancelled.clone())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error, cancelled);
        assert_eq!(checks, stop_after);
    }
}
