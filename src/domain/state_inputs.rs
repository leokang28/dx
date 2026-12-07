//! Complete fixed-pool observations. Dynamic membership never enters the frozen price path.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    market_rules::CalendarSnapshot,
    policy::content_hash,
    record::Provenance,
    source_read::exchange_for_code,
    state_numeric::number,
    state_rules::StateRules,
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, NaiveDate, Timelike, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, io::Write};
use uuid::Uuid;

pub(crate) fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "state source, pool or historical context differs",
    )
}
pub(super) fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "state window exceeds registered budget",
    )
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateMember {
    pub security_id: String,
    pub confirmed_at: DateTime<Utc>,
    pub valid_until: Option<DateTime<Utc>>,
    pub core: bool,
    pub core_valid_until: Option<DateTime<Utc>>,
    pub evidence_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateSecurityInput {
    pub security_id: String,
    pub available_at: DateTime<Utc>,
    pub feature_hash: String,
    pub raw_close: Option<String>,
    pub adj_factor: Option<String>,
    pub amount_cny: Option<String>,
    pub amount_baseline_cny: Option<String>,
    pub residual: Option<String>,
    pub z: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateDailyInput {
    pub session_date: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub report_id: Uuid,
    pub report_hash: String,
    pub episode_run_id: Uuid,
    pub episode_run_hash: String,
    /// None means source coverage cannot establish presence/absence.
    pub candidate: Option<bool>,
    pub independent_evidence: Option<bool>,
    pub discovery_complete: bool,
    pub confirmation_complete: bool,
    pub confirmation_source_hash: Option<String>,
    pub discovery: Vec<String>,
    pub confirmed: Vec<StateMember>,
    pub observations: Vec<StateSecurityInput>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateInputs {
    pub episode_id: String,
    pub provenance: Provenance,
    pub mode: Mode,
    pub policy_hash: String,
    pub prior_member_hash: Option<String>,
    pub prior_member_as_of: Option<DateTime<Utc>>,
    pub calendar: CalendarSnapshot,
    pub pool: Vec<StateMember>,
    /// First close freezes equal initial shares. Subsequent frames retain that pool and anchor.
    pub days: Vec<StateDailyInput>,
}
fn code(s: &str, p: Provenance) -> Result<()> {
    let s = if p == Provenance::Synthetic {
        s.strip_prefix("TEST.")
            .ok_or_else(|| conflict("synthetic_namespace"))?
    } else {
        s
    };
    exchange_for_code(s)?;
    Ok(())
}
fn member(m: &StateMember, p: Provenance, as_of: DateTime<Utc>) -> Result<()> {
    code(&m.security_id, p)?;
    validate_timestamp(m.confirmed_at, "confirmed_at")?;
    if m.confirmed_at > as_of || !digest(&m.evidence_hash) {
        return Err(conflict("member_confirmation"));
    }
    if let Some(until) = m.valid_until {
        validate_timestamp(until, "valid_until")?;
        if until <= m.confirmed_at {
            return Err(conflict("member_validity"));
        }
    }
    if let Some(until) = m.core_valid_until {
        validate_timestamp(until, "core_valid_until")?;
        if !m.core
            || until <= m.confirmed_at
            || m.valid_until
                .is_some_and(|membership_end| until > membership_end)
        {
            return Err(conflict("core_validity"));
        }
    } else if m.core && m.valid_until.is_some() {
        return Err(conflict("core_validity"));
    }
    Ok(())
}
pub(crate) fn bounded_encoding(value: &impl Serialize, maximum: usize) -> Result<()> {
    encoded_size(value, maximum).map(|_| ())
}

/// Count the same bounded canonical encoding without allocating its byte buffer.
pub(crate) fn encoded_size(value: &impl Serialize, maximum: usize) -> Result<usize> {
    struct Budget {
        used: usize,
        maximum: usize,
    }
    impl Write for Budget {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.used = self
                .used
                .checked_add(bytes.len())
                .ok_or_else(|| std::io::Error::other("capacity"))?;
            if self.used > self.maximum {
                return Err(std::io::Error::other("capacity"));
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut budget = Budget { used: 0, maximum };
    serde_json::to_writer(&mut budget, value).map_err(|_| capacity("state_bytes"))?;
    Ok(budget.used)
}
impl StateInputs {
    pub fn validate(&self, rules: &StateRules) -> Result<()> {
        rules.validate()?;
        if self.days.is_empty()
            || self.days.len() > rules.maximum_sessions
            || self.pool.len() > rules.maximum_members
        {
            return Err(capacity("state_dimensions"));
        }
        let count = self.days.iter().try_fold(0usize, |n, d| {
            n.checked_add(d.observations.len())
                .ok_or_else(|| capacity("state_observations"))
        })?;
        if count > rules.maximum_observations {
            return Err(capacity("state_observations"));
        }
        bounded_encoding(self, rules.maximum_input_bytes)?;
        self.calendar.validate()?;
        if self.mode != Mode::Exploratory {
            return Err(DomainError::new(
                "capability_missing",
                "mode",
                "M1-derived states support exploratory only",
            ));
        }
        if !digest(&self.episode_id)
            || !digest(&self.policy_hash)
            || self.prior_member_hash.as_ref().is_some_and(|h| !digest(h))
        {
            return Err(conflict("state_identity"));
        }
        let freeze = self.days[0].as_of;
        match (&self.prior_member_hash, self.prior_member_as_of) {
            (Some(_), Some(t)) if t < freeze => {
                validate_timestamp(t, "prior_member_as_of")?;
            }
            (None, None) if self.pool.is_empty() => {}
            _ => return Err(conflict("prior_members")),
        }
        if self
            .pool
            .windows(2)
            .any(|w| w[0].security_id >= w[1].security_id)
        {
            return Err(conflict("pool_order"));
        }
        for m in &self.pool {
            member(
                m,
                self.provenance,
                self.prior_member_as_of
                    .ok_or_else(|| conflict("prior_members"))?,
            )?;
            if m.confirmed_at >= freeze || m.valid_until.is_some_and(|t| t <= freeze) {
                return Err(conflict("frozen_membership"));
            }
            if m.core && m.core_valid_until.is_some_and(|t| t <= freeze) {
                return Err(conflict("frozen_core"));
            }
        }
        let first = self.days[0].session_date;
        let last = self.days.last().expect("nonempty").session_date;
        let expected = self
            .calendar
            .trading_days()?
            .into_iter()
            .filter(|d| *d >= first && *d <= last)
            .collect::<Vec<_>>();
        if expected != self.days.iter().map(|d| d.session_date).collect::<Vec<_>>() {
            return Err(conflict("state_calendar"));
        }
        let mut previous = None;
        let mut reports = BTreeSet::new();
        let mut episodes = BTreeSet::new();
        for d in &self.days {
            if d.confirmation_source_hash
                .as_ref()
                .is_some_and(|h| !digest(h))
                || ((d.confirmation_complete || !d.confirmed.is_empty())
                    && d.confirmation_source_hash.is_none())
            {
                return Err(conflict("dynamic_confirmation_source"));
            }
            validate_timestamp(d.as_of, "state_as_of")?;
            let local = d.as_of.with_timezone(&chrono_tz::Asia::Shanghai);
            if local.date_naive() != d.session_date
                || local.hour() < 15
                || previous.is_some_and(|p| p >= d.as_of)
                || d.report_id.is_nil()
                || d.episode_run_id.is_nil()
                || !digest(&d.report_hash)
                || !digest(&d.episode_run_hash)
                || !reports.insert(d.report_id)
                || !episodes.insert(d.episode_run_id)
            {
                return Err(conflict("state_day"));
            }
            previous = Some(d.as_of);
            if [d.discovery.len(), d.confirmed.len(), d.observations.len()]
                .into_iter()
                .any(|n| n > rules.maximum_members)
            {
                return Err(capacity("state_members"));
            }
            if d.discovery.windows(2).any(|w| w[0] >= w[1])
                || d.confirmed
                    .windows(2)
                    .any(|w| w[0].security_id >= w[1].security_id)
                || d.observations
                    .windows(2)
                    .any(|w| w[0].security_id >= w[1].security_id)
            {
                return Err(conflict("state_order"));
            }
            for c in &d.discovery {
                code(c, self.provenance)?;
            }
            for m in &d.confirmed {
                member(m, self.provenance, d.as_of)?;
                if m.valid_until.is_some_and(|t| t <= d.as_of) {
                    return Err(conflict("dynamic_membership"));
                }
            }
            for o in &d.observations {
                code(&o.security_id, self.provenance)?;
                validate_timestamp(o.available_at, "feature_available_at")?;
                if o.available_at > d.as_of || !digest(&o.feature_hash) {
                    return Err(conflict("state_feature_time"));
                }
                for (v, positive) in [
                    (&o.raw_close, true),
                    (&o.adj_factor, true),
                    (&o.amount_cny, false),
                    (&o.amount_baseline_cny, true),
                ] {
                    if let Some(v) = v {
                        let n = number(v)?;
                        if n < Decimal::ZERO || (positive && n == Decimal::ZERO) {
                            return Err(DomainError::invalid(
                                "state_value",
                                "positive price/factor/baseline and nonnegative amount required",
                            ));
                        }
                    }
                }
                for v in [&o.residual, &o.z].into_iter().flatten() {
                    number(v)?;
                }
            }
        }
        Ok(())
    }
    pub fn content_hash(&self, rules: &StateRules) -> Result<String> {
        self.validate(rules)?;
        content_hash(self)
    }
}

#[cfg(test)]
#[path = "state_input_tests.rs"]
pub(crate) mod tests;
