//! Requests select immutable sources; server-owned evidence and revision clocks are not inputs.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    market_rules::CalendarSnapshot,
    outcome_rules::OutcomeRules,
    outcome_version::OutcomeRevisionKind,
    policy::content_hash,
    replay::RetryPolicy,
    time::validate_timestamp,
};
use chrono::{DateTime, Timelike, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeSourceRequest {
    pub report_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub episode_run_id: Option<Uuid>,
    pub member_run_id: Option<Uuid>,
    pub state_run_id: Option<Uuid>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomePreviousRequest {
    pub run_id: Uuid,
    pub kind: OutcomeRevisionKind,
}

fn rules() -> OutcomeRules {
    OutcomeRules::baseline()
}
fn retry() -> RetryPolicy {
    RetryPolicy {
        unit_timeout_seconds: 300,
        progress_timeout_seconds: 360,
        ..Default::default()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeRunRequest {
    pub intent_key: String,
    pub episode_run_id: Uuid,
    pub episode_id: String,
    pub trigger_as_of: DateTime<Utc>,
    pub core_member_run_id: Option<Uuid>,
    pub sources: Vec<OutcomeSourceRequest>,
    pub calendar: CalendarSnapshot,
    /// Source cutoff requested by the client. Correction execution may use a later
    /// server-frozen evaluation clock, which is preserved explicitly in the result.
    pub evaluation_as_of: DateTime<Utc>,
    pub previous: Option<OutcomePreviousRequest>,
    pub revision_reason: String,
    #[serde(default = "rules")]
    pub rules: OutcomeRules,
    #[serde(default = "retry")]
    pub retry: RetryPolicy,
}

impl OutcomeRunRequest {
    pub fn validate(&self) -> Result<()> {
        self.rules.validate()?;
        self.retry.validate()?;
        self.calendar.validate()?;
        validate_timestamp(self.trigger_as_of, "trigger_as_of")?;
        validate_timestamp(self.evaluation_as_of, "evaluation_as_of")?;
        if self.intent_key.trim().is_empty()
            || self.intent_key.len() > 128
            || self.episode_run_id.is_nil()
            || !digest(&self.episode_id)
            || self.core_member_run_id.is_some_and(|id| id.is_nil())
            || self.revision_reason.trim().is_empty()
            || self.revision_reason.len() > 512
        {
            return Err(DomainError::invalid(
                "outcome_request",
                "bounded intent and reason, explicit episode identity and nonnil source ids required",
            ));
        }
        let trigger = self.trigger_as_of.with_timezone(&chrono_tz::Asia::Shanghai);
        if trigger.hour() < 15 || self.evaluation_as_of < self.trigger_as_of {
            return Err(DomainError::invalid(
                "outcome_request_clock",
                "post-close trigger and evaluation at or after the trigger required",
            ));
        }
        if self.calendar.days.get(&trigger.date_naive()) != Some(&true) {
            return Err(DomainError::invalid(
                "outcome_calendar",
                "frozen calendar must include the trigger as an exchange session",
            ));
        }
        if self.sources.len() > self.rules.maximum_source_days {
            return Err(DomainError::invalid(
                "outcome_sources",
                "source count exceeds the registered bound",
            ));
        }
        let mut reports = BTreeSet::new();
        let mut episodes = BTreeSet::new();
        let mut previous_as_of = None;
        for source in &self.sources {
            validate_timestamp(source.as_of, "source_as_of")?;
            if source.report_id.is_nil()
                || !reports.insert(source.report_id)
                || source
                    .episode_run_id
                    .is_some_and(|id| id.is_nil() || !episodes.insert(id))
                || source.member_run_id.is_some_and(|id| id.is_nil())
                || source.state_run_id.is_some_and(|id| id.is_nil())
                || (source.episode_run_id.is_none()
                    && (source.member_run_id.is_some() || source.state_run_id.is_some()))
                || source.as_of < self.trigger_as_of
                || source.as_of > self.evaluation_as_of
                || source
                    .as_of
                    .with_timezone(&chrono_tz::Asia::Shanghai)
                    .hour()
                    < 15
                || previous_as_of.is_some_and(|at| at >= source.as_of)
            {
                return Err(DomainError::invalid(
                    "outcome_sources",
                    "distinct chronological post-close reports and compatible episode context required",
                ));
            }
            previous_as_of = Some(source.as_of);
        }
        if let Some(previous) = &self.previous
            && (previous.run_id.is_nil()
                || !matches!(
                    previous.kind,
                    OutcomeRevisionKind::Completion | OutcomeRevisionKind::Correction
                ))
        {
            return Err(DomainError::invalid(
                "outcome_previous",
                "a nonnil predecessor and completion or correction kind required",
            ));
        }
        Ok(())
    }

    pub fn business_hash(&self, build: &str) -> Result<String> {
        self.validate()?;
        if !digest(build) {
            return Err(DomainError::invalid(
                "outcome_build",
                "explicit build fingerprint required",
            ));
        }
        content_hash(&(
            "outcome-request-v1",
            self.episode_run_id,
            &self.episode_id,
            self.trigger_as_of,
            self.core_member_run_id,
            &self.sources,
            &self.calendar,
            self.evaluation_as_of,
            &self.previous,
            &self.revision_reason,
            &self.rules,
            build,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::outcome_plan::{session_close, tests::fixture as plan_fixture};
    use chrono::Duration;

    fn fixture() -> OutcomeRunRequest {
        let (candidate, calendar, _) = plan_fixture();
        let sources = calendar
            .trading_days()
            .unwrap()
            .into_iter()
            .filter(|date| *date >= candidate.session_date)
            .enumerate()
            .map(|(ordinal, date)| OutcomeSourceRequest {
                report_id: Uuid::from_u128(100 + ordinal as u128),
                as_of: session_close(date).unwrap() + Duration::hours(1),
                episode_run_id: Some(Uuid::from_u128(200 + ordinal as u128)),
                member_run_id: None,
                state_run_id: None,
            })
            .collect();
        OutcomeRunRequest {
            intent_key: "synthetic-outcomes".into(),
            episode_run_id: candidate.episode_run_id,
            episode_id: candidate.episode_id,
            trigger_as_of: candidate.trigger_at,
            core_member_run_id: None,
            sources,
            calendar,
            evaluation_as_of: "2026-12-01T08:00:00Z".parse().unwrap(),
            previous: None,
            revision_reason: "initial_outcomes".into(),
            rules: rules(),
            retry: retry(),
        }
    }

    #[test]
    fn request_requires_explicit_clocks_and_rejects_fact_or_knowledge_injection() {
        let request = fixture();
        request.validate().unwrap();
        let original = serde_json::to_value(request).unwrap();
        for field in [
            "trigger_as_of",
            "evaluation_as_of",
            "calendar",
            "revision_reason",
        ] {
            let mut value = original.clone();
            value.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<OutcomeRunRequest>(value).is_err(),
                "{field}"
            );
        }
        for field in ["known_at", "prices", "members", "mode"] {
            let mut value = original.clone();
            value[field] = serde_json::json!("client supplied");
            assert!(
                serde_json::from_value::<OutcomeRunRequest>(value).is_err(),
                "{field}"
            );
        }
        let mut value = original.clone();
        value["sources"][0]["known_at"] = serde_json::json!("2026-11-13T08:00:00Z");
        assert!(serde_json::from_value::<OutcomeRunRequest>(value).is_err());
        let mut value = original;
        value.as_object_mut().unwrap().remove("rules");
        value.as_object_mut().unwrap().remove("retry");
        let defaulted: OutcomeRunRequest = serde_json::from_value(value).unwrap();
        defaulted.validate().unwrap();
        assert_eq!(defaulted.rules, OutcomeRules::baseline());
        assert_eq!(
            (
                defaulted.retry.unit_timeout_seconds,
                defaulted.retry.progress_timeout_seconds
            ),
            (300, 360)
        );
    }

    #[test]
    fn request_clocks_calendar_and_registered_rules_cannot_be_implicitly_changed() {
        for coordinate in 0..3 {
            let mut request = fixture();
            match coordinate {
                0 => request.trigger_as_of += Duration::nanoseconds(1),
                1 => request.evaluation_as_of += Duration::nanoseconds(1),
                _ => request.sources[0].as_of += Duration::nanoseconds(1),
            }
            assert_eq!(request.validate().unwrap_err().code, "invalid_timestamp");
        }
        let mut request = fixture();
        request.trigger_as_of = "2026-11-13T06:59:59Z".parse().unwrap();
        assert!(request.validate().is_err());
        request = fixture();
        request.evaluation_as_of = request.trigger_as_of - Duration::microseconds(1);
        assert!(request.validate().is_err());
        request = fixture();
        let date = request
            .trigger_as_of
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive();
        request.calendar.days.insert(date, false);
        request.calendar.source_content_hash = content_hash(&request.calendar.days).unwrap();
        assert_eq!(request.validate().unwrap_err().field, "outcome_calendar");
        request = fixture();
        request.calendar.days.remove(&date);
        assert!(request.validate().is_err());
        request = fixture();
        request.rules.version = "unregistered".into();
        assert_eq!(request.validate().unwrap_err().code, "version_mismatch");
        request = fixture();
        request.rules.one_day_gain = "0.03".into();
        assert_eq!(
            request.business_hash(&"a".repeat(64)).unwrap_err().code,
            "invalid_schema"
        );
    }

    #[test]
    fn sources_preserve_order_uniqueness_scope_and_the_twelve_day_bound() {
        let original = fixture();
        assert_eq!(original.sources.len(), 12);
        original.validate().unwrap();
        for kind in 0..6 {
            let mut request = original.clone();
            match kind {
                0 => request.sources.swap(0, 1),
                1 => request.sources[1].report_id = request.sources[0].report_id,
                2 => request.sources[1].episode_run_id = request.sources[0].episode_run_id,
                3 => request.sources[0].as_of = request.trigger_as_of - Duration::microseconds(1),
                4 => {
                    request.sources.last_mut().unwrap().as_of =
                        request.evaluation_as_of + Duration::microseconds(1)
                }
                _ => request.sources[1].as_of = "2026-11-16T06:59:59Z".parse().unwrap(),
            }
            assert_eq!(request.validate().unwrap_err().field, "outcome_sources");
        }
        let mut request = original.clone();
        request.sources.push(OutcomeSourceRequest {
            report_id: Uuid::from_u128(999),
            as_of: request.evaluation_as_of,
            episode_run_id: None,
            member_run_id: None,
            state_run_id: None,
        });
        assert_eq!(request.sources.len(), 13);
        assert!(request.validate().is_err());
        let mut sparse = original;
        sparse.sources = vec![sparse.sources[0].clone(), sparse.sources[10].clone()];
        sparse.validate().unwrap();
        sparse.sources.clear();
        sparse.validate().unwrap();
    }

    #[test]
    fn optional_context_ids_and_successor_kinds_are_explicit() {
        for member in [false, true] {
            let mut request = fixture();
            request.sources[0].episode_run_id = None;
            if member {
                request.sources[0].member_run_id = Some(Uuid::from_u128(900));
            } else {
                request.sources[0].state_run_id = Some(Uuid::from_u128(900));
            }
            assert_eq!(request.validate().unwrap_err().field, "outcome_sources");
            request.sources[0].episode_run_id = Some(Uuid::from_u128(901));
            request.validate().unwrap();
        }
        for kind in [
            OutcomeRevisionKind::Completion,
            OutcomeRevisionKind::Correction,
        ] {
            let mut request = fixture();
            request.previous = Some(OutcomePreviousRequest {
                run_id: Uuid::from_u128(902),
                kind,
            });
            request.revision_reason = "synthetic newly frozen evidence".into();
            request.validate().unwrap();
            request.previous.as_mut().unwrap().kind = OutcomeRevisionKind::Initial;
            assert_eq!(request.validate().unwrap_err().field, "outcome_previous");
            request.previous.as_mut().unwrap().kind = kind;
            request.previous.as_mut().unwrap().run_id = Uuid::nil();
            assert_eq!(request.validate().unwrap_err().field, "outcome_previous");
        }
        let mut request = fixture();
        request.core_member_run_id = Some(Uuid::nil());
        assert!(request.validate().is_err());
        request = fixture();
        request.sources[0].report_id = Uuid::nil();
        assert!(request.validate().is_err());
        request = fixture();
        request.revision_reason = " ".into();
        assert!(request.validate().is_err());
        request.revision_reason = "x".repeat(513);
        assert!(request.validate().is_err());
    }

    #[test]
    fn business_hash_ignores_operational_identity_but_binds_sources_calendar_and_revision() {
        let request = fixture();
        let build = "a".repeat(64);
        let hash = request.business_hash(&build).unwrap();
        let mut operational = request.clone();
        operational.intent_key = "different-intent".into();
        operational.retry.max_attempts += 1;
        assert_eq!(operational.business_hash(&build).unwrap(), hash);
        for kind in 0..5 {
            let mut changed = request.clone();
            match kind {
                0 => changed.sources[0].report_id = Uuid::from_u128(999),
                1 => changed.calendar.version.push_str("-revised"),
                2 => changed.evaluation_as_of += Duration::microseconds(1),
                3 => changed.core_member_run_id = Some(Uuid::from_u128(999)),
                _ => {
                    changed.previous = Some(OutcomePreviousRequest {
                        run_id: Uuid::from_u128(999),
                        kind: OutcomeRevisionKind::Completion,
                    })
                }
            }
            assert_ne!(changed.business_hash(&build).unwrap(), hash, "{kind}");
        }
        let mut revised = request;
        revised.previous = Some(OutcomePreviousRequest {
            run_id: Uuid::from_u128(999),
            kind: OutcomeRevisionKind::Completion,
        });
        let completion = revised.business_hash(&build).unwrap();
        revised.previous.as_mut().unwrap().kind = OutcomeRevisionKind::Correction;
        assert_ne!(revised.business_hash(&build).unwrap(), completion);
        assert_ne!(
            revised.business_hash(&"b".repeat(64)).unwrap(),
            revised.business_hash(&build).unwrap()
        );
        assert!(revised.business_hash("invalid-build").is_err());
    }
}
