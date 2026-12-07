//! Deterministic priority, hysteresis and duration, evaluated only on the observed prefix.
use super::{
    error::Result,
    policy::content_hash,
    state_features::{MetricStatus, StateFeatureFrame, check_cancelled, state_features_with_prior},
    state_inputs::{StateInputs, bounded_encoding, conflict},
    state_numeric as n,
    state_rules::{Comparison, StateCondition, StatePredicate, StateRules, ThemeState},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Truth {
    True,
    False,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateStatus {
    Provisional,
    Supported,
    InsufficientData,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConditionEvidence {
    pub condition: StateCondition,
    pub truth: Truth,
    pub reasons: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PredicateEvidence {
    pub truth: Truth,
    pub groups: Vec<Vec<ConditionEvidence>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateRuleEvidence {
    pub state: ThemeState,
    pub allowed: bool,
    pub priority: u8,
    pub name: String,
    pub enter: PredicateEvidence,
    pub exit: PredicateEvidence,
    pub consecutive_sessions: usize,
    pub duration_required: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateSnapshot {
    pub episode_id: String,
    pub provenance: super::record::Provenance,
    pub mode: super::time::Mode,
    pub policy_hash: String,
    pub rule_hash: String,
    pub source_hash: String,
    pub previous_hash: Option<String>,
    pub state: ThemeState,
    pub state_status: StateStatus,
    pub changed_at: DateTime<Utc>,
    pub frame: StateFeatureFrame,
    pub evidence: Vec<StateRuleEvidence>,
    pub reasons: Vec<String>,
    pub content_hash: String,
}
impl StateSnapshot {
    fn fingerprint(&self) -> Result<String> {
        content_hash(&(
            &self.episode_id,
            self.provenance,
            self.mode,
            &self.policy_hash,
            &self.rule_hash,
            &self.source_hash,
            &self.previous_hash,
            self.state,
            self.state_status,
            self.changed_at,
            &self.frame,
            &self.evidence,
            &self.reasons,
        ))
    }
    pub fn validate(&self, rules: &StateRules) -> Result<()> {
        if self.rule_hash != rules.content_hash()?
            || !super::episode_contract::digest(&self.episode_id)
            || !super::episode_contract::digest(&self.source_hash)
            || !super::episode_contract::digest(&self.policy_hash)
            || self
                .previous_hash
                .as_ref()
                .is_some_and(|h| !super::episode_contract::digest(h))
            || self.changed_at > self.frame.as_of
            || self.content_hash != self.fingerprint()?
        {
            return Err(conflict("state_snapshot"));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateResult {
    pub provenance: super::record::Provenance,
    pub rule_version: String,
    pub rule_hash: String,
    pub input_hash: String,
    pub snapshots: Vec<StateSnapshot>,
    pub content_hash: String,
}
impl StateResult {
    pub fn fingerprint(&self) -> Result<String> {
        content_hash(&(
            self.provenance,
            &self.rule_version,
            &self.rule_hash,
            &self.input_hash,
            &self.snapshots,
        ))
    }
    pub fn validate_for(
        &self,
        input: &StateInputs,
        rules: &StateRules,
        previous: Option<&StateSnapshot>,
    ) -> Result<()> {
        input.validate(rules)?;
        bounded_encoding(self, rules.maximum_output_bytes)?;
        if self.rule_version != rules.version
            || self.rule_hash != rules.content_hash()?
            || self.input_hash != input.content_hash(rules)?
            || self.provenance != input.provenance
            || self.snapshots.len() != input.days.len()
            || self.content_hash != self.fingerprint()?
        {
            return Err(conflict("state_result"));
        }
        let mut parent = previous;
        for (snapshot, day) in self.snapshots.iter().zip(&input.days) {
            snapshot.validate(rules)?;
            if snapshot.episode_id != input.episode_id
                || snapshot.mode != input.mode
                || snapshot.policy_hash != input.policy_hash
                || snapshot.provenance != input.provenance
                || snapshot.frame.as_of != day.as_of
                || snapshot.frame.session_date != day.session_date
                || snapshot.previous_hash.as_deref() != parent.map(|p| p.content_hash.as_str())
            {
                return Err(conflict("state_result_source"));
            }
            parent = Some(snapshot);
        }
        Ok(())
    }
}
fn combine_all(values: impl IntoIterator<Item = Truth>) -> Truth {
    let mut result = Truth::True;
    for v in values {
        if v == Truth::False {
            return Truth::False;
        }
        if v == Truth::Unknown {
            result = Truth::Unknown;
        }
    }
    result
}
fn combine_any(values: impl IntoIterator<Item = Truth>) -> Truth {
    let mut result = Truth::False;
    for v in values {
        if v == Truth::True {
            return Truth::True;
        }
        if v == Truth::Unknown {
            result = Truth::Unknown;
        }
    }
    result
}
fn condition(
    c: &StateCondition,
    frames: &[StateFeatureFrame],
    t: usize,
) -> Result<ConditionEvidence> {
    let mut out = ConditionEvidence {
        condition: c.clone(),
        truth: Truth::Unknown,
        reasons: vec![],
    };
    if t + 1 < c.window_sessions {
        out.reasons.push("window_not_finished".into());
        return Ok(out);
    }
    let cutoff = n::number(&c.threshold)?;
    let mut values = Vec::new();
    for frame in &frames[t + 1 - c.window_sessions..=t] {
        let Some(metric) = frame.metrics.get(&c.metric) else {
            out.reasons.push("metric_missing".into());
            values.push(Truth::Unknown);
            continue;
        };
        if metric.status == MetricStatus::NotApplicable {
            values.push(Truth::False);
            out.reasons.extend(metric.reasons.clone());
            continue;
        }
        if metric.status != MetricStatus::Observed || metric.sample_count < c.minimum_samples {
            values.push(Truth::Unknown);
            out.reasons.extend(metric.reasons.clone());
            if metric.sample_count < c.minimum_samples {
                out.reasons.push("minimum_samples_not_met".into());
            }
            continue;
        }
        let Some(value) = metric.decimal()? else {
            values.push(Truth::Unknown);
            out.reasons.push("metric_missing".into());
            continue;
        };
        let matched = match c.operator {
            Comparison::Less => value < cutoff,
            Comparison::LessEqual => value <= cutoff,
            Comparison::Equal => value == cutoff,
            Comparison::GreaterEqual => value >= cutoff,
            Comparison::Greater => value > cutoff,
        };
        values.push(if matched { Truth::True } else { Truth::False });
    }
    out.truth = combine_all(values);
    out.reasons.sort();
    out.reasons.dedup();
    Ok(out)
}
fn predicate(
    p: &StatePredicate,
    frames: &[StateFeatureFrame],
    t: usize,
) -> Result<PredicateEvidence> {
    let groups = p
        .any
        .iter()
        .map(|g| {
            g.iter()
                .map(|c| condition(c, frames, t))
                .collect::<Result<Vec<_>>>()
        })
        .collect::<Result<Vec<_>>>()?;
    let truth = combine_any(
        groups
            .iter()
            .map(|g| combine_all(g.iter().map(|c| c.truth))),
    );
    Ok(PredicateEvidence { truth, groups })
}
fn evaluate(
    rules: &StateRules,
    frames: &[StateFeatureFrame],
    t: usize,
    previous: ThemeState,
    history: &[StateSnapshot],
) -> Result<Vec<StateRuleEvidence>> {
    rules
        .rules
        .iter()
        .map(|r| {
            let enter = predicate(&r.enter, frames, t)?;
            let exit = predicate(&r.exit, frames, t)?;
            let mut streak = 0;
            for i in (0..=t).rev() {
                if i < t && history[i].state_status == StateStatus::InsufficientData {
                    break;
                }
                if predicate(&r.enter, frames, i)?.truth != Truth::True {
                    break;
                }
                streak += 1;
                if streak >= r.minimum_duration_sessions {
                    break;
                }
            }
            Ok(StateRuleEvidence {
                state: r.state,
                allowed: r.allowed_from.contains(&previous),
                priority: r.priority,
                name: r.evidence_name.clone(),
                enter,
                exit,
                consecutive_sessions: streak,
                duration_required: r.minimum_duration_sessions,
            })
        })
        .collect()
}
fn choose(
    previous: ThemeState,
    evidence: &[StateRuleEvidence],
) -> (ThemeState, StateStatus, Vec<String>) {
    let current = evidence
        .iter()
        .find(|r| r.state == previous)
        .expect("complete rules");
    let mut waiting = false;
    for r in evidence {
        if !r.allowed || r.state == previous {
            continue;
        }
        let recover_graduate = previous == ThemeState::Recovering
            && matches!(
                r.state,
                ThemeState::Crowded | ThemeState::Expanding | ThemeState::Consolidating
            )
            && current.exit.truth == Truth::False
            && r.enter.truth == Truth::True;
        let can_leave =
            r.priority < current.priority || current.exit.truth == Truth::True || recover_graduate;
        if !can_leave {
            continue;
        }
        if r.enter.truth == Truth::Unknown {
            return (
                previous,
                StateStatus::InsufficientData,
                vec![format!("{}_evidence_unknown", r.name)],
            );
        }
        if r.enter.truth == Truth::True {
            if r.consecutive_sessions >= r.duration_required {
                let status = if matches!(r.state, ThemeState::Anomaly | ThemeState::Unobserved)
                    || r.state == ThemeState::Diverging
                {
                    StateStatus::Provisional
                } else {
                    StateStatus::Supported
                };
                return (r.state, status, vec![r.name.clone()]);
            }
            waiting = true;
        }
    }
    if current.enter.truth == Truth::Unknown || current.exit.truth == Truth::Unknown {
        return (
            previous,
            StateStatus::InsufficientData,
            vec!["current_state_evidence_unknown".into()],
        );
    }
    if waiting
        || (current.exit.truth == Truth::True)
        || (current.enter.truth == Truth::True
            && current.consecutive_sessions < current.duration_required)
    {
        return (
            previous,
            StateStatus::Provisional,
            vec!["transition_window_not_finished".into()],
        );
    }
    if matches!(
        previous,
        ThemeState::Anomaly | ThemeState::Unobserved | ThemeState::Diverging
    ) {
        return (
            previous,
            StateStatus::Provisional,
            vec![current.name.clone()],
        );
    }
    (
        previous,
        StateStatus::Supported,
        vec![if current.enter.truth == Truth::True {
            current.name.clone()
        } else {
            "hysteresis_retained".into()
        }],
    )
}

pub fn track_states(
    input: &StateInputs,
    rules: &StateRules,
    previous: Option<&StateSnapshot>,
) -> Result<StateResult> {
    track_states_cancellable(input, rules, previous, || false)
}

pub fn track_states_cancellable(
    input: &StateInputs,
    rules: &StateRules,
    previous: Option<&StateSnapshot>,
    cancelled: impl Fn() -> bool,
) -> Result<StateResult> {
    let frames = state_features_with_prior(input, rules, previous.map(|p| &p.frame), &cancelled)?;
    let input_hash = input.content_hash(rules)?;
    let rule_hash = rules.content_hash()?;
    if let Some(prior) = previous {
        prior.validate(rules)?;
        let next = input
            .calendar
            .trading_days()?
            .into_iter()
            .find(|d| *d > prior.frame.session_date);
        if prior.episode_id != input.episode_id
            || prior.provenance != input.provenance
            || prior.mode != input.mode
            || prior.policy_hash != input.policy_hash
            || prior.frame.as_of >= frames[0].as_of
            || input.calendar.days.get(&prior.frame.session_date) != Some(&true)
            || next != Some(frames[0].session_date)
        {
            return Err(conflict("state_predecessor"));
        }
        if prior.state == ThemeState::Inactive
            && input.days.iter().any(|d| d.candidate == Some(true))
        {
            return Err(conflict("inactive_requires_new_episode"));
        }
    }
    let mut snapshots: Vec<StateSnapshot> = Vec::new();
    for (t, frame) in frames.iter().enumerate() {
        check_cancelled(&cancelled)?;
        let prior = snapshots.last().or(previous);
        let prior_state =
            prior
                .map(|s| s.state)
                .unwrap_or(if input.days[0].candidate == Some(true) {
                    ThemeState::Anomaly
                } else {
                    ThemeState::Unobserved
                });
        if prior_state == ThemeState::Inactive && input.days[t].candidate == Some(true) {
            return Err(conflict("inactive_requires_new_episode"));
        }
        let evidence = evaluate(rules, &frames, t, prior_state, &snapshots)?;
        let (state, state_status, reasons) = choose(prior_state, &evidence);
        let changed_at = if state != prior_state {
            frame.as_of
        } else {
            prior.map(|s| s.changed_at).unwrap_or(frame.as_of)
        };
        let source_hash = content_hash(&(
            &input.episode_id,
            input.provenance,
            input.mode,
            &input.policy_hash,
            &input.prior_member_hash,
            input.prior_member_as_of,
            &input.pool,
            &input.calendar,
            &input.days[..=t],
        ))?;
        let mut snapshot = StateSnapshot {
            episode_id: input.episode_id.clone(),
            provenance: input.provenance,
            mode: input.mode,
            policy_hash: input.policy_hash.clone(),
            rule_hash: rule_hash.clone(),
            source_hash,
            previous_hash: prior.map(|s| s.content_hash.clone()),
            state,
            state_status,
            changed_at,
            frame: frame.clone(),
            evidence,
            reasons,
            content_hash: String::new(),
        };
        snapshot.content_hash = snapshot.fingerprint()?;
        snapshots.push(snapshot);
    }
    let mut result = StateResult {
        provenance: input.provenance,
        rule_version: rules.version.clone(),
        rule_hash,
        input_hash,
        snapshots,
        content_hash: "0".repeat(64),
    };
    bounded_encoding(&result, rules.maximum_output_bytes)?;
    result.content_hash = result.fingerprint()?;
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::state_inputs::tests::fixture;
    use crate::domain::state_rules::StateMetric;
    #[test]
    fn state_computation_stops_between_bounded_units_without_publishing_partial_result() {
        let input = fixture();
        let calls = std::cell::Cell::new(0usize);
        let error = track_states_cancellable(&input, &StateRules::baseline(), None, || {
            calls.set(calls.get() + 1);
            calls.get() == 4
        })
        .unwrap_err();
        assert_eq!(error.code, "cancelled");
        assert_eq!(calls.get(), 4);
    }
    #[test]
    fn state_prefix_is_immutable_and_later_values_do_not_rewrite_past_states() {
        let mut input = fixture();
        let rules = StateRules::baseline();
        let original = track_states(&input, &rules, None).unwrap();
        assert_eq!(original.snapshots[0].state, ThemeState::Emerging);
        assert_eq!(original.snapshots[0].state_status, StateStatus::Supported);
        input.days[5].observations[0].z = Some("-99".into());
        let changed = track_states(&input, &rules, None).unwrap();
        for t in 0..5 {
            assert_eq!(
                original.snapshots[t].content_hash,
                changed.snapshots[t].content_hash
            );
        }
        assert_ne!(original.input_hash, changed.input_hash);
        assert_eq!(
            changed.content_hash,
            track_states(&input, &rules, None).unwrap().content_hash
        );
    }
    #[test]
    fn missing_data_preserves_state_and_change_time_then_decline_needs_three_sessions() {
        let mut input = fixture();
        let rules = StateRules::baseline();
        // Full observations turn weak, but one day is missing: it must break the duration streak.
        for d in &mut input.days[1..] {
            for o in &mut d.observations {
                o.z = Some("0".into());
                o.amount_cny = Some("70".into());
                o.residual = Some("0".into());
            }
        }
        input.days[3].observations.pop();
        let out = track_states(&input, &rules, None).unwrap();
        let first = &out.snapshots[0];
        assert_eq!(out.snapshots[3].state, first.state);
        assert_eq!(out.snapshots[3].state_status, StateStatus::InsufficientData);
        assert_eq!(out.snapshots[3].changed_at, first.changed_at);
        assert_ne!(out.snapshots[5].state, ThemeState::Declining);
        assert_eq!(out.snapshots[6].state, ThemeState::Declining);
        assert_eq!(out.snapshots[6].state_status, StateStatus::Supported);
    }
    #[test]
    fn hysteresis_preserves_emergence_between_enter_and_exit() {
        let mut input = fixture();
        for d in &mut input.days[1..] {
            for o in &mut d.observations[2..] {
                o.z = Some("0".into());
            }
        }
        let out = track_states(&input, &StateRules::baseline(), None).unwrap();
        assert_eq!(
            out.snapshots[1].frame.metrics[&StateMetric::Breadth]
                .value
                .as_deref(),
            Some("0.4")
        );
        assert_eq!(out.snapshots[1].state, ThemeState::Emerging);
        assert_eq!(out.snapshots[1].changed_at, out.snapshots[0].changed_at);
        assert!(
            out.snapshots[1]
                .reasons
                .contains(&"hysteresis_retained".into())
        );
    }

    #[test]
    fn registered_jumps_cover_expansion_crowding_consolidation_and_inactivity() {
        let rules = StateRules::baseline();
        let mut input = fixture();
        for (t, active) in [(0, 3), (1, 4)] {
            for row in &mut input.days[t].observations[active..] {
                row.z = Some("0".into());
            }
        }
        let freeze = input.days[0].as_of;
        for (t, day) in input.days.iter_mut().enumerate().skip(1) {
            let mut new = input.pool[0].clone();
            new.security_id = "TEST.000006.SZ".into();
            new.confirmed_at = freeze + chrono::Duration::minutes(1);
            day.discovery.push(new.security_id.clone());
            day.confirmed.push(new);
            for row in &mut day.observations {
                row.amount_cny = Some(if t == 1 { "120" } else { "140" }.into());
            }
        }
        let expanded = track_states(&input, &rules, None).unwrap();
        assert_ne!(expanded.snapshots[1].state, ThemeState::Expanding);
        assert_eq!(expanded.snapshots[2].state, ThemeState::Expanding);
        assert_eq!(expanded.snapshots[2].frame.diffusion.frozen_denominator, 5);

        let mut input = fixture();
        for row in &mut input.days[1].observations {
            row.raw_close = Some("12".into());
            row.amount_cny = Some("250".into());
        }
        let crowded = track_states(&input, &rules, None).unwrap();
        assert_eq!(crowded.snapshots[1].state, ThemeState::Crowded);
        assert!(
            crowded.snapshots[1]
                .reasons
                .contains(&"trading_crowding_proxy".into())
        );

        let mut input = fixture();
        for day in &mut input.days[1..] {
            for row in &mut day.observations {
                row.residual = Some("0".into());
            }
            for row in &mut day.observations[2..] {
                row.z = Some("0".into());
            }
        }
        let consolidating = track_states(&input, &rules, None).unwrap();
        assert_ne!(consolidating.snapshots[1].state, ThemeState::Consolidating);
        assert_eq!(consolidating.snapshots[2].state, ThemeState::Consolidating);

        let mut input = fixture();
        for day in &mut input.days[1..] {
            day.candidate = Some(false);
            for row in &mut day.observations {
                row.z = Some("0".into());
            }
        }
        let inactive = track_states(&input, &rules, None).unwrap();
        assert_ne!(inactive.snapshots[2].state, ThemeState::Inactive);
        assert_eq!(inactive.snapshots[3].state, ThemeState::Inactive);
        input.days[5].candidate = Some(true);
        assert_eq!(
            track_states(&input, &rules, None).unwrap_err().field,
            "inactive_requires_new_episode"
        );
    }

    #[test]
    fn unknown_evidence_is_not_false_and_unobserved_anomaly_remain_explicit() {
        let mut input = fixture();
        let rules = StateRules::baseline();
        for day in &mut input.days {
            day.candidate = Some(false);
            day.independent_evidence = Some(false);
        }
        let unobserved = track_states(&input, &rules, None).unwrap();
        assert!(
            unobserved
                .snapshots
                .iter()
                .all(|s| s.state == ThemeState::Unobserved)
        );
        for day in &mut input.days {
            day.candidate = Some(true);
        }
        let anomaly = track_states(&input, &rules, None).unwrap();
        assert!(
            anomaly
                .snapshots
                .iter()
                .all(|s| s.state == ThemeState::Anomaly)
        );
        input.days[1].independent_evidence = None;
        let unknown = track_states(&input, &rules, None).unwrap();
        assert_eq!(
            unknown.snapshots[1].state_status,
            StateStatus::InsufficientData
        );
        assert_eq!(
            unknown.snapshots[1].changed_at,
            unknown.snapshots[0].changed_at
        );
    }

    #[test]
    fn cross_window_prior_requires_same_episode_policy_provenance_and_consecutive_calendar() {
        let input = fixture();
        let rules = StateRules::baseline();
        let mut first = input.clone();
        first.days.truncate(3);
        let prior = track_states(&first, &rules, None)
            .unwrap()
            .snapshots
            .pop()
            .unwrap();
        let mut next = input.clone();
        next.days.drain(..3);
        let out = track_states(&next, &rules, Some(&prior)).unwrap();
        assert_eq!(
            out.snapshots[0].previous_hash.as_deref(),
            Some(prior.content_hash.as_str())
        );
        assert_eq!(out.snapshots[0].changed_at, prior.changed_at);
        for kind in 0..5 {
            let mut bad = next.clone();
            let mut bad_prior = prior.clone();
            match kind {
                0 => bad.policy_hash = "f".repeat(64),
                1 => bad.episode_id = "a".repeat(64),
                2 => {
                    bad.days.remove(0);
                }
                3 => bad_prior.provenance = super::super::record::Provenance::Source,
                _ => bad_prior.content_hash = "d".repeat(64),
            }
            assert!(
                track_states(&bad, &rules, Some(&bad_prior)).is_err(),
                "{kind}"
            );
        }
    }

    #[test]
    fn insufficient_days_cannot_contribute_to_later_supported_duration() {
        let mut input = fixture();
        for day in &mut input.days[1..] {
            for row in &mut day.observations {
                row.z = Some("0".into());
                row.amount_cny = Some("70".into());
            }
        }
        input.days[1].candidate = None;
        input.days[2].candidate = None;
        let out = track_states(&input, &StateRules::baseline(), None).unwrap();
        assert_eq!(out.snapshots[1].state_status, StateStatus::InsufficientData);
        assert_eq!(out.snapshots[2].state_status, StateStatus::InsufficientData);
        assert_ne!(out.snapshots[3].state, ThemeState::Declining);
        assert_eq!(out.snapshots[5].state, ThemeState::Declining);
    }

    #[test]
    fn truncated_new_calendar_cannot_hide_an_omitted_exchange_session() {
        let input = fixture();
        let rules = StateRules::baseline();
        let mut first = input.clone();
        first.days.truncate(1);
        let prior = track_states(&first, &rules, None)
            .unwrap()
            .snapshots
            .pop()
            .unwrap();
        let mut next = input;
        next.days.drain(..2);
        next.calendar.from = next.days[0].session_date;
        next.calendar
            .days
            .retain(|date, _| *date >= next.calendar.from);
        next.calendar.source_content_hash = content_hash(&next.calendar.days).unwrap();
        next.validate(&rules).unwrap();
        assert_eq!(
            track_states(&next, &rules, Some(&prior)).unwrap_err().field,
            "state_predecessor"
        );
    }

    #[test]
    fn cross_window_day_zero_computes_changes_from_prior_and_recovering_can_graduate() {
        let rules = StateRules::baseline();
        let input = fixture();
        let mut first = input.clone();
        first.days.truncate(3);
        let prior = track_states(&first, &rules, None)
            .unwrap()
            .snapshots
            .pop()
            .unwrap();
        let mut next = input.clone();
        next.days.drain(..3);
        let out = track_states(&next, &rules, Some(&prior)).unwrap();
        assert_eq!(
            out.snapshots[0].frame.metrics[&StateMetric::BreadthChange].status,
            crate::domain::state_features::MetricStatus::Observed
        );
        assert_eq!(
            out.snapshots[0].frame.metrics[&StateMetric::ActivityChange].status,
            crate::domain::state_features::MetricStatus::Observed
        );

        // Verify Recovering can graduate cleanly into Crowded when healthy conditions hold.
        let mut rec_prior = prior;
        rec_prior.state = ThemeState::Recovering;
        rec_prior.content_hash = rec_prior.fingerprint().unwrap();
        let mut surge = input;
        surge.days.drain(..3);
        for row in &mut surge.days[0].observations {
            row.raw_close = Some("10".into());
        }
        for row in &mut surge.days[1].observations {
            row.raw_close = Some("12".into());
            row.amount_cny = Some("250".into());
        }
        let graduated = track_states(&surge, &rules, Some(&rec_prior)).unwrap();
        assert_eq!(graduated.snapshots[1].state, ThemeState::Crowded);
    }
}
