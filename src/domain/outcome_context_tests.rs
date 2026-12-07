use super::{
    outcome_context::*, outcome_input_tests::fixture, outcome_plan::OutcomePlan,
    outcome_rules::OutcomeRules, policy::content_hash, state_inputs, state_rules::StateRules,
    state_tracking::track_states,
};
use uuid::Uuid;

#[test]
fn outcome_dynamic_counts_never_expand_frozen_portfolio_or_turn_unknown_into_zero() {
    let input = fixture();
    let rules = OutcomeRules::baseline();
    let mut context = OutcomeContexts::default();
    let empty = context.frames(&input, &rules).unwrap();
    assert_eq!(empty[1].discovered_count, None);
    assert_eq!(empty[1].confirmed_count, None);
    context.dynamic.push(OutcomeDynamicInput {
        session_date: input.days[1].session_date,
        as_of: input.days[1].report.as_ref().unwrap().as_of,
        episode_id: input.plan.candidate.episode_id.clone(),
        episode_run_id: Uuid::from_u128(70),
        episode_run_hash: "a".repeat(64),
        discovery_complete: true,
        discovered: vec!["TEST.A".into(), "TEST.NEW".into()],
        member_run_id: Some(Uuid::from_u128(71)),
        member_source_hash: Some("b".repeat(64)),
        confirmation_complete: true,
        confirmed: vec!["TEST.NEW".into()],
    });
    let frame = &context.frames(&input, &rules).unwrap()[1];
    assert_eq!(frame.discovered_count, Some(2));
    assert_eq!(frame.confirmed_count, Some(1));
    assert_eq!(frame.discovered_outside_candidate_count, Some(1));
    assert_eq!(frame.confirmed_outside_candidate_count, Some(1));
    assert_eq!(input.plan.total_weight_units, 3);
    context.dynamic[0].confirmation_complete = false;
    assert_eq!(
        context.frames(&input, &rules).unwrap()[1].confirmed_count,
        None
    );
    context.dynamic[0].confirmed.clear();
    context.dynamic[0].confirmation_complete = true;
    assert_eq!(
        context.frames(&input, &rules).unwrap()[1].confirmed_count,
        Some(0)
    );
    context.dynamic[0].member_source_hash = None;
    assert!(context.validate(&input, &rules).is_err());
}

#[test]
fn outcome_future_state_retains_its_own_pool_and_rejects_changed_identity_or_future_time() {
    let mut input = fixture();
    let rules = OutcomeRules::baseline();
    let mut state_input = state_inputs::tests::fixture();
    state_input.episode_id = input.plan.candidate.episode_id.clone();
    state_input.policy_hash = input.plan.candidate.policy_hash.clone();
    state_input
        .days
        .retain(|day| day.session_date >= input.plan.candidate.session_date);
    let states = track_states(&state_input, &StateRules::baseline(), None).unwrap();
    let pool = state_input
        .pool
        .iter()
        .map(|m| m.security_id.clone())
        .collect::<Vec<_>>();
    let mut context = OutcomeContexts {
        dynamic: vec![],
        states: vec![OutcomeFutureState {
            state_run_id: Uuid::from_u128(80),
            pool_hash: content_hash(&pool).unwrap(),
            pool,
            snapshot: states.snapshots[0].clone(),
        }],
    };
    let frames = context.frames(&input, &rules).unwrap();
    assert_eq!(frames[0].state_pool_matches_candidate, Some(false));
    assert_eq!(frames[0].future_state.as_ref().unwrap().pool.len(), 5);
    assert_eq!(input.plan.weights.len(), 3);
    let original_hash = context.states[0].pool_hash.clone();
    context.states[0].pool_hash = "0".repeat(64);
    assert!(context.validate(&input, &rules).is_err());
    context.states[0].pool_hash = original_hash;
    input.plan.candidate.securities = context.states[0].pool.clone();
    input.plan = OutcomePlan::new(
        input.plan.candidate,
        input.plan.calendar,
        input.plan.available_closes,
        &rules,
    )
    .unwrap();
    input.days.clear();
    assert_eq!(
        context.frames(&input, &rules).unwrap()[0].state_pool_matches_candidate,
        Some(true)
    );
    context.states = vec![OutcomeFutureState {
        snapshot: states.snapshots[1].clone(),
        ..context.states[0].clone()
    }];
    input.evaluation_as_of = input.plan.candidate.trigger_at;
    assert!(context.validate(&input, &rules).is_err());
}
