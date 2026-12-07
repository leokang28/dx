//! Append-only outcome versions. Persistence binds the actual parent result and
//! enforces one initial version / one successor; these checks do not claim that.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    outcome_context::OutcomeContexts,
    outcome_inputs::OutcomeInputs,
    outcome_rules::OutcomeRules,
    policy::content_hash,
    state_inputs::bounded_encoding,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeData {
    pub input: OutcomeInputs,
    pub contexts: OutcomeContexts,
}

impl OutcomeData {
    pub fn validate(&self, rules: &OutcomeRules) -> Result<()> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_input_bytes).map_err(|mut error| {
            error.field = "outcome_data".into();
            error
        })?;
        // Context validation validates this exact input first, before its own checks.
        self.contexts.validate(&self.input, rules)
    }

    pub fn fingerprint(&self, rules: &OutcomeRules) -> Result<String> {
        self.validate(rules)?;
        content_hash(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeRevisionKind {
    Initial,
    Completion,
    Correction,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomePrevious {
    pub run_id: Uuid,
    /// The store must bind this to the actual sealed previous result.
    pub result_hash: String,
    pub plan_hash: String,
    pub evaluation_as_of: DateTime<Utc>,
    pub visible_from: DateTime<Utc>,
    /// Cumulative floor from the sealed parent's entire correction ancestry.
    pub correction_floor: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeVersion {
    pub kind: OutcomeRevisionKind,
    pub previous: Option<OutcomePrevious>,
    pub visible_from: DateTime<Utc>,
    /// Supplied by the server's actual correction freeze, never a user clock.
    /// This pure domain contract does not read the wall clock or prove its origin.
    pub correction_known_at: Option<DateTime<Utc>>,
    pub reason: String,
}

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "outcome version, frozen parent or retained facts differ",
    )
}

fn retained<T: Serialize>(previous: &Option<T>, current: &Option<T>, field: &str) -> Result<()> {
    if let Some(previous) = previous {
        let current = current.as_ref().ok_or_else(|| conflict(field))?;
        if content_hash(previous)? != content_hash(current)? {
            return Err(conflict(field));
        }
    }
    Ok(())
}

impl OutcomeVersion {
    pub fn knowledge_floor(&self) -> Option<DateTime<Utc>> {
        self.correction_known_at
            .into_iter()
            .chain(self.previous.as_ref().and_then(|p| p.correction_floor))
            .max()
    }
    pub fn validate(&self, data: &OutcomeData, rules: &OutcomeRules) -> Result<()> {
        data.validate(rules)?;
        validate_timestamp(self.visible_from, "outcome_version.visible_from")?;
        if let Some(known) = self.correction_known_at {
            validate_timestamp(known, "outcome_version.correction_known_at")?;
        }
        if self.reason.trim().is_empty() || self.reason.len() > 512 {
            return Err(DomainError::invalid(
                "outcome_version.reason",
                "nonempty reason of at most 512 bytes required",
            ));
        }
        let evaluation = data.input.evaluation_as_of;
        if self.visible_from != evaluation {
            return Err(conflict("outcome_version_visibility"));
        }
        if self.kind == OutcomeRevisionKind::Initial {
            if self.previous.is_some() || self.correction_known_at.is_some() {
                return Err(conflict("outcome_initial_version"));
            }
            return Ok(());
        }
        let previous = self
            .previous
            .as_ref()
            .ok_or_else(|| conflict("outcome_previous_version"))?;
        validate_timestamp(
            previous.evaluation_as_of,
            "outcome_previous.evaluation_as_of",
        )?;
        validate_timestamp(previous.visible_from, "outcome_previous.visible_from")?;
        if let Some(floor) = previous.correction_floor {
            validate_timestamp(floor, "outcome_previous.correction_floor")?;
            if floor > previous.visible_from {
                return Err(conflict("outcome_previous_correction_floor"));
            }
        }
        if previous.run_id.is_nil()
            || !digest(&previous.result_hash)
            || !digest(&previous.plan_hash)
            || previous.plan_hash != data.input.plan.content_hash
            || previous.visible_from != previous.evaluation_as_of
            || evaluation <= previous.evaluation_as_of
            || self.visible_from < previous.visible_from
        {
            return Err(conflict("outcome_previous_version"));
        }
        match self.kind {
            OutcomeRevisionKind::Completion if self.correction_known_at.is_some() => {
                Err(conflict("outcome_completion_knowledge"))
            }
            OutcomeRevisionKind::Correction
                if self
                    .correction_known_at
                    .is_none_or(|known| known <= previous.visible_from || known > evaluation) =>
            {
                Err(conflict("outcome_correction_knowledge"))
            }
            _ => Ok(()),
        }
    }

    /// Completion may fill absent facts and add dates, but cannot rewrite any
    /// stored fact, including explicit complete no-action coverage. Corrections
    /// may change facts only within the same immutable plan and knowledge gate.
    pub fn validate_transition(
        &self,
        previous_data: &OutcomeData,
        current_data: &OutcomeData,
        rules: &OutcomeRules,
    ) -> Result<()> {
        self.validate(current_data, rules)?;
        previous_data.validate(rules)?;
        let previous = self
            .previous
            .as_ref()
            .ok_or_else(|| conflict("outcome_previous_version"))?;
        if previous_data.input.plan.content_hash != current_data.input.plan.content_hash
            || previous.evaluation_as_of != previous_data.input.evaluation_as_of
        {
            return Err(conflict("outcome_transition_parent"));
        }
        if self.kind == OutcomeRevisionKind::Correction {
            return Ok(());
        }
        for before in &previous_data.input.days {
            let after = current_data
                .input
                .days
                .binary_search_by_key(&before.session_date, |day| day.session_date)
                .ok()
                .map(|index| &current_data.input.days[index])
                .ok_or_else(|| conflict("outcome_completion_day"))?;
            // Compare all report coordinates as well as its sealed report_hash.
            retained(&before.report, &after.report, "outcome_completion_report")?;
            retained(
                &before.benchmark,
                &after.benchmark,
                "outcome_completion_benchmark",
            )?;
            for old in &before.observations {
                let new = after
                    .observations
                    .binary_search_by(|row| row.security_id.cmp(&old.security_id))
                    .ok()
                    .map(|index| &after.observations[index])
                    .ok_or_else(|| conflict("outcome_completion_security"))?;
                retained(&old.quote, &new.quote, "outcome_completion_quote")?;
                retained(&old.derived, &new.derived, "outcome_completion_derived")?;
                retained(&old.actions, &new.actions, "outcome_completion_actions")?;
                retained(&old.special, &new.special, "outcome_completion_special")?;
            }
        }
        for before in &previous_data.contexts.dynamic {
            let after = current_data
                .contexts
                .dynamic
                .binary_search_by_key(&before.session_date, |day| day.session_date)
                .ok()
                .map(|index| &current_data.contexts.dynamic[index])
                .ok_or_else(|| conflict("outcome_completion_dynamic"))?;
            if content_hash(before)? != content_hash(after)? {
                return Err(conflict("outcome_completion_dynamic"));
            }
        }
        for before in &previous_data.contexts.states {
            let after = current_data
                .contexts
                .states
                .binary_search_by_key(&before.snapshot.frame.session_date, |state| {
                    state.snapshot.frame.session_date
                })
                .ok()
                .map(|index| &current_data.contexts.states[index])
                .ok_or_else(|| conflict("outcome_completion_state"))?;
            if content_hash(before)? != content_hash(after)? {
                return Err(conflict("outcome_completion_state"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "outcome_version_tests.rs"]
mod tests;
