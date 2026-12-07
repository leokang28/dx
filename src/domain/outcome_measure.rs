//! Missing, censored, inapplicable and genuine zero outcomes have different contracts.
use super::{
    error::Result,
    outcome_clock::{OutcomeClockStatus, OutcomeWindowClock},
    outcome_plan::conflict,
    state_numeric as n,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeStatus {
    Observed,
    AnchorPending,
    Pending,
    Incomplete,
    NotApplicable,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeMeasure {
    pub status: OutcomeStatus,
    pub value: Option<String>,
    pub sample_count: usize,
    pub denominator: usize,
    pub outcome_available_at: Option<DateTime<Utc>>,
    pub required_evidence_available_at: Option<DateTime<Utc>>,
    pub latest_received_at: Option<DateTime<Utc>>,
    pub time_limitations: Vec<String>,
    pub reasons: Vec<String>,
}
impl OutcomeMeasure {
    pub fn observed(
        value: Decimal,
        available_at: DateTime<Utc>,
        sample_count: usize,
        denominator: usize,
        clock: &OutcomeWindowClock,
    ) -> Result<Self> {
        let value = Self {
            status: OutcomeStatus::Observed,
            value: Some(n::store(value)),
            sample_count,
            denominator,
            outcome_available_at: Some(available_at),
            required_evidence_available_at: Some(available_at),
            latest_received_at: None,
            time_limitations: vec![],
            reasons: vec![],
        };
        value.validate(clock)?;
        Ok(value)
    }
    pub fn missing(
        clock: &OutcomeWindowClock,
        sample_count: usize,
        denominator: usize,
        reason: &str,
    ) -> Self {
        let status = if denominator == 0 {
            OutcomeStatus::NotApplicable
        } else {
            match clock.status {
                OutcomeClockStatus::AnchorPending => OutcomeStatus::AnchorPending,
                OutcomeClockStatus::Pending | OutcomeClockStatus::CalendarPending => {
                    OutcomeStatus::Pending
                }
                OutcomeClockStatus::Ended => OutcomeStatus::Incomplete,
            }
        };
        let mut reasons = clock.reasons.clone();
        reasons.push(reason.into());
        reasons.sort();
        reasons.dedup();
        Self {
            status,
            value: None,
            sample_count,
            denominator,
            outcome_available_at: None,
            required_evidence_available_at: None,
            latest_received_at: None,
            time_limitations: vec![],
            reasons,
        }
    }
    pub fn validate(&self, clock: &OutcomeWindowClock) -> Result<()> {
        if self.denominator > 10000
            || self.sample_count > self.denominator
            || (self.denominator == 0) != (self.status == OutcomeStatus::NotApplicable)
            || self.reasons.len() > 10000
            || self.time_limitations.len() > 100
            || self
                .time_limitations
                .iter()
                .any(|r| r.is_empty() || r.len() > 256)
            || self.reasons.iter().any(|r| r.is_empty() || r.len() > 256)
        {
            return Err(conflict("outcome_measure_counts"));
        }
        if let Some(received) = self.latest_received_at {
            validate_timestamp(received, "outcome_latest_received_at")?;
        }
        if let Some(required) = self.required_evidence_available_at {
            validate_timestamp(required, "outcome_required_evidence_available_at")?;
        }
        if self.status == OutcomeStatus::Observed {
            let (Some(value), Some(available), Some(end)) =
                (&self.value, self.outcome_available_at, clock.window_end)
            else {
                return Err(conflict("outcome_measure_value"));
            };
            validate_timestamp(available, "outcome_available_at")?;
            if clock.status != OutcomeClockStatus::Ended
                || available < end
                || available > clock.evaluation_as_of
                || self.denominator == 0
                || self.sample_count != self.denominator
                || self
                    .required_evidence_available_at
                    .is_none_or(|required| required > available)
                || n::store(n::number(value)?) != *value
            {
                return Err(conflict("outcome_measure_maturity"));
            }
        } else if self.value.is_some()
            || self.outcome_available_at.is_some()
            || self.required_evidence_available_at.is_some()
            || self.latest_received_at.is_some()
            || self.reasons.is_empty()
            || (self.status == OutcomeStatus::NotApplicable && self.denominator != 0)
            || (self.status != OutcomeStatus::NotApplicable
                && self.status
                    != match clock.status {
                        OutcomeClockStatus::AnchorPending => OutcomeStatus::AnchorPending,
                        OutcomeClockStatus::Pending | OutcomeClockStatus::CalendarPending => {
                            OutcomeStatus::Pending
                        }
                        OutcomeClockStatus::Ended => OutcomeStatus::Incomplete,
                    })
        {
            return Err(conflict("outcome_measure_missing"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        outcome_clock::outcome_clocks,
        outcome_plan::{OutcomePlan, tests::fixture},
        outcome_rules::OutcomeRules,
    };
    #[test]
    fn outcome_zero_is_observed_and_missing_or_empty_pools_never_become_zero() {
        let (candidate, calendar, closes) = fixture();
        let rules = OutcomeRules::baseline();
        let plan = OutcomePlan::new(candidate, calendar, closes, &rules).unwrap();
        let clocks =
            outcome_clocks(&plan, &rules, "2026-11-17T08:00:00Z".parse().unwrap()).unwrap();
        let clock = &clocks[0];
        let zero = OutcomeMeasure::observed(Decimal::ZERO, clock.window_end.unwrap(), 3, 3, clock)
            .unwrap();
        assert_eq!(zero.value.as_deref(), Some("0"));
        assert_eq!(zero.status, OutcomeStatus::Observed);
        let missing = OutcomeMeasure::missing(clock, 2, 3, "member_price_missing");
        missing.validate(clock).unwrap();
        assert_eq!(missing.status, OutcomeStatus::Incomplete);
        assert_eq!(missing.value, None);
        assert_eq!(missing.denominator, 3);
        let empty = OutcomeMeasure::missing(clock, 0, 0, "unmapped_candidate");
        empty.validate(clock).unwrap();
        assert_eq!(empty.status, OutcomeStatus::NotApplicable);
        assert_eq!(empty.value, None);
        let mut invalid_empty = empty.clone();
        invalid_empty.status = OutcomeStatus::Incomplete;
        assert!(invalid_empty.validate(clock).is_err());
        let mut invalid_nonempty = missing.clone();
        invalid_nonempty.status = OutcomeStatus::NotApplicable;
        assert!(invalid_nonempty.validate(clock).is_err());
        assert!(
            OutcomeMeasure::observed(Decimal::ZERO, clock.window_end.unwrap(), 2, 3, clock)
                .is_err()
        );
    }
    #[test]
    fn outcome_measure_rejects_pre_maturity_and_future_evidence_visibility() {
        let (candidate, calendar, closes) = fixture();
        let rules = OutcomeRules::baseline();
        let plan = OutcomePlan::new(candidate, calendar, closes, &rules).unwrap();
        let clocks =
            outcome_clocks(&plan, &rules, "2026-11-16T08:00:00Z".parse().unwrap()).unwrap();
        let clock = &clocks[0];
        for at in [
            clock.window_end.unwrap() - chrono::Duration::microseconds(1),
            clock.evaluation_as_of + chrono::Duration::microseconds(1),
        ] {
            assert!(OutcomeMeasure::observed(Decimal::ZERO, at, 3, 3, clock).is_err());
        }
        let waiting = &clocks[1];
        assert!(
            OutcomeMeasure::observed(Decimal::ZERO, waiting.window_end.unwrap(), 3, 3, waiting)
                .is_err()
        );
        let pending = OutcomeMeasure::missing(waiting, 0, 3, "future_prices_not_yet_visible");
        pending.validate(waiting).unwrap();
        assert_eq!(pending.status, OutcomeStatus::Pending);
    }
}
