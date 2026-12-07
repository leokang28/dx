//! Explicit sealed source selections for a continuous post-close historical range.
use super::{
    episode_contract::{EpisodeRules, digest},
    error::{DomainError, Result},
    history_rules::HistoryRules,
    market_rules::CalendarSnapshot,
    outcome_rules::OutcomeRules,
    policy::content_hash,
    replay::RetryPolicy,
    state_inputs::bounded_encoding,
    state_rules::StateRules,
    time::validate_timestamp,
};
use chrono::{DateTime, Timelike, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistorySourceRequest {
    pub evidence_run_id: Uuid,
    pub as_of: DateTime<Utc>,
    #[serde(default)]
    pub member_run_ids: Vec<Uuid>,
}

fn retry() -> RetryPolicy {
    RetryPolicy {
        unit_timeout_seconds: 300,
        progress_timeout_seconds: 360,
        total_timeout_seconds: 86400,
        ..Default::default()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryRunRequest {
    pub intent_key: String,
    pub sources: Vec<HistorySourceRequest>,
    #[serde(default)]
    pub prior_member_run_ids: Vec<Uuid>,
    pub previous_episode_run_id: Option<Uuid>,
    pub calendar: CalendarSnapshot,
    #[serde(default = "HistoryRules::baseline")]
    pub rules: HistoryRules,
    #[serde(default = "EpisodeRules::baseline")]
    pub episode_rules: EpisodeRules,
    #[serde(default = "StateRules::history_compatible")]
    pub state_rules: StateRules,
    #[serde(default = "OutcomeRules::baseline")]
    pub outcome_rules: OutcomeRules,
    #[serde(default = "retry")]
    pub retry: RetryPolicy,
}

fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "history request exceeds the registered budget",
    )
}

impl HistoryRunRequest {
    pub fn validate(&self) -> Result<()> {
        self.rules.validate()?;
        // Bound all serialized input before calendar hashing or building identity sets.
        bounded_encoding(self, self.rules.maximum_request_bytes)
            .map_err(|_| capacity("history_request_bytes"))?;
        self.episode_rules.validate()?;
        self.state_rules.validate()?;
        if self.state_rules != StateRules::history_compatible() {
            return Err(DomainError::invalid(
                "history_state_rules",
                "history requires state rules compatible with the episode absence allowance",
            ));
        }
        self.outcome_rules.validate()?;
        self.retry.validate()?;
        self.calendar.validate()?;
        if self.intent_key.trim().is_empty()
            || self.intent_key.len() > 128
            || self.previous_episode_run_id.is_some_and(|id| id.is_nil())
            || self.sources.is_empty()
        {
            return Err(DomainError::invalid(
                "history_request",
                "bounded intent, nonempty sources and nonnil predecessor required",
            ));
        }
        if self.sources.len() > self.rules.maximum_sessions {
            return Err(capacity("history_sessions"));
        }
        // A daily member result has one source as_of; prior results precede this
        // range. The same run cannot satisfy two different source selections.
        let mut member_ids = BTreeSet::new();
        for list in std::iter::once(&self.prior_member_run_ids)
            .chain(self.sources.iter().map(|source| &source.member_run_ids))
        {
            if list.len() > self.episode_rules.max_observations {
                return Err(capacity("history_member_selections"));
            }
            if list.iter().any(|id| id.is_nil() || !member_ids.insert(*id)) {
                return Err(DomainError::invalid(
                    "history_members",
                    "distinct nonnil member run identities required",
                ));
            }
        }
        let mut evidence_ids = BTreeSet::new();
        let mut previous = None;
        for source in &self.sources {
            validate_timestamp(source.as_of, "source_as_of")?;
            let local = source.as_of.with_timezone(&chrono_tz::Asia::Shanghai);
            let date = local.date_naive();
            if source.evidence_run_id.is_nil()
                || !evidence_ids.insert(source.evidence_run_id)
                || local.hour() < 15
                || previous.is_some_and(|(at, day)| source.as_of <= at || date <= day)
            {
                return Err(DomainError::invalid(
                    "history_sources",
                    "distinct sources in strictly increasing post-close session order required",
                ));
            }
            if self.calendar.days.get(&date) != Some(&true) {
                return Err(DomainError::invalid(
                    "history_calendar",
                    "every source date must be an explicit open session",
                ));
            }
            if let Some((_, day)) = previous
                && self
                    .calendar
                    .days
                    .range((
                        std::ops::Bound::Excluded(day),
                        std::ops::Bound::Excluded(date),
                    ))
                    .any(|(_, open)| *open)
            {
                return Err(DomainError::invalid(
                    "history_calendar",
                    "history sources cannot skip an open session",
                ));
            }
            previous = Some((source.as_of, date));
        }
        Ok(())
    }

    pub fn business_hash(&self, build: &str) -> Result<String> {
        self.validate()?;
        if !digest(build) {
            return Err(DomainError::invalid(
                "history_build",
                "explicit build fingerprint required",
            ));
        }
        // Selection lists are semantic sets; request ordering cannot create a
        // second business identity for the same chosen sealed sources.
        let sources: Vec<_> = self
            .sources
            .iter()
            .map(|source| {
                let mut members = source.member_run_ids.clone();
                members.sort_unstable();
                (source.evidence_run_id, source.as_of, members)
            })
            .collect();
        let mut prior = self.prior_member_run_ids.clone();
        prior.sort_unstable();
        content_hash(&(
            "history-request-v1",
            sources,
            prior,
            self.previous_episode_run_id,
            &self.calendar,
            &self.rules,
            &self.episode_rules,
            &self.state_rules,
            &self.outcome_rules,
            build,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, Duration, NaiveDate};
    use std::collections::BTreeMap;

    fn fixture(sessions: usize) -> HistoryRunRequest {
        let from: NaiveDate = "2026-11-13".parse().unwrap();
        let mut date = from;
        let mut days = BTreeMap::new();
        let mut sources = Vec::new();
        while sources.len() < sessions {
            let open = date.weekday().number_from_monday() <= 5;
            days.insert(date, open);
            if open {
                sources.push(HistorySourceRequest {
                    evidence_run_id: Uuid::from_u128(100 + sources.len() as u128),
                    as_of: date.and_hms_opt(7, 0, 0).unwrap().and_utc(),
                    member_run_ids: vec![],
                });
            }
            date = date.succ_opt().unwrap();
        }
        HistoryRunRequest {
            intent_key: "synthetic-history".into(),
            sources,
            prior_member_run_ids: vec![],
            previous_episode_run_id: None,
            calendar: CalendarSnapshot {
                version: "synthetic-history-calendar-v1".into(),
                source: "synthetic declared exchange calendar".into(),
                observed_at: "2026-11-12T08:00:00Z".parse().unwrap(),
                from,
                to: date,
                source_content_hash: content_hash(&days).unwrap(),
                days,
            },
            rules: HistoryRules::baseline(),
            episode_rules: EpisodeRules::baseline(),
            state_rules: StateRules::history_compatible(),
            outcome_rules: OutcomeRules::baseline(),
            retry: retry(),
        }
    }

    #[test]
    fn explicit_sources_reject_unknown_fields_and_default_registered_rules_and_retry() {
        let request = fixture(2);
        request.validate().unwrap();
        let json = serde_json::to_value(request).unwrap();
        for field in ["calendar", "sources"] {
            let mut missing = json.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<HistoryRunRequest>(missing).is_err());
        }
        let mut injected = json.clone();
        injected["known_at"] = serde_json::json!("2026-11-13T07:00:00Z");
        assert!(serde_json::from_value::<HistoryRunRequest>(injected).is_err());
        let mut injected = json.clone();
        injected["sources"][0]["members"] = serde_json::json!(["TEST.000001.SZ"]);
        assert!(serde_json::from_value::<HistoryRunRequest>(injected).is_err());
        let mut defaulted = json;
        for field in [
            "rules",
            "episode_rules",
            "state_rules",
            "outcome_rules",
            "retry",
            "prior_member_run_ids",
        ] {
            defaulted.as_object_mut().unwrap().remove(field);
        }
        defaulted["sources"][0]
            .as_object_mut()
            .unwrap()
            .remove("member_run_ids");
        let defaulted: HistoryRunRequest = serde_json::from_value(defaulted).unwrap();
        defaulted.validate().unwrap();
        assert_eq!(defaulted.rules, HistoryRules::baseline());
        assert_eq!(defaulted.state_rules, StateRules::history_compatible());
        assert_eq!(defaulted.state_rules.version, "m3-state-v2");
        assert_eq!(
            defaulted.retry,
            RetryPolicy {
                lease_seconds: 30,
                heartbeat_seconds: 5,
                unit_timeout_seconds: 300,
                progress_timeout_seconds: 360,
                max_attempts: 3,
                total_timeout_seconds: 86400,
                backoff_seconds: 1,
                max_backoff_seconds: 30,
            }
        );
    }

    #[test]
    fn registered_legacy_state_rules_cannot_end_a_history_episode_before_expiry() {
        let mut request = fixture(2);
        request.validate().unwrap();
        request.state_rules = StateRules::baseline();
        request.state_rules.validate().unwrap();
        assert_eq!(request.state_rules.version, "m3-state-v1");
        let error = request.validate().unwrap_err();
        assert_eq!(error.code, "invalid_schema");
        assert_eq!(error.field, "history_state_rules");
        assert_eq!(
            request.business_hash(&"a".repeat(64)).unwrap_err().field,
            "history_state_rules"
        );
        request.state_rules = StateRules::history_compatible();
        request.validate().unwrap();
    }

    #[test]
    fn continuity_uses_declared_exchange_sessions_not_natural_day_gaps() {
        let request = fixture(3);
        assert_eq!(
            (request.sources[1].as_of - request.sources[0].as_of).num_days(),
            3
        );
        request.validate().unwrap();
        let mut gap = request.clone();
        gap.sources.remove(1);
        assert_eq!(gap.validate().unwrap_err().field, "history_calendar");
        let mut missing = request.clone();
        missing
            .calendar
            .days
            .remove(&missing.calendar.from.succ_opt().unwrap());
        missing.calendar.source_content_hash = content_hash(&missing.calendar.days).unwrap();
        assert_eq!(missing.validate().unwrap_err().field, "calendar");
        let mut closed = request.clone();
        closed.sources[1].as_of = closed.sources[0].as_of + Duration::days(1);
        assert_eq!(closed.validate().unwrap_err().field, "history_calendar");
        let mut outside = request;
        outside.sources.pop();
        outside.sources[1].as_of += Duration::days(7);
        assert_eq!(outside.validate().unwrap_err().field, "history_calendar");
    }

    #[test]
    fn post_close_microseconds_source_identity_and_member_uniqueness_are_required() {
        let request = fixture(2);
        request.validate().unwrap(); // Exactly 15:00 Shanghai is valid.
        let mut early = request.clone();
        early.sources[0].as_of -= Duration::microseconds(1);
        assert_eq!(early.validate().unwrap_err().field, "history_sources");
        let mut nanos = request.clone();
        nanos.sources[0].as_of += Duration::nanoseconds(1);
        assert_eq!(nanos.validate().unwrap_err().code, "invalid_timestamp");
        for kind in 0..5 {
            let mut bad = request.clone();
            match kind {
                0 => bad.sources[0].evidence_run_id = Uuid::nil(),
                1 => bad.sources[1].evidence_run_id = bad.sources[0].evidence_run_id,
                2 => bad.sources.swap(0, 1),
                3 => bad.sources[1].as_of = bad.sources[0].as_of + Duration::hours(1),
                _ => bad.sources[1].as_of = bad.sources[0].as_of,
            }
            assert_eq!(
                bad.validate().unwrap_err().field,
                "history_sources",
                "{kind}"
            );
        }
        for kind in 0..4 {
            let mut bad = request.clone();
            let id = Uuid::from_u128(1000);
            match kind {
                0 => bad.prior_member_run_ids = vec![Uuid::nil()],
                1 => bad.sources[0].member_run_ids = vec![id, id],
                2 => {
                    bad.sources[0].member_run_ids = vec![id];
                    bad.sources[1].member_run_ids = vec![id];
                }
                _ => {
                    bad.prior_member_run_ids = vec![id];
                    bad.sources[0].member_run_ids = vec![id];
                }
            }
            assert_eq!(
                bad.validate().unwrap_err().field,
                "history_members",
                "{kind}"
            );
        }
    }

    #[test]
    fn range_and_member_selection_budgets_preserve_existing_daily_capacity() {
        fixture(63).validate().unwrap();
        let over = fixture(64).validate().unwrap_err();
        assert_eq!(
            (over.code.as_str(), over.field.as_str()),
            ("capacity_exceeded", "history_sessions")
        );
        let mut request = fixture(1);
        request.sources.clear();
        assert_eq!(request.validate().unwrap_err().field, "history_request");
        let mut request = fixture(1);
        assert_eq!(request.episode_rules.max_observations, 21024);
        assert_eq!(request.episode_rules.max_previous, 21024);
        assert_eq!(request.episode_rules.max_members, 10000);
        let cap = request.episode_rules.max_observations;
        request.prior_member_run_ids = (1..=cap)
            .map(|id| Uuid::from_u128(1000 + id as u128))
            .collect();
        request.validate().unwrap();
        request.prior_member_run_ids.push(Uuid::from_u128(999999));
        assert_eq!(
            request.validate().unwrap_err().field,
            "history_member_selections"
        );
        request.sources[0].member_run_ids = std::mem::take(&mut request.prior_member_run_ids);
        assert_eq!(
            request.validate().unwrap_err().field,
            "history_member_selections"
        );
        request.sources[0].member_run_ids.pop();
        request.validate().unwrap();
    }

    #[test]
    fn request_encoding_enforces_the_exact_eight_mib_boundary() {
        let mut request = fixture(1);
        let initial_size = serde_json::to_vec(&request).unwrap().len();
        request
            .calendar
            .source
            .push_str(&"x".repeat(request.rules.maximum_request_bytes - initial_size));
        assert_eq!(
            serde_json::to_vec(&request).unwrap().len(),
            request.rules.maximum_request_bytes
        );
        request.validate().unwrap();
        request.calendar.source.push('x');
        let error = request.validate().unwrap_err();
        assert_eq!(
            (error.code.as_str(), error.field.as_str()),
            ("capacity_exceeded", "history_request_bytes")
        );
    }

    #[test]
    fn policies_retry_and_operational_identity_are_validated_before_hashing() {
        let original = fixture(1);
        for field in ["rules", "episode_rules", "state_rules", "outcome_rules"] {
            let mut json = serde_json::to_value(&original).unwrap();
            json[field]["version"] = serde_json::json!("unregistered");
            let changed: HistoryRunRequest = serde_json::from_value(json).unwrap();
            assert!(changed.business_hash(&"a".repeat(64)).is_err(), "{field}");
        }
        for kind in 0..5 {
            let mut changed = original.clone();
            match kind {
                0 => changed.intent_key = " ".into(),
                1 => changed.intent_key = "x".repeat(129),
                2 => changed.previous_episode_run_id = Some(Uuid::nil()),
                3 => changed.retry.total_timeout_seconds = 86401,
                _ => changed.episode_rules.max_observations -= 1,
            }
            assert!(changed.validate().is_err(), "{kind}");
        }
        assert_eq!(
            original.business_hash("not-a-digest").unwrap_err().field,
            "history_build"
        );
    }

    #[test]
    fn business_hash_excludes_intent_retry_and_member_order_but_binds_all_inputs() {
        let mut request = fixture(2);
        request.sources[0].member_run_ids = vec![Uuid::from_u128(1001), Uuid::from_u128(1000)];
        request.prior_member_run_ids = vec![Uuid::from_u128(2001), Uuid::from_u128(2000)];
        let build = "a".repeat(64);
        let hash = request.business_hash(&build).unwrap();
        let mut operational = request.clone();
        operational.intent_key = "another-intent".into();
        operational.retry.max_attempts += 1;
        operational.sources[0].member_run_ids.reverse();
        operational.prior_member_run_ids.reverse();
        assert_eq!(operational.business_hash(&build).unwrap(), hash);
        for kind in 0..6 {
            let mut changed = request.clone();
            match kind {
                0 => changed.sources[0].evidence_run_id = Uuid::from_u128(999),
                1 => changed.sources[0].as_of += Duration::microseconds(1),
                2 => changed.sources[0].member_run_ids.push(Uuid::from_u128(999)),
                3 => changed.prior_member_run_ids.push(Uuid::from_u128(999)),
                4 => changed.previous_episode_run_id = Some(Uuid::from_u128(999)),
                _ => changed.calendar.version.push_str("-revised"),
            }
            assert_ne!(changed.business_hash(&build).unwrap(), hash, "{kind}");
        }
        assert_ne!(request.business_hash(&"b".repeat(64)).unwrap(), hash);
    }
}
