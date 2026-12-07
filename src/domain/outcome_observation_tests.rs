use super::*;
use crate::domain::{
    error::DomainError,
    outcome_input_tests::fixture,
    outcome_measure::OutcomeStatus,
    outcome_plan::{OutcomeCore, OutcomePlan},
    outcome_returns::calculate_returns,
    time::TimeEvidence,
};
use chrono::Duration;

fn calculate(input: &OutcomeInputs) -> Vec<OutcomeObservationFrame> {
    calculate_observations(input, &OutcomeRules::baseline(), &mut || Ok(())).unwrap()
}

fn with_core(members: &[&str]) -> OutcomeInputs {
    let mut input = fixture();
    let mut candidate = input.plan.candidate.clone();
    candidate.core = Some(OutcomeCore {
        member_run_id: Uuid::from_u128(42),
        source_hash: "a".repeat(64),
        as_of: candidate.trigger_at,
        securities: members.iter().map(|value| (*value).to_string()).collect(),
    });
    input.plan = OutcomePlan::new(
        candidate,
        input.plan.calendar.clone(),
        input.plan.available_closes.clone(),
        &OutcomeRules::baseline(),
    )
    .unwrap();
    input
}

#[test]
fn complete_activity_residual_and_turnover_have_distinct_values_and_time_evidence() {
    let input = fixture();
    let frames = calculate(&input);
    assert_eq!(frames.len(), 11);
    let frame = &frames[0];
    assert_eq!(
        (
            frame.fixed_denominator,
            frame.active_count,
            frame.missing_count
        ),
        (3, 3, 0)
    );
    assert_eq!(frame.continuously_active_count, 3);
    assert!(frame.continuity_known);
    assert_eq!(frame.activity_rate.value.as_deref(), Some("1"));
    assert_eq!(frame.mean_residual.value.as_deref(), Some("0.01"));
    assert_eq!(frame.liquidity_amount_cny.value.as_deref(), Some("300"));
    assert_eq!(frame.activity_hhi.value.as_deref(), Some("0.333333333333"));
    assert_eq!(
        frame.mean_residual.required_evidence_available_at,
        Some(input.days[0].report.as_ref().unwrap().as_of)
    );
    assert_eq!(
        frame.mean_residual.latest_received_at,
        Some(
            input.days[0].observations[0]
                .quote
                .as_ref()
                .unwrap()
                .evidence
                .times
                .ingested_at
        )
    );
    assert!(
        frame
            .mean_residual
            .time_limitations
            .contains(&"exploratory_not_research_eligible".into())
    );
    assert_eq!(frames[10].mean_residual.value.as_deref(), Some("0.01"));

    // Large A-share theme turnover (>150B CNY total) must not overflow HHI Decimal math.
    let mut big = fixture();
    for obs in &mut big.days[0].observations {
        obs.quote.as_mut().unwrap().amount_cny = "50000000000".into();
    }
    let big_frames = calculate(&big);
    assert_eq!(
        big_frames[0].liquidity_amount_cny.value.as_deref(),
        Some("150000000000")
    );
    assert_eq!(
        big_frames[0].activity_hhi.value.as_deref(),
        Some("0.333333333333")
    );
}

#[test]
fn absent_members_and_sessions_keep_the_original_denominator_and_unknown_continuity() {
    let mut input = fixture();
    input.days[1].observations.remove(1);
    let absent_date = input.days.remove(4).session_date;
    let frames = calculate(&input);
    let frame = &frames[1];
    assert_eq!(
        (
            frame.active_count,
            frame.missing_count,
            frame.continuously_active_count
        ),
        (2, 1, 2)
    );
    assert!(!frame.continuity_known);
    for metric in [
        &frame.activity_rate,
        &frame.mean_residual,
        &frame.liquidity_amount_cny,
        &frame.activity_hhi,
    ] {
        assert_eq!(metric.status, OutcomeStatus::Incomplete);
        assert_eq!((metric.sample_count, metric.denominator), (2, 3));
        assert_eq!(metric.value, None);
    }
    assert_eq!(frames[2].active_count, 3);
    assert_eq!(frames[2].continuously_active_count, 2);
    assert!(!frames[2].continuity_known);
    let absent = frames
        .iter()
        .find(|frame| frame.session_date == absent_date)
        .unwrap();
    assert_eq!(
        (
            absent.active_count,
            absent.missing_count,
            absent.continuously_active_count
        ),
        (0, 3, 0)
    );
    assert_eq!(absent.activity_rate.status, OutcomeStatus::Incomplete);
}

#[test]
fn an_inactive_session_breaks_continuity_and_missing_z_does_not_become_a_false_observation() {
    let mut input = fixture();
    input.days[1].observations[0].derived.as_mut().unwrap().z = Some("2.999999999999".into());
    input.days[2].observations[1].derived.as_mut().unwrap().z = None;
    let frames = calculate(&input);
    assert_eq!(frames[1].active_count, 2);
    assert_eq!(
        frames[1].activity_rate.value.as_deref(),
        Some("0.666666666667")
    );
    assert_eq!(frames[1].continuously_active_count, 2);
    assert!(frames[1].continuity_known);
    assert_eq!(
        (
            frames[2].active_count,
            frames[2].missing_count,
            frames[2].continuously_active_count
        ),
        (2, 1, 1)
    );
    assert!(!frames[2].continuity_known);
    assert_eq!(frames[2].liquidity_amount_cny.value.as_deref(), Some("300"));
    assert_eq!(frames[2].mean_residual.value.as_deref(), Some("0.01"));
    assert_eq!(frames[3].active_count, 3);
    assert_eq!(frames[3].continuously_active_count, 1);
    assert!(!frames[3].continuity_known);
}

#[test]
fn frozen_core_turnover_never_switches_to_a_later_winner_and_change_requires_both_endpoints() {
    let mut input = with_core(&["TEST.A"]);
    input.days[1].observations[1]
        .quote
        .as_mut()
        .unwrap()
        .amount_cny = "800".into();
    let frames = calculate(&input);
    let frame = &frames[1];
    assert_eq!(frame.fixed_denominator, 3);
    assert_eq!(frame.core_denominator, Some(1));
    assert_eq!(frame.core_member_run_id, Some(Uuid::from_u128(42)));
    assert_eq!(
        frame.core_source_hash.as_deref(),
        Some("a".repeat(64).as_str())
    );
    assert_eq!(frame.core_amount_share.denominator, 3);
    assert_eq!(
        frames[0].core_amount_share.value.as_deref(),
        Some("0.333333333333")
    );
    assert_eq!(
        frames[0].core_concentration_change.value.as_deref(),
        Some("0")
    );
    assert_eq!(frame.core_amount_share.value.as_deref(), Some("0.1"));
    assert_eq!(
        frame.core_concentration_change.value.as_deref(),
        Some("-0.233333333333")
    );
    assert_eq!(frame.activity_hhi.value.as_deref(), Some("0.66"));
    input.days[0].observations[0].quote = None;
    let missing_anchor = calculate(&input);
    assert_eq!(
        missing_anchor[1].core_amount_share.status,
        OutcomeStatus::Observed
    );
    assert_eq!(
        missing_anchor[1].core_concentration_change.status,
        OutcomeStatus::Incomplete
    );
    assert_eq!(
        (
            missing_anchor[1].core_concentration_change.sample_count,
            missing_anchor[1].core_concentration_change.denominator
        ),
        (2, 3)
    );
}

#[test]
fn zero_turnover_is_observed_but_does_not_manufacture_hhi_or_core_shares() {
    let mut input = with_core(&["TEST.A"]);
    for day in &mut input.days {
        for row in &mut day.observations {
            row.quote.as_mut().unwrap().amount_cny = "0".into();
        }
    }
    let frames = calculate(&input);
    for frame in frames {
        assert_eq!(frame.liquidity_amount_cny.status, OutcomeStatus::Observed);
        assert_eq!(frame.liquidity_amount_cny.value.as_deref(), Some("0"));
        for metric in [&frame.activity_hhi, &frame.core_amount_share] {
            assert_eq!(metric.status, OutcomeStatus::Incomplete);
            assert_eq!(metric.value, None);
            assert!(metric.reasons.contains(&"frozen_pool_turnover_zero".into()));
        }
        assert_eq!(
            frame.core_concentration_change.status,
            OutcomeStatus::Incomplete
        );
    }
}

#[test]
fn unknown_core_empty_core_and_unmapped_candidates_remain_distinct() {
    let absent = calculate(&fixture());
    assert_eq!(absent[0].core_denominator, None);
    assert_eq!(
        absent[0].core_amount_share.status,
        OutcomeStatus::Incomplete
    );
    assert_eq!(absent[0].core_amount_share.denominator, 1);
    let explicit = calculate(&with_core(&[]));
    assert_eq!(explicit[0].core_denominator, Some(0));
    assert_eq!(
        explicit[0].core_amount_share.status,
        OutcomeStatus::NotApplicable
    );
    assert_eq!(
        explicit[0].core_concentration_change.status,
        OutcomeStatus::NotApplicable
    );
    let mut input = fixture();
    let mut candidate = input.plan.candidate.clone();
    candidate.securities.clear();
    input.plan = OutcomePlan::new(
        candidate,
        input.plan.calendar.clone(),
        input.plan.available_closes.clone(),
        &OutcomeRules::baseline(),
    )
    .unwrap();
    for day in &mut input.days {
        day.observations.clear();
    }
    let frames = calculate(&input);
    assert_eq!(frames[0].fixed_denominator, 0);
    for metric in [
        &frames[0].activity_rate,
        &frames[0].mean_residual,
        &frames[0].liquidity_amount_cny,
        &frames[0].activity_hhi,
    ] {
        assert_eq!(metric.status, OutcomeStatus::NotApplicable);
        assert_eq!(metric.value, None);
    }
    assert_eq!(
        frames[0].core_amount_share.status,
        OutcomeStatus::Incomplete
    );
}

#[test]
fn future_receipt_or_correction_masks_both_quote_and_derived_features() {
    let original = fixture();
    let future = original.evaluation_as_of + Duration::days(1);
    for corrected in [false, true] {
        let mut input = original.clone();
        let quote = input.days[0].observations[0].quote.as_mut().unwrap();
        if corrected {
            quote.evidence.correction_known_at = Some(future);
        } else {
            quote.evidence.times.version_published_at = TimeEvidence::Missing {
                reason: "synthetic no publication evidence".into(),
            };
            quote.evidence.times.ingested_at = future;
        }
        input.days[0].observations[0].derived.as_mut().unwrap().z = Some("99".into());
        let frames = calculate(&input);
        assert_eq!((frames[0].active_count, frames[0].missing_count), (2, 1));
        assert_eq!(frames[0].activity_rate.status, OutcomeStatus::Incomplete);
        assert_eq!(frames[0].mean_residual.status, OutcomeStatus::Incomplete);
        assert_eq!(
            frames[0].liquidity_amount_cny.status,
            OutcomeStatus::Incomplete
        );
        input.evaluation_as_of = future;
        let visible = calculate(&input);
        assert_eq!(visible[0].active_count, 3);
        assert_eq!(
            visible[0].activity_rate.required_evidence_available_at,
            Some(future)
        );
    }
}

#[test]
fn future_sessions_have_no_values_or_visible_counts_and_future_reports_are_rejected() {
    let mut input = fixture();
    input.evaluation_as_of = input.plan.candidate.trigger_at;
    assert_eq!(
        calculate_observations(&input, &OutcomeRules::baseline(), &mut || Ok(()))
            .unwrap_err()
            .field,
        "outcome_report_context"
    );
    input.days.truncate(1);
    let frames = calculate(&input);
    assert_eq!(frames[0].activity_rate.status, OutcomeStatus::Observed);
    for frame in &frames[1..] {
        assert_eq!(
            (
                frame.active_count,
                frame.missing_count,
                frame.continuously_active_count
            ),
            (0, 3, 0)
        );
        assert!(!frame.continuity_known);
        for metric in [
            &frame.activity_rate,
            &frame.mean_residual,
            &frame.liquidity_amount_cny,
            &frame.activity_hhi,
        ] {
            assert_eq!(metric.status, OutcomeStatus::Pending);
            assert_eq!(metric.value, None);
        }
    }
}

#[test]
fn residuals_are_daily_observations_and_cannot_supply_missing_total_returns() {
    let mut input = fixture();
    for day in input.days.iter_mut().skip(1) {
        for row in &mut day.observations {
            row.actions = None;
        }
    }
    input.days[2].observations[1]
        .derived
        .as_mut()
        .unwrap()
        .residual = None;
    let frames = calculate(&input);
    assert_eq!(frames[1].mean_residual.value.as_deref(), Some("0.01"));
    assert_eq!(frames[2].mean_residual.status, OutcomeStatus::Incomplete);
    assert_eq!(frames[2].mean_residual.denominator, 3);
    assert_eq!(frames[2].activity_rate.status, OutcomeStatus::Observed);
    assert_eq!(frames[10].mean_residual.value.as_deref(), Some("0.01"));
    let returns = calculate_returns(&input, &OutcomeRules::baseline(), &mut || Ok(())).unwrap();
    assert_eq!(
        returns.windows[0].total_return.endpoint_return.status,
        OutcomeStatus::Incomplete
    );
    assert_eq!(
        returns.windows[0]
            .analysis_price
            .endpoint_return
            .value
            .as_deref(),
        Some("0")
    );
}

#[test]
fn cancellation_stops_mid_window_without_returning_partial_frames() {
    let input = fixture();
    let mut calls = 0;
    let error = calculate_observations(&input, &OutcomeRules::baseline(), &mut || {
        calls += 1;
        if calls == 4 {
            Err(DomainError::new(
                "cancelled",
                "synthetic_observation",
                "synthetic cancellation",
            ))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert_eq!(error.code, "cancelled");
    assert_eq!(calls, 4);
}
