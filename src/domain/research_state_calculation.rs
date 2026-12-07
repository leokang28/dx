//! Reproduce the original registered exact-decimal state calculation without changing its inputs.
//! Physical source integrity and member independence are separate, required proofs.
use super::{
    error::Result,
    state_inputs::{StateInputs, conflict},
    state_rules::StateRules,
    state_tracking::{StateResult, StateSnapshot, track_states_cancellable},
};

pub const STATE_CALCULATION_POLICY: &str = "original-registered-state-calculation-v1";

/// The caller verifies the original source roots and actual predecessor first.
/// Unlike the M2 floating-point statistics, state arithmetic has a registered exact contract.
pub fn verify_recorded_state(
    input: &StateInputs,
    rules: &StateRules,
    previous: Option<&StateSnapshot>,
    recorded: &StateResult,
    cancelled: impl Fn() -> bool,
) -> Result<()> {
    rules.validate()?;
    recorded.validate_for(input, rules, previous)?;
    let reproduced = track_states_cancellable(input, rules, previous, cancelled)?;
    if reproduced.content_hash != recorded.content_hash {
        return Err(conflict("research_state_calculation"));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::domain::{
        policy::content_hash,
        state_features::MetricStatus,
        state_inputs::tests::fixture,
        state_rules::{StateMetric, ThemeState},
        state_tracking::{StateStatus, track_states},
    };

    // Deliberately coherent synthetic tampering: the original structural/hash validator accepts
    // these roots. Calculation verification must still reject a result not derived from its input.
    pub(crate) fn rehash_last(result: &mut StateResult) {
        let s = result.snapshots.last_mut().unwrap();
        s.content_hash = content_hash(&(
            &s.episode_id,
            s.provenance,
            s.mode,
            &s.policy_hash,
            &s.rule_hash,
            &s.source_hash,
            &s.previous_hash,
            s.state,
            s.state_status,
            s.changed_at,
            &s.frame,
            &s.evidence,
            &s.reasons,
        ))
        .unwrap();
        result.content_hash = result.fingerprint().unwrap();
    }

    #[test]
    fn research_state_calculation_retains_both_original_registered_rules() {
        let input = fixture();
        for version in ["m3-state-v1", "m3-state-v2"] {
            let rules = StateRules::registered(version).unwrap();
            let original = track_states(&input, &rules, None).unwrap();
            let before = serde_json::to_vec(&original).unwrap();
            verify_recorded_state(&input, &rules, None, &original, || false).unwrap();
            assert_eq!(serde_json::to_vec(&original).unwrap(), before);
        }
    }

    #[test]
    fn research_state_calculation_rejects_coherent_metrics_denominators_and_rule_results() {
        let input = fixture();
        let rules = StateRules::baseline();
        let original = track_states(&input, &rules, None).unwrap();
        for kind in 0..4 {
            let mut changed = original.clone();
            let last = changed.snapshots.last_mut().unwrap();
            match kind {
                0 => {
                    last.frame
                        .metrics
                        .get_mut(&StateMetric::AbnormalReturn)
                        .unwrap()
                        .value = Some("0.010000000001".into())
                }
                1 => last.frame.diffusion.frozen_denominator += 1,
                2 => {
                    last.state = ThemeState::Inactive;
                    last.state_status = StateStatus::Supported;
                }
                _ => last.evidence[0].consecutive_sessions += 1,
            }
            rehash_last(&mut changed);
            changed.validate_for(&input, &rules, None).unwrap();
            assert_eq!(
                verify_recorded_state(&input, &rules, None, &changed, || false)
                    .unwrap_err()
                    .field,
                "research_state_calculation"
            );
        }
    }

    #[test]
    fn research_state_calculation_unknown_empty_pool_cannot_be_rehashed_to_zero() {
        let mut input = fixture();
        input.pool.clear();
        for day in &mut input.days {
            day.observations.clear();
            day.confirmed.clear();
            day.independent_evidence = Some(false);
        }
        let rules = StateRules::baseline();
        let mut original = track_states(&input, &rules, None).unwrap();
        verify_recorded_state(&input, &rules, None, &original, || false).unwrap();
        let measure = original
            .snapshots
            .last_mut()
            .unwrap()
            .frame
            .metrics
            .get_mut(&StateMetric::AbnormalReturn)
            .unwrap();
        assert!(measure.value.is_none());
        assert_eq!(measure.denominator, 0);
        measure.value = Some("0".into());
        measure.status = MetricStatus::Observed;
        rehash_last(&mut original);
        original.validate_for(&input, &rules, None).unwrap();
        assert_eq!(
            verify_recorded_state(&input, &rules, None, &original, || false)
                .unwrap_err()
                .field,
            "research_state_calculation"
        );
    }

    #[test]
    fn research_state_calculation_cross_window_requires_the_original_previous_snapshot() {
        let input = fixture();
        let rules = StateRules::baseline();
        let mut first = input.clone();
        first.days.truncate(3);
        let previous = track_states(&first, &rules, None)
            .unwrap()
            .snapshots
            .pop()
            .unwrap();
        let mut next = input;
        next.days.drain(..3);
        let original = track_states(&next, &rules, Some(&previous)).unwrap();
        verify_recorded_state(&next, &rules, Some(&previous), &original, || false).unwrap();
        assert!(verify_recorded_state(&next, &rules, None, &original, || false).is_err());
    }

    #[test]
    fn research_state_calculation_cancellation_never_returns_partial_success() {
        let input = fixture();
        let rules = StateRules::baseline();
        let original = track_states(&input, &rules, None).unwrap();
        let calls = std::cell::Cell::new(0);
        let error = verify_recorded_state(&input, &rules, None, &original, || {
            calls.set(calls.get() + 1);
            calls.get() == 4
        })
        .unwrap_err();
        assert_eq!(error.code, "cancelled");
        assert_eq!(calls.get(), 4);
    }
}
