//! Immutable source references, independent of M0 revision identifiers.
use super::{
    error::{DomainError, Result},
    news_input::*,
    policy::content_hash,
    source_read::*,
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    content = "window",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum InputScope {
    Market(DailyReadRequest),
    News(NewsReadRequest),
}
impl InputScope {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Market(v) => v.validate(),
            Self::News(v) => v.validate(),
        }
    }
    pub fn as_of(&self) -> DateTime<Utc> {
        match self {
            Self::Market(v) => v.as_of,
            Self::News(v) => v.as_of,
        }
    }
    pub fn source(&self) -> &'static str {
        match self {
            Self::Market(_) => "market.postgres.stock_daily",
            Self::News(_) => SOURCE,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InputPlan {
    pub version: String,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub units: Vec<InputScope>,
}
impl InputPlan {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.as_of, "as_of")?;
        if self.version != "direct-plan-v1" || self.units.is_empty() || self.units.len() > 256 {
            return Err(DomainError::invalid(
                "plan",
                "versioned plan requires 1..256 source units",
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for scope in &self.units {
            scope.validate()?;
            if scope.as_of() != self.as_of || !seen.insert(content_hash(scope)?) {
                return Err(DomainError::invalid(
                    "units",
                    "inconsistent as_of or duplicate scope",
                ));
            }
        }
        for (i, left) in self.units.iter().enumerate() {
            for right in &self.units[i + 1..] {
                let overlaps = match (left, right) {
                    (InputScope::News(a), InputScope::News(b)) => a.from < b.to && b.from < a.to,
                    (InputScope::Market(a), InputScope::Market(b)) => {
                        a.from < b.to
                            && b.from < a.to
                            && match (&a.securities, &b.securities) {
                                (Some(a), Some(b)) => !a.is_disjoint(b),
                                _ => true,
                            }
                    }
                    _ => false,
                };
                if overlaps {
                    return Err(DomainError::invalid(
                        "units",
                        "overlapping source membership is not allowed",
                    ));
                }
            }
        }
        if self.mode == Mode::HistoricalPublic
            && self
                .units
                .iter()
                .any(|s| matches!(s, InputScope::Market(_)))
        {
            return Err(DomainError::new(
                "capability_missing",
                "mode",
                "daily public timing is unverified",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(
    tag = "kind",
    content = "key",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum InputKey {
    Market(DailySourceKey),
    News(NewsKey),
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InputMember {
    pub key: InputKey,
    pub source_content_hash: String,
    pub rejection: Option<DomainError>,
}
impl InputMember {
    pub fn validate(&self, scope: &InputScope) -> Result<()> {
        if self.source_content_hash.len() != 64
            || !self
                .source_content_hash
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err(DomainError::invalid(
                "source_content_hash",
                "SHA256 required",
            ));
        }
        match (&self.key, scope) {
            (InputKey::Market(k), InputScope::Market(w))
                if k.time.date() >= w.from
                    && k.time.date() < w.to
                    && k.time.time() == chrono::NaiveTime::MIN
                    && w.securities.as_ref().is_none_or(|s| s.contains(&k.code)) =>
            {
                exchange_for_code(&k.code)?;
            }
            (InputKey::News(k), InputScope::News(w))
                if k.published_at >= w.from && k.published_at < w.to =>
            {
                k.validate()?
            }
            _ => {
                return Err(DomainError::invalid(
                    "key",
                    "source key outside declared scope",
                ));
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UnitMetadata {
    pub scope: InputScope,
    pub projection_version: String,
    pub parser_version: String,
    pub started_at: DateTime<Utc>,
    pub first_read_at: DateTime<Utc>,
    pub scanned: usize,
    pub accepted: usize,
    pub rejected: usize,
    pub source_scan_hash: String,
}
#[derive(Clone, Debug)]
pub struct CapturedUnit {
    pub metadata: UnitMetadata,
    pub members: Vec<InputMember>,
}
impl CapturedUnit {
    pub fn validate(&self) -> Result<()> {
        let m = &self.metadata;
        m.scope.validate()?;
        validate_timestamp(m.started_at, "started_at")?;
        validate_timestamp(m.first_read_at, "first_read_at")?;
        if m.first_read_at < m.started_at
            || m.scanned != self.members.len()
            || m.scanned != m.accepted + m.rejected
            || m.scanned > 100_000
            || self
                .members
                .iter()
                .filter(|r| r.rejection.is_some())
                .count()
                != m.rejected
        {
            return Err(DomainError::invalid("unit", "invalid read times or counts"));
        }
        let expected = match m.scope {
            InputScope::Market(_) => ("stock-daily-text-bits-v1", "stock-daily-final-row-v2"),
            InputScope::News(_) => (PROJECTION, PARSER),
        };
        if (m.projection_version.as_str(), m.parser_version.as_str()) != expected {
            return Err(DomainError::new(
                "version_mismatch",
                "unit",
                "unsupported source projection or parser",
            ));
        }
        let mut previous = None;
        for member in &self.members {
            member.validate(&m.scope)?;
            if previous.is_some_and(|p| p >= &member.key) {
                return Err(DomainError::invalid(
                    "members",
                    "source keys must be unique and ordered",
                ));
            }
            previous = Some(&member.key);
        }
        Ok(())
    }
    pub fn from_daily(read: &DailyRead) -> Self {
        let s = &read.summary;
        let mut members = read
            .accepted
            .iter()
            .map(|r| InputMember {
                key: InputKey::Market(r.reference.key.clone()),
                source_content_hash: r.reference.source_content_hash.clone(),
                rejection: None,
            })
            .chain(read.rejected.iter().map(|r| InputMember {
                key: InputKey::Market(r.reference.key.clone()),
                source_content_hash: r.reference.source_content_hash.clone(),
                rejection: Some(r.error.clone()),
            }))
            .collect::<Vec<_>>();
        members.sort_by(|a, b| a.key.cmp(&b.key));
        Self {
            metadata: UnitMetadata {
                scope: InputScope::Market(s.scope.clone()),
                projection_version: s.projection_version.clone(),
                parser_version: s.parser_version.clone(),
                started_at: s.started_at,
                first_read_at: s.first_read_at,
                scanned: s.scanned,
                accepted: s.accepted,
                rejected: s.rejected,
                source_scan_hash: s.content_hash.clone(),
            },
            members,
        }
    }
    pub fn from_news(read: &NewsRead) -> Self {
        let s = &read.summary;
        let mut members = read
            .accepted
            .iter()
            .map(|r| InputMember {
                key: InputKey::News(r.reference.key.clone()),
                source_content_hash: r.reference.source_content_hash.clone(),
                rejection: None,
            })
            .chain(read.rejected.iter().map(|r| InputMember {
                key: InputKey::News(r.reference.key.clone()),
                source_content_hash: r.reference.source_content_hash.clone(),
                rejection: Some(r.error.clone()),
            }))
            .collect::<Vec<_>>();
        members.sort_by(|a, b| a.key.cmp(&b.key));
        Self {
            metadata: UnitMetadata {
                scope: InputScope::News(s.scope.clone()),
                projection_version: s.projection_version.clone(),
                parser_version: s.parser_version.clone(),
                started_at: s.started_at,
                first_read_at: s.first_read_at,
                scanned: s.scanned,
                accepted: s.accepted,
                rejected: s.rejected,
                source_scan_hash: s.content_hash.clone(),
            },
            members,
        }
    }
}
