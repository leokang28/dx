use super::*;
use crate::domain::{
    state_inputs::tests::fixture,
    state_rules::ThemeState,
    state_tracking::{StateStatus, track_states},
};
fn value(frames: &[StateFeatureFrame], t: usize, m: StateMetric) -> &str {
    frames[t].metrics[&m].value.as_deref().unwrap()
}
#[test]
fn one_core_bounce_never_repairs_the_group_and_hold_uses_completed_sessions() {
    let mut input = fixture();
    for o in &mut input.days[1].observations {
        o.raw_close = Some("8".into());
        o.residual = Some("-0.03".into());
    }
    for (i, o) in input.days[2].observations.iter_mut().enumerate() {
        o.raw_close = Some(if i == 0 { "10" } else { "8" }.into());
    }
    for o in &mut input.days[3].observations {
        o.raw_close = Some("9".into());
    }
    for o in &mut input.days[4].observations {
        o.raw_close = Some("9.2".into());
    }
    let frames = state_features(&input, &StateRules::baseline()).unwrap();
    assert_eq!(value(&frames, 2, StateMetric::PriceRepair), "0.2");
    assert_eq!(value(&frames, 2, StateMetric::MemberRepair), "0.2");
    assert!(n::number(value(&frames, 2, StateMetric::CoreResilience)).unwrap() > Decimal::ZERO);
    assert_eq!(value(&frames, 3, StateMetric::RepairHold), "1");
    assert_eq!(value(&frames, 4, StateMetric::RepairHold), "2");
    let result = track_states(&input, &StateRules::baseline(), None).unwrap();
    assert_eq!(result.snapshots[1].state, ThemeState::Diverging);
    assert_eq!(result.snapshots[2].state, ThemeState::Diverging);
    assert_eq!(result.snapshots[3].state_status, StateStatus::Provisional);
    assert_eq!(result.snapshots[4].state, ThemeState::Recovering);
    assert_eq!(result.snapshots[4].state_status, StateStatus::Supported);
}
#[test]
fn initial_shares_remain_fixed_when_prices_diverge_and_new_members_arrive() {
    let mut input = fixture();
    input.days[1].observations[0].raw_close = Some("20".into());
    input.days[1].observations[1].raw_close = Some("5".into());
    input.days[2].observations[0].raw_close = Some("30".into());
    input.days[2].observations[1].raw_close = Some("5".into());
    let before = state_features(&input, &StateRules::baseline()).unwrap();
    assert_eq!(before[1].portfolio_value.value.as_deref(), Some("1.1"));
    assert_eq!(before[2].portfolio_value.value.as_deref(), Some("1.3"));
    let mut newcomer = input.pool[0].clone();
    newcomer.security_id = "TEST.000006.SZ".into();
    newcomer.confirmed_at = input.days[2].as_of;
    input.days[2].discovery.push(newcomer.security_id.clone());
    input.days[2].confirmed.push(newcomer.clone());
    let mut observation = input.days[2].observations[0].clone();
    observation.security_id = newcomer.security_id;
    observation.raw_close = Some("999999".into());
    input.days[2].observations.push(observation);
    let after = state_features(&input, &StateRules::baseline()).unwrap();
    assert_eq!(
        after[2].portfolio_value.value,
        before[2].portfolio_value.value
    );
    assert_eq!(after[2].diffusion.frozen_denominator, 5);
    assert_eq!(after[2].diffusion.discovered_count, 6);
    assert_eq!(after[2].diffusion.new_confirmed_count, 1);
    assert_eq!(
        value(&after, 2, StateMetric::Breadth),
        value(&before, 2, StateMetric::Breadth)
    );
    assert_eq!(after[2].activity_distribution.len(), 5);
}
#[test]
fn absent_observation_keeps_denominator_and_poisoned_repair_path_is_not_filled() {
    let mut input = fixture();
    for o in &mut input.days[1].observations {
        o.raw_close = Some("8".into());
        o.residual = Some("-0.03".into());
    }
    input.days[2].observations.pop();
    let frames = state_features(&input, &StateRules::baseline()).unwrap();
    assert_eq!(frames[2].diffusion.frozen_denominator, 5);
    assert_eq!(frames[2].diffusion.missing_count, 1);
    assert_eq!(frames[2].metrics[&StateMetric::Breadth].denominator, 5);
    assert_eq!(
        frames[2].metrics[&StateMetric::Breadth].status,
        MetricStatus::Unknown
    );
    assert_eq!(
        frames[3].metrics[&StateMetric::PriceRepair].status,
        MetricStatus::Unknown
    );
    assert_eq!(
        frames[3].metrics[&StateMetric::RepairHold].status,
        MetricStatus::Unknown
    );
    assert!(!frames[3].diffusion.continuity_known);
}
#[test]
fn nonpositive_repair_denominator_and_zero_amount_are_not_missing_or_zero_repair() {
    let mut input = fixture();
    for o in &mut input.days[1].observations {
        o.residual = Some("-0.03".into());
        o.amount_cny = Some("0".into());
    }
    let frames = state_features(&input, &StateRules::baseline()).unwrap();
    assert_eq!(
        frames[1].metrics[&StateMetric::PriceRepair].status,
        MetricStatus::NotApplicable
    );
    assert!(frames[1].metrics[&StateMetric::PriceRepair].value.is_none());
    assert_eq!(
        frames[1].metrics[&StateMetric::Concentration].status,
        MetricStatus::NotApplicable
    );
    assert_eq!(value(&frames, 1, StateMetric::Activity), "0");
}
#[test]
fn unknown_dynamic_confirmation_is_distinct_from_no_new_member() {
    let mut input = fixture();
    let known = state_features(&input, &StateRules::baseline()).unwrap();
    assert_eq!(value(&known, 1, StateMetric::NewConfirmed), "0");
    input.days[1].confirmation_complete = false;
    input.days[1].confirmation_source_hash = None;
    input.days[1].confirmed.clear();
    let unknown = state_features(&input, &StateRules::baseline()).unwrap();
    assert_eq!(
        unknown[1].metrics[&StateMetric::NewConfirmed].status,
        MetricStatus::Unknown
    );
    assert!(!unknown[1].diffusion.confirmation_complete);
}
#[test]
fn prices_use_factor_coordinates_without_mutating_raw_values_and_arithmetic_fails_closed() {
    let mut input = fixture();
    input.days[1].observations[0].raw_close = Some("5".into());
    input.days[1].observations[0].adj_factor = Some("2".into());
    let frames = state_features(&input, &StateRules::baseline()).unwrap();
    assert_eq!(frames[1].portfolio_value.value.as_deref(), Some("1"));
    assert_eq!(
        input.days[1].observations[0].raw_close.as_deref(),
        Some("5")
    );
    input.days[1].observations[0].raw_close = Some("9999999999999999999999999999".into());
    input.days[1].observations[0].adj_factor = Some("100".into());
    assert_eq!(
        state_features(&input, &StateRules::baseline())
            .unwrap_err()
            .code,
        "numeric_overflow"
    );
    assert_eq!(
        n::store(n::divide(n::number("0.000000000001").unwrap(), Decimal::from(2)).unwrap()),
        "0"
    );
    assert_eq!(
        n::store(n::divide(n::number("0.000000000003").unwrap(), Decimal::from(2)).unwrap()),
        "0.000000000002"
    );
    assert!(
        n::sum([
            n::number("9999999999999999999999999999").unwrap(),
            n::number("0.000000000001").unwrap()
        ])
        .is_err()
    );
}

#[test]
fn expired_core_evidence_cannot_be_extended_by_responsive_membership() {
    let mut input = fixture();
    input.pool[0].core_valid_until = Some(input.days[2].as_of);
    for row in &mut input.days[1].observations {
        row.raw_close = Some("8".into());
        row.residual = Some("-0.03".into());
    }
    let frames = state_features(&input, &StateRules::baseline()).unwrap();
    assert_eq!(
        frames[1].metrics[&StateMetric::CoreResilience].status,
        MetricStatus::Observed
    );
    assert_eq!(
        frames[2].metrics[&StateMetric::CoreResilience].status,
        MetricStatus::Unknown
    );
    assert_eq!(
        frames[2].metrics[&StateMetric::Breadth].status,
        MetricStatus::Observed
    );
    assert_eq!(frames[2].diffusion.frozen_denominator, 5);
}
