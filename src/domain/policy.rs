use super::{
    error::{DomainError, Result},
    record::required,
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// JSON objects are recursively ordered by serde_json's BTreeMap representation.
/// Semantic sets must be sorted before hashing. No floating point domain values.
pub fn content_hash<T: Serialize>(value: &T) -> Result<String> {
    let value = serde_json::to_value(value)
        .map_err(|_| DomainError::invalid("hash", "cannot serialize content"))?;
    let bytes = serde_json::to_vec(&value)
        .map_err(|_| DomainError::invalid("hash", "cannot serialize content"))?;
    Ok(raw_hash(&bytes))
}
pub fn raw_hash(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frozen<T> {
    pub version: String,
    pub hash: String,
    pub content: T,
}
impl<T: Serialize> Frozen<T> {
    pub fn new(version: String, content: T) -> Result<Self> {
        required(&version, "policy.version")?;
        Ok(Self {
            version,
            hash: content_hash(&content)?,
            content,
        })
    }
    pub fn validate(&self) -> Result<()> {
        required(&self.version, "policy.version")?;
        if self.hash != content_hash(&self.content)? {
            return Err(DomainError::new(
                "context_conflict",
                "policy.hash",
                "frozen content was changed",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityPolicy {
    pub source_delays_seconds: BTreeMap<String, i64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionPolicy {
    pub source_priority: BTreeMap<String, u32>,
    pub parser_versions: BTreeMap<String, String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarPolicy {
    pub revision_ids: BTreeSet<Uuid>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UniversePolicy {
    /// None is unknown, Some(empty) is a known empty research scope.
    pub securities: Option<BTreeSet<String>>,
    pub evidence: String,
    /// Optional complete source-day roster, independent of local capture pages.
    /// Omission preserves the JSON and hashes of previously sealed policies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_daily: Option<ObservedDailyUniverse>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedDailyUniverse {
    pub source: String,
    pub observed_at: DateTime<Utc>,
    /// Date -> exchange -> securities with daily rows in the complete source.
    /// Empty exchange sets are explicit; absent dates are not known-empty days.
    pub days: BTreeMap<NaiveDate, BTreeMap<String, BTreeSet<String>>>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualityPolicy {
    pub news_window_seconds: u32,
    pub minimum_coverage_bps: u16,
    pub news_sources: BTreeSet<String>,
    pub allow_title_only: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policies {
    pub availability: Frozen<AvailabilityPolicy>,
    pub selection: Frozen<SelectionPolicy>,
    pub calendar: Frozen<CalendarPolicy>,
    pub universe: Frozen<UniversePolicy>,
    pub quality: Option<Frozen<QualityPolicy>>,
}
impl Policies {
    pub fn validate(&self) -> Result<()> {
        self.availability.validate()?;
        self.selection.validate()?;
        self.calendar.validate()?;
        self.universe.validate()?;
        for (source, delay) in &self.availability.content.source_delays_seconds {
            required(source, "source")?;
            if !(0..=31_536_000).contains(delay) {
                return Err(DomainError::invalid(
                    "source_delay",
                    "must be between zero and one year",
                ));
            }
            if !self.selection.content.source_priority.contains_key(source)
                || !self.selection.content.parser_versions.contains_key(source)
            {
                return Err(DomainError::invalid(
                    "selection",
                    "every declared source needs frozen priority and parser",
                ));
            }
        }
        if self.selection.content.source_priority.keys().ne(self
            .availability
            .content
            .source_delays_seconds
            .keys())
            || self.selection.content.parser_versions.keys().ne(self
                .availability
                .content
                .source_delays_seconds
                .keys())
        {
            return Err(DomainError::invalid(
                "selection",
                "source sets must match across policies",
            ));
        }
        for parser in self.selection.content.parser_versions.values() {
            required(parser, "parser_version")?;
        }
        if self.universe.content.securities.is_some() {
            required(&self.universe.content.evidence, "universe.evidence")?;
        }
        if let Some(observed) = &self.universe.content.observed_daily {
            required(&self.universe.content.evidence, "universe.evidence")?;
            validate_timestamp(observed.observed_at, "universe.observed_at")?;
            if self.universe.content.securities.is_some()
                || !self
                    .selection
                    .content
                    .source_priority
                    .contains_key(&observed.source)
                || observed.days.is_empty()
                || observed.days.len() > 7
            {
                return Err(DomainError::invalid(
                    "universe.observed_daily",
                    "exclusive bounded source-day scope required",
                ));
            }
            let first = *observed.days.keys().next().expect("nonempty");
            let last = *observed.days.keys().next_back().expect("nonempty");
            if (last - first).num_days() >= 7 {
                return Err(DomainError::invalid(
                    "universe.observed_daily",
                    "range must be at most seven days",
                ));
            }
            let exchanges: BTreeSet<_> = observed.days.values().next().unwrap().keys().collect();
            if exchanges.is_empty() || exchanges.len() > 16 {
                return Err(DomainError::invalid(
                    "universe.observed_daily",
                    "bounded exchange scope required",
                ));
            }
            for day in observed.days.values() {
                if day.keys().collect::<BTreeSet<_>>() != exchanges {
                    return Err(DomainError::invalid(
                        "universe.observed_daily",
                        "exchange scope must match across dates",
                    ));
                }
                let mut seen = BTreeSet::new();
                for (exchange, securities) in day {
                    required(exchange, "universe.exchange")?;
                    for security in securities {
                        required(security, "universe.security")?;
                        if !seen.insert(security) || seen.len() > 10000 {
                            return Err(DomainError::invalid(
                                "universe.observed_daily",
                                "duplicate security or daily bound exceeded",
                            ));
                        }
                    }
                }
            }
        }
        if let Some(quality) = &self.quality {
            quality.validate()?;
            if quality.content.news_window_seconds == 0
                || quality.content.news_window_seconds > 31_536_000
            {
                return Err(DomainError::invalid(
                    "news_window_seconds",
                    "expected window between one second and one year",
                ));
            }
            if quality.content.minimum_coverage_bps > 10000 {
                return Err(DomainError::invalid(
                    "minimum_coverage_bps",
                    "must be <=10000",
                ));
            }
            for source in &quality.content.news_sources {
                if !self.selection.content.source_priority.contains_key(source) {
                    return Err(DomainError::invalid("news_sources", "unknown source"));
                }
            }
        }
        Ok(())
    }
    pub fn validate_context(&self, context: &ReadContext) -> Result<()> {
        self.validate()?;
        context.validate()?;
        if context.availability_policy_version != self.availability.version
            || context.source_selection_policy_version != self.selection.version
            || context.calendar_version != self.calendar.version
            || context.universe_version != self.universe.version
        {
            return Err(DomainError::new(
                "context_conflict",
                "read_context",
                "policy versions do not match frozen dataset",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadContext {
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub data_version: Uuid,
    pub availability_policy_version: String,
    pub source_selection_policy_version: String,
    pub calendar_version: String,
    pub universe_version: String,
}
impl ReadContext {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.as_of, "as_of")?;
        if self.data_version.is_nil() {
            return Err(DomainError::invalid("data_version", "missing dataset"));
        }
        for value in [
            &self.availability_policy_version,
            &self.source_selection_policy_version,
            &self.calendar_version,
            &self.universe_version,
        ] {
            required(value, "policy_version")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn immutable_hash_and_no_implicit_context() {
        let mut policy = Frozen::new(
            "v1".into(),
            AvailabilityPolicy {
                source_delays_seconds: BTreeMap::from([("TEST.source".into(), 0)]),
            },
        )
        .unwrap();
        policy.validate().unwrap();
        policy
            .content
            .source_delays_seconds
            .insert("TEST.source".into(), 5);
        assert_eq!(policy.validate().unwrap_err().code, "context_conflict");
        assert!(serde_json::from_str::<ReadContext>(r#"{"mode":"strict_live"}"#).is_err());
        assert_eq!(
            content_hash(&serde_json::json!({"a":1,"b":2})).unwrap(),
            content_hash(&serde_json::json!({"b":2,"a":1})).unwrap()
        );
    }
}
