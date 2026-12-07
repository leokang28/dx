use super::*;
use crate::domain::{
    outcome_context::{OutcomeDynamicInput, OutcomeFutureState},
    outcome_input_tests::fixture,
    outcome_inputs::{OutcomeActionEvent, OutcomeBenchmarkPoint, OutcomeSpecialValuation},
    outcome_measure::OutcomeStatus,
    outcome_plan::{OutcomeBenchmark, OutcomePlan},
    outcome_returns::calculate_returns,
    state_inputs,
    state_rules::StateRules,
    state_tracking::track_states,
    time::TimeEvidence,
};
use chrono::Duration;

// All versions, receipts, parent identities and facts here are synthetic.
fn data() -> OutcomeData {
    OutcomeData {
        input: fixture(),
        contexts: OutcomeContexts::default(),
    }
}

fn historical() -> OutcomeData {
    let mut data = data();
    data.input.days.truncate(2);
    data.input.evaluation_as_of = data.input.days[1].report.as_ref().unwrap().as_of;
    data
}

fn initial(data: &OutcomeData) -> OutcomeVersion {
    OutcomeVersion {
        kind: OutcomeRevisionKind::Initial,
        previous: None,
        visible_from: data.input.evaluation_as_of,
        correction_known_at: None,
        reason: "synthetic initial historical evaluation".into(),
    }
}

fn later(previous: &OutcomeData) -> OutcomeData {
    let mut next = previous.clone();
    next.input.evaluation_as_of += Duration::hours(1);
    next
}

fn successor(previous: &OutcomeData, current: &OutcomeData) -> OutcomeVersion {
    OutcomeVersion {
        kind: OutcomeRevisionKind::Completion,
        previous: Some(OutcomePrevious {
            run_id: Uuid::from_u128(900),
            // Synthetic opaque result identity: persistence, not this module,
            // must bind it to a real sealed result before accepting a request.
            result_hash: "a".repeat(64),
            plan_hash: previous.input.plan.content_hash.clone(),
            evaluation_as_of: previous.input.evaluation_as_of,
            visible_from: previous.input.evaluation_as_of,
            correction_floor: None,
        }),
        visible_from: current.input.evaluation_as_of,
        correction_known_at: None,
        reason: "synthetic completion of missing facts".into(),
    }
}

fn rejects_transition(
    version: &OutcomeVersion,
    previous: &OutcomeData,
    current: &OutcomeData,
    field: &str,
) {
    let rules = OutcomeRules::baseline();
    current.validate(&rules).unwrap();
    assert_eq!(
        version
            .validate_transition(previous, current, &rules)
            .unwrap_err()
            .field,
        field
    );
}

fn dynamic(data: &OutcomeData, index: usize) -> OutcomeDynamicInput {
    OutcomeDynamicInput {
        session_date: data.input.days[index].session_date,
        as_of: data.input.days[index].report.as_ref().unwrap().as_of,
        episode_id: data.input.plan.candidate.episode_id.clone(),
        episode_run_id: Uuid::from_u128(1000 + index as u128),
        episode_run_hash: "b".repeat(64),
        discovery_complete: true,
        discovered: vec!["TEST.A".into()],
        member_run_id: None,
        member_source_hash: None,
        confirmation_complete: false,
        confirmed: vec![],
    }
}

fn future_states(data: &OutcomeData) -> Vec<OutcomeFutureState> {
    let mut input = state_inputs::tests::fixture();
    input.episode_id = data.input.plan.candidate.episode_id.clone();
    input.policy_hash = data.input.plan.candidate.policy_hash.clone();
    input
        .days
        .retain(|day| day.session_date >= data.input.plan.candidate.session_date);
    let result = track_states(&input, &StateRules::baseline(), None).unwrap();
    let pool = input
        .pool
        .iter()
        .map(|member| member.security_id.clone())
        .collect::<Vec<_>>();
    result
        .snapshots
        .into_iter()
        .map(|snapshot| OutcomeFutureState {
            state_run_id: Uuid::from_u128(1100),
            pool_hash: content_hash(&pool).unwrap(),
            pool: pool.clone(),
            snapshot,
        })
        .collect()
}

#[test]
fn historical_initial_visibility_uses_evaluation_without_backdating_actual_receipt() {
    let data = historical();
    let rules = OutcomeRules::baseline();
    let version = initial(&data);
    let received = data.input.days[1].observations[0]
        .quote
        .as_ref()
        .unwrap()
        .evidence
        .times
        .ingested_at;
    assert!(received > data.input.evaluation_as_of);
    version.validate(&data, &rules).unwrap();
    assert_eq!(version.visible_from, data.input.evaluation_as_of);
    let result = calculate_returns(&data.input, &rules, &mut || Ok(())).unwrap();
    assert_eq!(
        result.windows[0].total_return.endpoint_return.status,
        OutcomeStatus::Observed
    );
    assert_eq!(
        result.windows[0]
            .total_return
            .endpoint_return
            .value
            .as_deref(),
        Some("0")
    );
    assert_eq!(
        result.windows[0]
            .total_return
            .endpoint_return
            .latest_received_at,
        Some(received)
    );
    let restored: OutcomeData =
        serde_json::from_value(serde_json::to_value(&data).unwrap()).unwrap();
    assert_eq!(
        restored.fingerprint(&rules).unwrap(),
        data.fingerprint(&rules).unwrap()
    );
    assert_eq!(serde_json::to_value(version.kind).unwrap(), "initial");
}

#[test]
fn historical_completion_can_add_dates_and_fill_previously_absent_facts() {
    let mut previous = historical();
    previous.input.days[1].report = None;
    for row in &mut previous.input.days[1].observations {
        row.quote = None;
        row.derived = None;
        row.actions = None;
    }
    let current = data();
    let rules = OutcomeRules::baseline();
    let version = successor(&previous, &current);
    version
        .validate_transition(&previous, &current, &rules)
        .unwrap();
    assert!(current.input.days.len() > previous.input.days.len());
    let before = calculate_returns(&previous.input, &rules, &mut || Ok(())).unwrap();
    assert_eq!(
        before.windows[0].total_return.endpoint_return.status,
        OutcomeStatus::Incomplete
    );
    let after = calculate_returns(&current.input, &rules, &mut || Ok(())).unwrap();
    assert_eq!(
        after.windows[0]
            .total_return
            .endpoint_return
            .value
            .as_deref(),
        Some("0")
    );
    assert_ne!(
        previous.fingerprint(&rules).unwrap(),
        current.fingerprint(&rules).unwrap()
    );
}

#[test]
fn completion_cannot_change_existing_report_quotes_receipts_derivations_or_no_action_evidence() {
    let previous = historical();
    for case in 0..12 {
        let mut current = later(&previous);
        let day = &mut current.input.days[1];
        let field = match case {
            0 => {
                day.report.as_mut().unwrap().report_hash = "f".repeat(64);
                "outcome_completion_report"
            }
            1 => {
                day.report.as_mut().unwrap().as_of += Duration::minutes(1);
                "outcome_completion_report"
            }
            2 => {
                day.observations[0].quote.as_mut().unwrap().raw_close = "101".into();
                "outcome_completion_quote"
            }
            3 => {
                let quote = day.observations[0].quote.as_mut().unwrap();
                quote.evidence.source_hash = "f".repeat(64);
                quote.reference.source_content_hash = "f".repeat(64);
                "outcome_completion_quote"
            }
            4 => {
                day.observations[0]
                    .quote
                    .as_mut()
                    .unwrap()
                    .evidence
                    .times
                    .ingested_at += Duration::hours(1);
                "outcome_completion_quote"
            }
            5 => {
                day.observations[0].derived.as_mut().unwrap().residual = Some("0.02".into());
                "outcome_completion_derived"
            }
            6 => {
                day.observations[0]
                    .actions
                    .as_mut()
                    .unwrap()
                    .events
                    .push(OutcomeActionEvent {
                        sequence: 0,
                        share_multiplier: "1".into(),
                        cash_per_pre_action_share: "1".into(),
                    });
                "outcome_completion_actions"
            }
            7 => {
                day.observations[0].quote = None;
                "outcome_completion_quote"
            }
            8 => {
                day.observations[0].derived = None;
                "outcome_completion_derived"
            }
            9 => {
                day.observations[0].actions = None;
                "outcome_completion_actions"
            }
            10 => {
                day.observations[0].actions.as_mut().unwrap().complete = false;
                "outcome_completion_actions"
            }
            _ => {
                day.report = None;
                for row in &mut day.observations {
                    row.quote = None;
                    row.derived = None;
                }
                "outcome_completion_report"
            }
        };
        rejects_transition(&successor(&previous, &current), &previous, &current, field);
    }
}

#[test]
fn completion_cannot_remove_a_previous_date_or_security_identity() {
    let previous = historical();
    let mut current = later(&previous);
    current.input.days.pop();
    rejects_transition(
        &successor(&previous, &current),
        &previous,
        &current,
        "outcome_completion_day",
    );
    let mut current = later(&previous);
    current.input.days[1].observations.pop();
    rejects_transition(
        &successor(&previous, &current),
        &previous,
        &current,
        "outcome_completion_security",
    );
}

#[test]
fn completion_preserves_existing_benchmark_and_special_valuation_facts() {
    let mut previous = historical();
    previous.input.plan.candidate.benchmark = OutcomeBenchmark::TotalReturnIndex {
        instrument_id: "TEST.total-return".into(),
        policy_version: "m3-outcome-index-total-return-v1".into(),
        contract_hash: "c".repeat(64),
    };
    previous.input.plan = OutcomePlan::new(
        previous.input.plan.candidate.clone(),
        previous.input.plan.calendar.clone(),
        previous.input.plan.available_closes.clone(),
        &OutcomeRules::baseline(),
    )
    .unwrap();
    for day in &mut previous.input.days {
        day.benchmark = Some(OutcomeBenchmarkPoint {
            instrument_id: "TEST.total-return".into(),
            contract_hash: "c".repeat(64),
            total_return_level: "100".into(),
            evidence: day.observations[0].quote.as_ref().unwrap().evidence.clone(),
        });
    }
    let marked_from_date = previous.input.days[0].session_date;
    let row = &mut previous.input.days[1].observations[0];
    let evidence = row.quote.take().unwrap().evidence;
    row.special = Some(OutcomeSpecialValuation::SuspendedMarked {
        raw_mark: "100".into(),
        marked_from_date,
        historical_status_hash: "d".repeat(64),
        valuation_source_hash: "e".repeat(64),
        policy_version: "m3-outcome-suspension-mark-v1".into(),
        evidence,
    });
    for case in 0..4 {
        let mut current = later(&previous);
        let field = match case {
            0 => {
                current.input.days[1]
                    .benchmark
                    .as_mut()
                    .unwrap()
                    .total_return_level = "110".into();
                "outcome_completion_benchmark"
            }
            1 => {
                current.input.days[1].benchmark = None;
                "outcome_completion_benchmark"
            }
            2 => {
                let Some(OutcomeSpecialValuation::SuspendedMarked { raw_mark, .. }) =
                    &mut current.input.days[1].observations[0].special
                else {
                    unreachable!()
                };
                *raw_mark = "101".into();
                "outcome_completion_special"
            }
            _ => {
                current.input.days[1].observations[0].special = None;
                "outcome_completion_special"
            }
        };
        rejects_transition(&successor(&previous, &current), &previous, &current, field);
    }
}

#[test]
fn completion_adds_context_dates_but_preserves_every_existing_dynamic_and_state_structure() {
    let mut previous = historical();
    previous.contexts.dynamic.push(dynamic(&previous, 0));
    let states = future_states(&previous);
    previous.contexts.states.push(states[0].clone());
    let mut current = later(&previous);
    current.contexts.dynamic.push(dynamic(&current, 1));
    current.contexts.states.push(states[1].clone());
    let rules = OutcomeRules::baseline();
    successor(&previous, &current)
        .validate_transition(&previous, &current, &rules)
        .unwrap();
    for case in 0..4 {
        let mut changed = current.clone();
        let field = match case {
            0 => {
                changed.contexts.dynamic[0]
                    .discovered
                    .push("TEST.NEW".into());
                "outcome_completion_dynamic"
            }
            1 => {
                changed.contexts.dynamic.remove(0);
                "outcome_completion_dynamic"
            }
            2 => {
                changed.contexts.states[0].state_run_id = Uuid::from_u128(1200);
                "outcome_completion_state"
            }
            _ => {
                changed.contexts.states.remove(0);
                "outcome_completion_state"
            }
        };
        rejects_transition(&successor(&previous, &changed), &previous, &changed, field);
    }
}

#[test]
fn transitions_bind_the_same_plan_and_the_actual_previous_input_evaluation() {
    let previous = historical();
    let mut current = later(&previous);
    let mut version = successor(&previous, &current);
    let descriptor = version.previous.as_mut().unwrap();
    descriptor.evaluation_as_of += Duration::microseconds(1);
    descriptor.visible_from = descriptor.evaluation_as_of;
    rejects_transition(&version, &previous, &current, "outcome_transition_parent");
    current.input.plan.candidate.benchmark = OutcomeBenchmark::Unavailable {
        reason: "synthetic different frozen contract".into(),
    };
    current.input.plan = OutcomePlan::new(
        current.input.plan.candidate.clone(),
        current.input.plan.calendar.clone(),
        current.input.plan.available_closes.clone(),
        &OutcomeRules::baseline(),
    )
    .unwrap();
    let mut version = successor(&previous, &current);
    assert_eq!(
        version
            .validate(&current, &OutcomeRules::baseline())
            .unwrap_err()
            .field,
        "outcome_previous_version"
    );
    version.previous.as_mut().unwrap().plan_hash = current.input.plan.content_hash.clone();
    rejects_transition(&version, &previous, &current, "outcome_transition_parent");
}

#[test]
fn correction_changes_facts_only_after_parent_visibility_and_by_server_known_time() {
    let previous = historical();
    let mut current = later(&previous);
    current.input.days[1].observations[0]
        .quote
        .as_mut()
        .unwrap()
        .raw_close = "110".into();
    let mut version = successor(&previous, &current);
    version.kind = OutcomeRevisionKind::Correction;
    let rules = OutcomeRules::baseline();
    for known in [
        None,
        Some(previous.input.evaluation_as_of - Duration::microseconds(1)),
        Some(previous.input.evaluation_as_of),
        Some(current.input.evaluation_as_of + Duration::microseconds(1)),
    ] {
        version.correction_known_at = known;
        assert_eq!(
            version
                .validate_transition(&previous, &current, &rules)
                .unwrap_err()
                .field,
            "outcome_correction_knowledge"
        );
    }
    // This timestamp represents the server's actual freeze in this synthetic test.
    version.correction_known_at = Some(current.input.evaluation_as_of);
    version
        .validate_transition(&previous, &current, &rules)
        .unwrap();
    let result = calculate_returns(&current.input, &rules, &mut || Ok(())).unwrap();
    assert_eq!(
        result.windows[0]
            .total_return
            .endpoint_return
            .value
            .as_deref(),
        Some("0.033333333333")
    );
    assert_eq!(version.visible_from, current.input.evaluation_as_of);
    assert!(version.visible_from > previous.input.evaluation_as_of);
    version.kind = OutcomeRevisionKind::Completion;
    assert_eq!(
        version.validate(&current, &rules).unwrap_err().field,
        "outcome_completion_knowledge"
    );
}

#[test]
fn completion_with_future_available_facts_stays_incomplete_until_a_later_evaluation() {
    let mut previous = historical();
    previous.input.days[1].observations[0].quote = None;
    let mut current = later(&previous);
    current.input.days[1].observations[0].quote = fixture().days[1].observations[0].quote.clone();
    let available = current.input.evaluation_as_of + Duration::microseconds(1);
    current.input.days[1].observations[0]
        .quote
        .as_mut()
        .unwrap()
        .evidence
        .times
        .version_published_at = TimeEvidence::Unverified {
        at: available,
        reason: "synthetic future public evidence".into(),
    };
    let rules = OutcomeRules::baseline();
    successor(&previous, &current)
        .validate_transition(&previous, &current, &rules)
        .unwrap();
    let result = calculate_returns(&current.input, &rules, &mut || Ok(())).unwrap();
    let endpoint = &result.windows[0].total_return.endpoint_return;
    assert_eq!(endpoint.status, OutcomeStatus::Incomplete);
    assert_eq!(endpoint.value, None);
    assert_eq!((endpoint.sample_count, endpoint.denominator), (2, 3));
    let mut visible = current.clone();
    visible.input.evaluation_as_of = available;
    successor(&current, &visible)
        .validate_transition(&current, &visible, &rules)
        .unwrap();
    let result = calculate_returns(&visible.input, &rules, &mut || Ok(())).unwrap();
    let endpoint = &result.windows[0].total_return.endpoint_return;
    assert_eq!(endpoint.status, OutcomeStatus::Observed);
    assert_eq!(endpoint.value.as_deref(), Some("0"));
    assert_eq!(endpoint.outcome_available_at, Some(available));
}

#[test]
fn version_identity_chronology_reason_and_microsecond_bounds_are_required() {
    let previous = historical();
    let current = later(&previous);
    let rules = OutcomeRules::baseline();
    for case in 0..9 {
        let mut version = successor(&previous, &current);
        match case {
            0 => version.previous = None,
            1 => version.previous.as_mut().unwrap().run_id = Uuid::nil(),
            2 => version.previous.as_mut().unwrap().result_hash = "invalid".into(),
            3 => version.previous.as_mut().unwrap().plan_hash = "f".repeat(64),
            4 => {
                version.previous.as_mut().unwrap().evaluation_as_of = current.input.evaluation_as_of
            }
            5 => {
                version.previous.as_mut().unwrap().visible_from =
                    current.input.evaluation_as_of + Duration::microseconds(1)
            }
            6 => version.visible_from += Duration::microseconds(1),
            7 => version.kind = OutcomeRevisionKind::Initial,
            _ => version.previous.as_mut().unwrap().visible_from -= Duration::microseconds(1),
        }
        assert!(version.validate(&current, &rules).is_err(), "case {case}");
    }
    let mut version = initial(&previous);
    version.correction_known_at = Some(previous.input.evaluation_as_of);
    assert_eq!(
        version.validate(&previous, &rules).unwrap_err().field,
        "outcome_initial_version"
    );
    version = initial(&previous);
    version.reason = "r".repeat(512);
    version.validate(&previous, &rules).unwrap();
    for reason in [
        String::new(),
        "   ".into(),
        "r".repeat(513),
        "界".repeat(171),
    ] {
        version.reason = reason;
        assert_eq!(
            version.validate(&previous, &rules).unwrap_err().field,
            "outcome_version.reason"
        );
    }
    for case in 0..4 {
        let mut version = successor(&previous, &current);
        match case {
            0 => version.visible_from += Duration::nanoseconds(1),
            1 => version.previous.as_mut().unwrap().evaluation_as_of += Duration::nanoseconds(1),
            2 => version.previous.as_mut().unwrap().visible_from += Duration::nanoseconds(1),
            _ => {
                version.kind = OutcomeRevisionKind::Correction;
                version.correction_known_at =
                    Some(current.input.evaluation_as_of - Duration::nanoseconds(1));
            }
        }
        assert_eq!(
            version.validate(&current, &rules).unwrap_err().code,
            "invalid_timestamp"
        );
    }
}

#[test]
fn total_data_budget_includes_contexts_and_wrapper_at_the_registered_boundary() {
    let rules = OutcomeRules::baseline();
    let mut data = historical();
    data.contexts.dynamic.push(dynamic(&data, 0));
    data.input.days[0].observations[0]
        .quote
        .as_mut()
        .unwrap()
        .evidence
        .times
        .version_first_seen_at = TimeEvidence::Missing { reason: "x".into() };
    let initial_bytes = serde_json::to_vec(&data).unwrap().len();
    let padding = rules.maximum_input_bytes - initial_bytes;
    let TimeEvidence::Missing { reason } = &mut data.input.days[0].observations[0]
        .quote
        .as_mut()
        .unwrap()
        .evidence
        .times
        .version_first_seen_at
    else {
        unreachable!()
    };
    // One allocation; all production size checks stream without buffering JSON.
    *reason = "x".repeat(2 + padding);
    reason.truncate(1 + padding);
    data.validate(&rules).unwrap();
    let TimeEvidence::Missing { reason } = &mut data.input.days[0].observations[0]
        .quote
        .as_mut()
        .unwrap()
        .evidence
        .times
        .version_first_seen_at
    else {
        unreachable!()
    };
    reason.push('x');
    // Each component still fits; only the combined immutable envelope exceeds.
    data.input.validate(&rules).unwrap();
    data.contexts.validate(&data.input, &rules).unwrap();
    let error = data.validate(&rules).unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.field.as_str()),
        ("capacity_exceeded", "outcome_data")
    );
}
