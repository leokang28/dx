//! Exchange-session maturity is separate from whether the required price evidence exists.
use super::{
    error::Result,
    outcome_plan::{OutcomePlan, conflict},
    outcome_rules::OutcomeRules,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeClockStatus {
    AnchorPending,
    CalendarPending,
    Pending,
    Ended,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeCensoring {
    None,
    RightCensored,
    CalendarUnknown,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeWindowClock {
    pub horizon: usize,
    pub evaluation_as_of: DateTime<Utc>,
    pub planned_anchor_at: Option<DateTime<Utc>>,
    pub window_end: Option<DateTime<Utc>>,
    pub status: OutcomeClockStatus,
    pub censoring: OutcomeCensoring,
    pub reasons: Vec<String>,
}
pub fn outcome_clocks(
    plan: &OutcomePlan,
    rules: &OutcomeRules,
    evaluation_as_of: DateTime<Utc>,
) -> Result<Vec<OutcomeWindowClock>> {
    plan.validate(rules)?;
    validate_timestamp(evaluation_as_of, "evaluation_as_of")?;
    if evaluation_as_of < plan.candidate.trigger_at {
        return Err(conflict("outcome_evaluation_clock"));
    }
    Ok(plan
        .windows
        .iter()
        .map(|window| {
            let (status, censoring, reason) =
                match (plan.anchor.planned_close_at, window.window_end) {
                    (None, _) => (
                        OutcomeClockStatus::CalendarPending,
                        OutcomeCensoring::CalendarUnknown,
                        Some("anchor_calendar_missing"),
                    ),
                    (Some(anchor), _) if anchor > evaluation_as_of => (
                        OutcomeClockStatus::AnchorPending,
                        OutcomeCensoring::RightCensored,
                        Some("anchor_close_not_reached"),
                    ),
                    (Some(_), None) => (
                        OutcomeClockStatus::CalendarPending,
                        OutcomeCensoring::CalendarUnknown,
                        Some("window_calendar_missing"),
                    ),
                    (Some(_), Some(end)) if end > evaluation_as_of => (
                        OutcomeClockStatus::Pending,
                        OutcomeCensoring::RightCensored,
                        Some("window_not_finished"),
                    ),
                    (Some(_), Some(_)) => (OutcomeClockStatus::Ended, OutcomeCensoring::None, None),
                };
            OutcomeWindowClock {
                horizon: window.horizon,
                evaluation_as_of,
                planned_anchor_at: plan.anchor.planned_close_at,
                window_end: window.window_end,
                status,
                censoring,
                reasons: reason.into_iter().map(str::to_owned).collect(),
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{outcome_plan::tests::fixture, policy::content_hash};
    #[test]
    fn outcome_clock_right_censors_before_the_registered_endpoint_and_ends_at_close() {
        let (candidate, calendar, closes) = fixture();
        let rules = OutcomeRules::baseline();
        let plan = OutcomePlan::new(candidate, calendar, closes, &rules).unwrap();
        let before = "2026-11-16T06:59:59.999999Z".parse().unwrap();
        let waiting = outcome_clocks(&plan, &rules, before).unwrap();
        assert!(
            waiting
                .iter()
                .all(|w| w.status == OutcomeClockStatus::Pending
                    && w.censoring == OutcomeCensoring::RightCensored)
        );
        let at = outcome_clocks(&plan, &rules, "2026-11-16T07:00:00Z".parse().unwrap()).unwrap();
        assert_eq!(at[0].status, OutcomeClockStatus::Ended);
        assert_eq!(at[0].censoring, OutcomeCensoring::None);
        assert_eq!(at[1].status, OutcomeClockStatus::Pending);
        assert!(
            outcome_clocks(
                &plan,
                &rules,
                plan.candidate.trigger_at - chrono::Duration::microseconds(1)
            )
            .is_err()
        );
    }
    #[test]
    fn outcome_clock_holidays_shift_endpoints_and_security_halts_cannot_pause_them() {
        let (candidate, mut calendar, closes) = fixture();
        let rules = OutcomeRules::baseline();
        calendar.days.insert("2026-11-16".parse().unwrap(), false);
        calendar.source_content_hash = content_hash(&calendar.days).unwrap();
        let plan = OutcomePlan::new(candidate, calendar, closes, &rules).unwrap();
        assert_eq!(plan.windows[0].end_date.unwrap().to_string(), "2026-11-17");
        // Maturity accepts no security-specific halt switch: a missing valuation only limits results.
        let at = outcome_clocks(&plan, &rules, "2026-11-17T07:00:00Z".parse().unwrap()).unwrap();
        assert_eq!(at[0].status, OutcomeClockStatus::Ended);
        assert_eq!(plan.total_weight_units, 3);
    }
    #[test]
    fn outcome_clock_distinguishes_a_future_anchor_from_unknown_calendar_coverage() {
        let (candidate, mut calendar, mut closes) = fixture();
        let rules = OutcomeRules::baseline();
        closes[0].times.ingested_at = candidate.trigger_at + chrono::Duration::days(5);
        let plan =
            OutcomePlan::new(candidate.clone(), calendar.clone(), closes.clone(), &rules).unwrap();
        let clocks = outcome_clocks(&plan, &rules, candidate.trigger_at).unwrap();
        assert!(
            clocks
                .iter()
                .all(|w| w.status == OutcomeClockStatus::AnchorPending)
        );
        let clocks =
            outcome_clocks(&plan, &rules, "2026-11-17T07:00:00Z".parse().unwrap()).unwrap();
        assert_eq!(clocks[0].status, OutcomeClockStatus::Ended);
        calendar.to = candidate.session_date.succ_opt().unwrap();
        calendar.days.retain(|d, _| *d < calendar.to);
        calendar.source_content_hash = content_hash(&calendar.days).unwrap();
        let plan = OutcomePlan::new(candidate.clone(), calendar, closes, &rules).unwrap();
        let clocks = outcome_clocks(&plan, &rules, candidate.trigger_at).unwrap();
        assert!(
            clocks
                .iter()
                .all(|w| w.status == OutcomeClockStatus::CalendarPending
                    && w.censoring == OutcomeCensoring::CalendarUnknown)
        );
    }
}
