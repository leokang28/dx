use super::error::{DomainError, Result};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    StrictLive,
    HistoricalPublic,
    Exploratory,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum TimeEvidence {
    Trusted { at: DateTime<Utc>, evidence: String },
    Unverified { at: DateTime<Utc>, reason: String },
    Missing { reason: String },
}
impl TimeEvidence {
    pub fn at(&self) -> Option<DateTime<Utc>> {
        match self {
            Self::Trusted { at, .. } | Self::Unverified { at, .. } => Some(*at),
            Self::Missing { .. } => None,
        }
    }
    pub fn trusted(&self) -> Option<DateTime<Utc>> {
        match self {
            Self::Trusted { at, .. } => Some(*at),
            _ => None,
        }
    }
    pub fn validate(&self, field: &str) -> Result<()> {
        let detail = match self {
            Self::Trusted { evidence, .. } => evidence,
            Self::Unverified { reason, .. } | Self::Missing { reason } => reason,
        };
        if detail.trim().is_empty() {
            return Err(DomainError::invalid(
                field,
                "time evidence or missing reason required",
            ));
        }
        if let Some(at) = self.at() {
            validate_timestamp(at, field)?;
        }
        Ok(())
    }
}

/// These timestamps belong to this revision, never to the original article.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VersionTimes {
    pub version_published_at: TimeEvidence,
    pub version_first_seen_at: TimeEvidence,
    pub ingested_at: DateTime<Utc>,
}
impl VersionTimes {
    pub fn validate(&self) -> Result<()> {
        self.version_published_at.validate("version_published_at")?;
        self.version_first_seen_at
            .validate("version_first_seen_at")?;
        validate_timestamp(self.ingested_at, "ingested_at")
    }
}

pub fn validate_timestamp(at: DateTime<Utc>, field: &str) -> Result<()> {
    if !at.timestamp_subsec_nanos().is_multiple_of(1000) {
        return Err(DomainError::new(
            "invalid_timestamp",
            field,
            "PostgreSQL supports microseconds; sub-microsecond precision is rejected",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Availability {
    pub at: Option<DateTime<Utc>>,
    pub reasons: Vec<String>,
}

pub fn availability(mode: Mode, times: &VersionTimes, delay_seconds: i64) -> Result<Availability> {
    times.validate()?;
    if !(0..=31_536_000).contains(&delay_seconds) {
        return Err(DomainError::invalid(
            "source_delay_seconds",
            "expected nonnegative delay <= one year",
        ));
    }
    let mut reasons = Vec::new();
    if times.version_first_seen_at.trusted().is_none() {
        reasons.push("missing_trusted_first_seen".into());
    }
    let at = match mode {
        Mode::StrictLive => {
            if times
                .version_published_at
                .trusted()
                .is_some_and(|t| t > times.ingested_at)
            {
                reasons.push("version_published_after_ingested".into());
            }
            if times
                .version_first_seen_at
                .trusted()
                .is_some_and(|t| t > times.ingested_at)
            {
                reasons.push("version_first_seen_after_ingested".into());
            }
            Some(
                [
                    Some(times.ingested_at),
                    times.version_published_at.trusted(),
                    times.version_first_seen_at.trusted(),
                ]
                .into_iter()
                .flatten()
                .max()
                .expect("ingested time exists"),
            )
        }
        Mode::HistoricalPublic => match times.version_published_at.trusted() {
            Some(at) => Some(
                at.checked_add_signed(Duration::seconds(delay_seconds))
                    .ok_or_else(|| {
                        DomainError::new("invalid_timestamp", "available_at", "timestamp overflow")
                    })?,
            ),
            None => {
                reasons.push("missing_version_publication_evidence".into());
                None
            }
        },
        Mode::Exploratory => {
            reasons.push("exploratory_not_research_eligible".into());
            Some(times.version_published_at.at().unwrap_or(times.ingested_at))
        }
    };
    Ok(Availability { at, reasons })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }
    fn trusted(s: &str) -> TimeEvidence {
        TimeEvidence::Trusted {
            at: at(s),
            evidence: "synthetic:version-time".into(),
        }
    }
    #[test]
    fn per_version_capture_and_missing_observation() {
        let mut t = VersionTimes {
            version_published_at: trusted("2026-01-01T09:00:00Z"),
            version_first_seen_at: trusted("2026-01-01T09:10:00Z"),
            ingested_at: at("2026-01-01T09:12:00Z"),
        };
        assert_eq!(
            availability(Mode::StrictLive, &t, 0).unwrap().at,
            Some(t.ingested_at)
        );
        t.version_first_seen_at = TimeEvidence::Missing {
            reason: "not supplied".into(),
        };
        let a = availability(Mode::StrictLive, &t, 0).unwrap();
        assert_eq!(a.at, Some(t.ingested_at));
        assert!(!a.reasons.is_empty());
        t.version_published_at = trusted("2026-01-01T10:00:00Z");
        let later = availability(Mode::StrictLive, &t, 0).unwrap();
        assert_eq!(later.at, Some(at("2026-01-01T10:00:00Z")));
        assert!(
            later
                .reasons
                .iter()
                .any(|r| r == "version_published_after_ingested")
        );
        assert_eq!(
            availability(Mode::HistoricalPublic, &t, 300).unwrap().at,
            Some(at("2026-01-01T10:05:00Z"))
        );
    }
    #[test]
    fn latest_body_cannot_borrow_original_publication() {
        let t = VersionTimes {
            version_published_at: TimeEvidence::Unverified {
                at: at("2020-01-01T09:00:00Z"),
                reason: "original publication only".into(),
            },
            version_first_seen_at: TimeEvidence::Missing {
                reason: "absent".into(),
            },
            ingested_at: at("2026-01-01T09:12:00Z"),
        };
        assert_eq!(
            availability(Mode::HistoricalPublic, &t, 0).unwrap().at,
            None
        );
        assert_eq!(
            availability(Mode::StrictLive, &t, 0).unwrap().at,
            Some(t.ingested_at)
        );
        assert!(availability(Mode::StrictLive, &t, -1).is_err());
        assert!(validate_timestamp(at("2026-01-01T00:00:00.000000001Z"), "time").is_err());
        assert!("2026-01-01T09:12:00".parse::<DateTime<Utc>>().is_err());
    }
}
