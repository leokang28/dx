//! Dynamic discovery and independently frozen state pools never alter the outcome portfolio.
use super::{
    episode_contract::digest,
    error::Result,
    outcome_inputs::OutcomeInputs,
    outcome_plan::{capacity, conflict, session_close},
    outcome_rules::OutcomeRules,
    policy::content_hash,
    record::Provenance,
    source_read::exchange_for_code,
    state_inputs::bounded_encoding,
    state_rules::StateRules,
    state_tracking::StateSnapshot,
    time::validate_timestamp,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeDynamicInput {
    pub session_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub episode_id: String,
    pub episode_run_id: Uuid,
    pub episode_run_hash: String,
    pub discovery_complete: bool,
    pub discovered: Vec<String>,
    pub member_run_id: Option<Uuid>,
    pub member_source_hash: Option<String>,
    pub confirmation_complete: bool,
    pub confirmed: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeFutureState {
    pub state_run_id: Uuid,
    /// Identity of the independently frozen state pool, not the outcome pool.
    pub pool_hash: String,
    pub pool: Vec<String>,
    pub snapshot: StateSnapshot,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeContexts {
    pub dynamic: Vec<OutcomeDynamicInput>,
    pub states: Vec<OutcomeFutureState>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeContextFrame {
    pub session_date: NaiveDate,
    pub dynamic_source: Option<OutcomeDynamicInput>,
    /// Unknown complete counts remain None, including absent or partial sources.
    pub discovered_count: Option<usize>,
    pub confirmed_count: Option<usize>,
    pub discovered_outside_candidate_count: Option<usize>,
    pub confirmed_outside_candidate_count: Option<usize>,
    pub future_state: Option<OutcomeFutureState>,
    pub state_pool_matches_candidate: Option<bool>,
    pub reasons: Vec<String>,
}
fn codes(values: &[String], p: Provenance, rules: &OutcomeRules) -> Result<()> {
    if values.len() > rules.maximum_members {
        return Err(capacity("outcome_context_members"));
    }
    if values.windows(2).any(|pair| pair[0] >= pair[1])
        || values.iter().any(|code| {
            !(p == Provenance::Synthetic
                && code.starts_with("TEST.")
                && code.len() > 5
                && code.len() <= 64)
                && exchange_for_code(code).is_err()
        })
    {
        return Err(conflict("outcome_context_members"));
    }
    Ok(())
}
impl OutcomeContexts {
    pub fn validate(&self, input: &OutcomeInputs, rules: &OutcomeRules) -> Result<()> {
        input.validate(rules)?;
        if self.dynamic.len() > rules.maximum_path_days
            || self.states.len() > rules.maximum_path_days
        {
            return Err(capacity("outcome_context_days"));
        }
        bounded_encoding(self, rules.maximum_input_bytes)?;
        let dates = input.path_dates(rules)?;
        let candidate = &input.plan.candidate;
        if self
            .dynamic
            .windows(2)
            .any(|w| w[0].session_date >= w[1].session_date)
            || self
                .states
                .windows(2)
                .any(|w| w[0].snapshot.frame.session_date >= w[1].snapshot.frame.session_date)
        {
            return Err(conflict("outcome_context_order"));
        }
        for day in &self.dynamic {
            validate_timestamp(day.as_of, "outcome_dynamic_as_of")?;
            if !dates.contains(&day.session_date)
                || day.as_of < session_close(day.session_date)?
                || day.as_of > input.evaluation_as_of
                || day
                    .as_of
                    .with_timezone(&chrono_tz::Asia::Shanghai)
                    .date_naive()
                    != day.session_date
                || day.episode_id != candidate.episode_id
                || day.episode_run_id.is_nil()
                || !digest(&day.episode_run_hash)
            {
                return Err(conflict("outcome_dynamic_context"));
            }
            codes(&day.discovered, candidate.provenance, rules)?;
            codes(&day.confirmed, candidate.provenance, rules)?;
            match (day.member_run_id, &day.member_source_hash) {
                (Some(id), Some(hash)) if !id.is_nil() && digest(hash) => {}
                (None, None) if !day.confirmation_complete && day.confirmed.is_empty() => {}
                _ => return Err(conflict("outcome_confirmation_source")),
            }
        }
        for state in &self.states {
            state
                .snapshot
                .validate(&StateRules::for_hash(&state.snapshot.rule_hash)?)?;
            let s = &state.snapshot;
            validate_timestamp(s.frame.as_of, "outcome_state_as_of")?;
            codes(&state.pool, candidate.provenance, rules)?;
            if state.state_run_id.is_nil()
                || state.pool_hash != content_hash(&state.pool)?
                || state.pool.len() != s.frame.diffusion.frozen_denominator
                || s.episode_id != candidate.episode_id
                || s.mode != candidate.mode
                || s.provenance != candidate.provenance
                || s.policy_hash != candidate.policy_hash
                || !dates.contains(&s.frame.session_date)
                || s.frame.as_of < session_close(s.frame.session_date)?
                || s.frame.as_of > input.evaluation_as_of
                || s.frame
                    .as_of
                    .with_timezone(&chrono_tz::Asia::Shanghai)
                    .date_naive()
                    != s.frame.session_date
            {
                return Err(conflict("outcome_future_state_context"));
            }
        }
        Ok(())
    }
    pub fn frames(
        &self,
        input: &OutcomeInputs,
        rules: &OutcomeRules,
    ) -> Result<Vec<OutcomeContextFrame>> {
        self.validate(input, rules)?;
        let pool = &input.plan.candidate.securities;
        input
            .path_dates(rules)?
            .into_iter()
            .map(|date| {
                let dynamic = self
                    .dynamic
                    .binary_search_by_key(&date, |d| d.session_date)
                    .ok()
                    .map(|i| &self.dynamic[i]);
                let state = self
                    .states
                    .binary_search_by_key(&date, |s| s.snapshot.frame.session_date)
                    .ok()
                    .map(|i| &self.states[i]);
                let discovered = dynamic
                    .filter(|d| d.discovery_complete)
                    .map(|d| &d.discovered);
                let confirmed = dynamic
                    .filter(|d| d.confirmation_complete)
                    .map(|d| &d.confirmed);
                let outside = |members: &Vec<String>| {
                    members
                        .iter()
                        .filter(|code| pool.binary_search(code).is_err())
                        .count()
                };
                let mut reasons = vec!["dynamic_and_state_pools_do_not_reweight_outcomes".into()];
                if discovered.is_none() {
                    reasons.push("complete_discovery_unavailable".into());
                }
                if confirmed.is_none() {
                    reasons.push("complete_confirmation_unavailable".into());
                }
                if state.is_none() {
                    reasons.push("future_state_not_supplied".into());
                }
                Ok(OutcomeContextFrame {
                    session_date: date,
                    dynamic_source: dynamic.cloned(),
                    discovered_count: discovered.map(Vec::len),
                    confirmed_count: confirmed.map(Vec::len),
                    discovered_outside_candidate_count: discovered.map(outside),
                    confirmed_outside_candidate_count: confirmed.map(outside),
                    future_state: state.cloned(),
                    state_pool_matches_candidate: state.map(|s| s.pool == *pool),
                    reasons,
                })
            })
            .collect()
    }
}
