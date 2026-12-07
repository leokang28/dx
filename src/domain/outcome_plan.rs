//! Candidate membership and daily label clocks are immutable, independent of future prices.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    market_rules::CalendarSnapshot,
    outcome_rules::OutcomeRules,
    policy::content_hash,
    record::Provenance,
    source_read::exchange_for_code,
    state_inputs::bounded_encoding,
    time::{Mode, VersionTimes, availability, validate_timestamp},
};
use chrono::{DateTime, NaiveDate, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

pub(crate) fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "outcome source, frozen plan or version differs",
    )
}
pub(crate) fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "outcome exceeds registered budget",
    )
}
pub fn session_close(date: NaiveDate) -> Result<DateTime<Utc>> {
    chrono_tz::Asia::Shanghai
        .from_local_datetime(
            &date
                .and_hms_opt(15, 0, 0)
                .ok_or_else(|| conflict("outcome_close"))?,
        )
        .single()
        .map(|t| t.with_timezone(&Utc))
        .ok_or_else(|| conflict("outcome_close"))
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeCore {
    pub member_run_id: Uuid,
    pub source_hash: String,
    pub as_of: DateTime<Utc>,
    /// Qualified at the trigger. This fixed cohort is not replaced by later winners.
    pub securities: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutcomeBenchmark {
    Unavailable {
        reason: String,
    },
    TotalReturnIndex {
        instrument_id: String,
        policy_version: String,
        contract_hash: String,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeCandidate {
    pub episode_run_id: Uuid,
    pub snapshot_id: String,
    pub snapshot_hash: String,
    pub episode_id: String,
    pub report_id: Uuid,
    pub report_hash: String,
    pub input_manifest_id: Uuid,
    pub trigger_at: DateTime<Utc>,
    pub session_date: NaiveDate,
    pub mode: Mode,
    pub provenance: Provenance,
    pub policy_hash: String,
    pub analysis_policy_hash: String,
    pub benchmark: OutcomeBenchmark,
    pub state_hash: Option<String>,
    pub core: Option<OutcomeCore>,
    pub securities: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvailableClose {
    pub session_date: NaiveDate,
    /// Actual reception and publication evidence stay separate under the selected mode.
    pub times: VersionTimes,
    pub source_hash: String,
    pub complete_prices: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeWeight {
    pub security_id: String,
    pub units: u64,
    pub core_at_trigger: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorSelection {
    AvailableClose,
    FutureClose,
    CalendarPending,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeAnchor {
    pub selection: AnchorSelection,
    pub session_date: Option<NaiveDate>,
    pub planned_close_at: Option<DateTime<Utc>>,
    pub available_at: Option<DateTime<Utc>>,
    pub received_at: Option<DateTime<Utc>>,
    pub time_limitations: Vec<String>,
    pub source_hash: Option<String>,
    pub delay_seconds: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeWindowPlan {
    pub horizon: usize,
    pub end_date: Option<NaiveDate>,
    pub window_end: Option<DateTime<Utc>>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomePlan {
    pub candidate: OutcomeCandidate,
    pub calendar: CalendarSnapshot,
    pub available_closes: Vec<AvailableClose>,
    pub weights: Vec<OutcomeWeight>,
    pub total_weight_units: u64,
    pub anchor: OutcomeAnchor,
    pub windows: Vec<OutcomeWindowPlan>,
    pub rule_hash: String,
    pub content_hash: String,
}

fn validate_candidate(
    candidate: &OutcomeCandidate,
    calendar: &CalendarSnapshot,
    rules: &OutcomeRules,
) -> Result<()> {
    validate_timestamp(candidate.trigger_at, "trigger_at")?;
    let trigger = candidate
        .trigger_at
        .with_timezone(&chrono_tz::Asia::Shanghai);
    // New product entries are post-close daily candidates; generic older minute contracts are unchanged.
    if candidate.mode != Mode::Exploratory || trigger.hour() < 15 {
        return Err(DomainError::new(
            "capability_missing",
            "outcome_mode",
            "exploratory post-close daily candidates required",
        ));
    }
    if [
        candidate.episode_run_id,
        candidate.report_id,
        candidate.input_manifest_id,
    ]
    .iter()
    .any(Uuid::is_nil)
        || [
            &candidate.snapshot_id,
            &candidate.snapshot_hash,
            &candidate.episode_id,
            &candidate.report_hash,
            &candidate.policy_hash,
            &candidate.analysis_policy_hash,
        ]
        .iter()
        .any(|h| !digest(h))
        || candidate.state_hash.as_ref().is_some_and(|h| !digest(h))
        || candidate.session_date > trigger.date_naive()
        || calendar.days.get(&candidate.session_date) != Some(&true)
        || !calendar.days.contains_key(&trigger.date_naive())
        || candidate.securities.windows(2).any(|w| w[0] >= w[1])
    {
        return Err(conflict("outcome_candidate"));
    }
    if candidate.securities.len() > rules.maximum_members {
        return Err(capacity("outcome_members"));
    }
    match &candidate.benchmark {
        OutcomeBenchmark::Unavailable { reason } => {
            if reason.trim().is_empty() || reason.len() > 256 {
                return Err(conflict("outcome_benchmark"));
            }
        }
        OutcomeBenchmark::TotalReturnIndex {
            instrument_id,
            policy_version,
            contract_hash,
        } => {
            if instrument_id.trim().is_empty()
                || instrument_id.len() > 128
                || policy_version != "m3-outcome-index-total-return-v1"
                || !digest(contract_hash)
            {
                return Err(conflict("outcome_benchmark"));
            }
        }
    }
    for code in &candidate.securities {
        let synthetic = code.starts_with("TEST.") && code.len() > 5 && code.len() <= 64;
        if !(synthetic && candidate.provenance == Provenance::Synthetic)
            && exchange_for_code(code).is_err()
        {
            return Err(conflict("outcome_security"));
        }
    }
    if let Some(core) = &candidate.core {
        validate_timestamp(core.as_of, "core_as_of")?;
        let members = candidate.securities.iter().collect::<BTreeSet<_>>();
        if core.member_run_id.is_nil()
            || !digest(&core.source_hash)
            || core.as_of > candidate.trigger_at
            || core.securities.len() > candidate.securities.len()
            || core.securities.windows(2).any(|w| w[0] >= w[1])
            || core.securities.iter().any(|s| !members.contains(s))
        {
            return Err(conflict("outcome_core"));
        }
    }
    Ok(())
}

impl OutcomePlan {
    pub fn new(
        candidate: OutcomeCandidate,
        calendar: CalendarSnapshot,
        available_closes: Vec<AvailableClose>,
        rules: &OutcomeRules,
    ) -> Result<Self> {
        rules.validate()?;
        calendar.validate()?;
        validate_candidate(&candidate, &calendar, rules)?;
        if available_closes.len() > rules.maximum_source_days {
            return Err(capacity("outcome_anchors"));
        }
        if available_closes
            .windows(2)
            .any(|w| w[0].session_date >= w[1].session_date)
        {
            return Err(conflict("outcome_anchors"));
        }
        for close in &available_closes {
            close.times.validate()?;
            let available_at = availability(candidate.mode, &close.times, 0)?
                .at
                .ok_or_else(|| conflict("outcome_anchor_availability"))?;
            if !digest(&close.source_hash)
                || calendar.days.get(&close.session_date) != Some(&true)
                || close.session_date > candidate.session_date
                || available_at < session_close(close.session_date)?
            {
                return Err(conflict("outcome_anchor_evidence"));
            }
        }
        let trigger_date = candidate
            .trigger_at
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        let open = calendar.trading_days()?;
        let eligible = available_closes.iter().rev().find(|close| {
            close.complete_prices
                && availability(candidate.mode, &close.times, 0)
                    .is_ok_and(|a| a.at.is_some_and(|at| at <= candidate.trigger_at))
                && !open
                    .iter()
                    .any(|d| *d > close.session_date && *d <= trigger_date)
        });
        let anchor = if let Some(close) = eligible {
            let available = availability(candidate.mode, &close.times, 0)?;
            OutcomeAnchor {
                selection: AnchorSelection::AvailableClose,
                session_date: Some(close.session_date),
                planned_close_at: Some(session_close(close.session_date)?),
                available_at: available.at,
                received_at: Some(close.times.ingested_at),
                time_limitations: available.reasons,
                source_hash: Some(close.source_hash.clone()),
                delay_seconds: Some(0),
            }
        } else if let Some(date) = open.iter().find(|d| **d > trigger_date) {
            let at = session_close(*date)?;
            OutcomeAnchor {
                selection: AnchorSelection::FutureClose,
                session_date: Some(*date),
                planned_close_at: Some(at),
                available_at: None,
                received_at: None,
                time_limitations: vec!["future_anchor_evidence_pending".into()],
                source_hash: None,
                delay_seconds: Some((at - candidate.trigger_at).num_seconds() as u64),
            }
        } else {
            OutcomeAnchor {
                selection: AnchorSelection::CalendarPending,
                session_date: None,
                planned_close_at: None,
                available_at: None,
                received_at: None,
                time_limitations: vec!["anchor_calendar_missing".into()],
                source_hash: None,
                delay_seconds: None,
            }
        };
        let anchor_index = anchor
            .session_date
            .and_then(|date| open.iter().position(|d| *d == date));
        let windows = rules
            .horizons
            .iter()
            .map(|h| {
                let end_date = anchor_index.and_then(|i| open.get(i + *h)).copied();
                Ok(OutcomeWindowPlan {
                    horizon: *h,
                    end_date,
                    window_end: end_date.map(session_close).transpose()?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let core = candidate
            .core
            .as_ref()
            .map(|c| c.securities.iter().collect::<BTreeSet<_>>())
            .unwrap_or_default();
        let weights = candidate
            .securities
            .iter()
            .map(|s| OutcomeWeight {
                security_id: s.clone(),
                units: 1,
                core_at_trigger: core.contains(s),
            })
            .collect::<Vec<_>>();
        let mut plan = Self {
            total_weight_units: weights.len() as u64,
            candidate,
            calendar,
            available_closes,
            weights,
            anchor,
            windows,
            rule_hash: rules.content_hash()?,
            content_hash: "0".repeat(64),
        };
        bounded_encoding(&plan, rules.maximum_input_bytes)?;
        plan.content_hash = plan.fingerprint()?;
        Ok(plan)
    }
    fn fingerprint(&self) -> Result<String> {
        content_hash(&(
            &self.candidate,
            &self.calendar,
            &self.available_closes,
            &self.weights,
            self.total_weight_units,
            &self.anchor,
            &self.windows,
            &self.rule_hash,
        ))
    }
    pub fn validate(&self, rules: &OutcomeRules) -> Result<()> {
        bounded_encoding(self, rules.maximum_input_bytes)?;
        let expected = Self::new(
            self.candidate.clone(),
            self.calendar.clone(),
            self.available_closes.clone(),
            rules,
        )?;
        if *self != expected {
            return Err(conflict("outcome_plan"));
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) fn fixture() -> (OutcomeCandidate, CalendarSnapshot, Vec<AvailableClose>) {
        let start = NaiveDate::from_ymd_opt(2026, 11, 12).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        use chrono::Datelike;
        let days = (0..(end - start).num_days())
            .map(|i| {
                let d = start + chrono::Duration::days(i);
                (d, d.weekday().number_from_monday() <= 5)
            })
            .collect();
        let trigger_at = "2026-11-13T08:00:00Z".parse().unwrap();
        let calendar = CalendarSnapshot {
            version: "synthetic-outcome-calendar".into(),
            source: "TEST.calendar".into(),
            observed_at: trigger_at,
            from: start,
            to: end,
            source_content_hash: content_hash(&days).unwrap(),
            days,
        };
        let candidate = OutcomeCandidate {
            episode_run_id: Uuid::from_u128(1),
            snapshot_id: "1".repeat(64),
            snapshot_hash: "2".repeat(64),
            episode_id: "3".repeat(64),
            report_id: Uuid::from_u128(2),
            report_hash: "4".repeat(64),
            input_manifest_id: Uuid::from_u128(3),
            trigger_at,
            session_date: NaiveDate::from_ymd_opt(2026, 11, 13).unwrap(),
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
            policy_hash: "5".repeat(64),
            analysis_policy_hash: "8".repeat(64),
            benchmark: OutcomeBenchmark::Unavailable {
                reason: "synthetic benchmark not selected".into(),
            },
            state_hash: None,
            core: None,
            securities: vec!["TEST.A".into(), "TEST.B".into(), "TEST.C".into()],
        };
        let closes = vec![AvailableClose {
            session_date: candidate.session_date,
            times: VersionTimes {
                version_published_at: super::super::time::TimeEvidence::Missing {
                    reason: "synthetic fallback to actual reception".into(),
                },
                version_first_seen_at: super::super::time::TimeEvidence::Missing {
                    reason: "synthetic first seen absent".into(),
                },
                ingested_at: candidate.trigger_at - chrono::Duration::minutes(30),
            },
            source_hash: "6".repeat(64),
            complete_prices: true,
        }];
        (candidate, calendar, closes)
    }
    #[test]
    fn outcome_plan_freezes_exact_integer_thirds_and_exchange_endpoints() {
        let (candidate, calendar, closes) = fixture();
        let rules = OutcomeRules::baseline();
        let plan = OutcomePlan::new(candidate, calendar, closes, &rules).unwrap();
        assert_eq!(plan.total_weight_units, 3);
        assert!(plan.weights.iter().all(|w| w.units == 1));
        assert_eq!(plan.anchor.selection, AnchorSelection::AvailableClose);
        assert_eq!(
            plan.windows
                .iter()
                .map(|w| w.end_date.unwrap().to_string())
                .collect::<Vec<_>>(),
            ["2026-11-16", "2026-11-18", "2026-11-20", "2026-11-27"]
        );
        plan.validate(&rules).unwrap();
        let mut changed = plan.clone();
        changed.weights.pop();
        assert!(changed.validate(&rules).is_err());
        let mut changed = plan.clone();
        changed.weights[0].units = 2;
        assert!(changed.validate(&rules).is_err());
        assert_eq!(
            plan.content_hash,
            OutcomePlan::new(
                plan.candidate.clone(),
                plan.calendar.clone(),
                plan.available_closes.clone(),
                &rules
            )
            .unwrap()
            .content_hash
        );
    }
    #[test]
    fn outcome_anchor_cannot_include_known_trading_before_trigger_or_backdate_reception() {
        let (candidate, calendar, mut closes) = fixture();
        let rules = OutcomeRules::baseline();
        closes[0].session_date -= chrono::Duration::days(1);
        let stale = OutcomePlan::new(candidate.clone(), calendar.clone(), closes, &rules).unwrap();
        assert_eq!(stale.anchor.selection, AnchorSelection::FutureClose);
        assert_eq!(
            stale.anchor.planned_close_at.unwrap().to_rfc3339(),
            "2026-11-16T07:00:00+00:00"
        );
        assert_eq!(stale.anchor.delay_seconds, Some(71 * 3600));
        assert_eq!(stale.windows[0].end_date.unwrap().to_string(), "2026-11-17");
        let (_, _, mut closes) = fixture();
        closes[0].times.ingested_at = candidate.trigger_at + chrono::Duration::seconds(1);
        assert_eq!(
            OutcomePlan::new(candidate.clone(), calendar.clone(), closes, &rules)
                .unwrap()
                .anchor
                .selection,
            AnchorSelection::FutureClose
        );
        let (_, _, mut closes) = fixture();
        closes[0].complete_prices = false;
        assert_eq!(
            OutcomePlan::new(candidate, calendar, closes, &rules)
                .unwrap()
                .anchor
                .selection,
            AnchorSelection::FutureClose
        );
    }
    #[test]
    fn outcome_plan_preserves_unmapped_candidates_and_unknown_calendar_endpoints() {
        let (mut candidate, mut calendar, closes) = fixture();
        candidate.securities.clear();
        calendar.to = candidate.session_date.succ_opt().unwrap();
        calendar.days.retain(|d, _| *d < calendar.to);
        calendar.source_content_hash = content_hash(&calendar.days).unwrap();
        let rules = OutcomeRules::baseline();
        let plan = OutcomePlan::new(candidate.clone(), calendar.clone(), closes, &rules).unwrap();
        assert_eq!(plan.total_weight_units, 0);
        assert_eq!(plan.windows.len(), 4);
        assert!(plan.windows.iter().all(|w| w.window_end.is_none()));
        let pending = OutcomePlan::new(candidate, calendar, vec![], &rules).unwrap();
        assert_eq!(pending.anchor.selection, AnchorSelection::CalendarPending);
    }
    #[test]
    fn outcome_plan_rejects_future_core_confirmation_and_conflicting_members_or_calendar() {
        let (mut candidate, calendar, closes) = fixture();
        let rules = OutcomeRules::baseline();
        candidate.core = Some(OutcomeCore {
            member_run_id: Uuid::from_u128(4),
            source_hash: "7".repeat(64),
            as_of: candidate.trigger_at + chrono::Duration::seconds(1),
            securities: vec!["TEST.A".into()],
        });
        assert!(
            OutcomePlan::new(candidate.clone(), calendar.clone(), closes.clone(), &rules).is_err()
        );
        candidate.core.as_mut().unwrap().as_of = candidate.trigger_at;
        let plan =
            OutcomePlan::new(candidate.clone(), calendar.clone(), closes.clone(), &rules).unwrap();
        assert!(plan.weights[0].core_at_trigger);
        candidate.securities.push("TEST.A".into());
        assert!(OutcomePlan::new(candidate, calendar.clone(), closes.clone(), &rules).is_err());
        let (candidate, _, _) = fixture();
        let mut calendar = calendar;
        calendar.days.insert(candidate.session_date, false);
        calendar.source_content_hash = content_hash(&calendar.days).unwrap();
        assert!(OutcomePlan::new(candidate, calendar, closes, &rules).is_err());
    }
    #[test]
    fn outcome_plan_keeps_the_full_registered_pool_and_binds_benchmark_policy() {
        let (mut candidate, calendar, closes) = fixture();
        let rules = OutcomeRules::baseline();
        candidate.securities = (0..rules.maximum_members)
            .map(|i| format!("TEST.{i:05}"))
            .collect();
        candidate.benchmark = OutcomeBenchmark::TotalReturnIndex {
            instrument_id: "TEST.index".into(),
            policy_version: "m3-outcome-index-total-return-v1".into(),
            contract_hash: "9".repeat(64),
        };
        let plan =
            OutcomePlan::new(candidate.clone(), calendar.clone(), closes.clone(), &rules).unwrap();
        assert_eq!(plan.total_weight_units, 10000);
        assert_eq!(plan.weights.len(), 10000);
        candidate.securities.push("TEST.99999".into());
        assert_eq!(
            OutcomePlan::new(candidate, calendar, closes, &rules)
                .unwrap_err()
                .code,
            "capacity_exceeded"
        );
        let mut altered = plan;
        altered.candidate.benchmark = OutcomeBenchmark::Unavailable {
            reason: "missing index".into(),
        };
        assert!(altered.validate(&rules).is_err());
    }
    #[test]
    fn outcome_exploratory_anchor_preserves_late_reception_and_unverified_time_qualification() {
        let (candidate, calendar, mut closes) = fixture();
        let rules = OutcomeRules::baseline();
        let received = candidate.trigger_at + chrono::Duration::days(6);
        closes[0].times.ingested_at = received;
        closes[0].times.version_published_at = super::super::time::TimeEvidence::Unverified {
            at: session_close(candidate.session_date).unwrap(),
            reason: "synthetic stable final daily close anchor; publication unverified".into(),
        };
        let plan = OutcomePlan::new(candidate, calendar, closes, &rules).unwrap();
        assert_eq!(plan.anchor.selection, AnchorSelection::AvailableClose);
        assert_eq!(plan.anchor.received_at, Some(received));
        assert!(plan.anchor.available_at.unwrap() < received);
        assert!(
            plan.anchor
                .time_limitations
                .contains(&"exploratory_not_research_eligible".to_owned())
        );
        assert_eq!(plan.available_closes[0].times.ingested_at, received);
    }
}
