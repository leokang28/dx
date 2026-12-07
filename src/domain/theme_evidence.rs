//! M2 evidence contracts. Link provenance, support and availability are independent.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    record::{Provenance, Validity},
    source_read::exchange_for_code,
    time::{Mode, TimeEvidence, VersionTimes, availability, validate_timestamp},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_THEME_LINKS: usize = 100_000;

fn bounded(value: &str, maximum: usize, field: &str) -> Result<()> {
    if value.trim().is_empty() || value.len() > maximum || value.chars().any(char::is_control) {
        return Err(DomainError::invalid(
            field,
            "bounded nonempty identifier required",
        ));
    }
    Ok(())
}
fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ThemeOrigin {
    NewsEvent { event_id: String },
    MarketGroup { group_id: String },
    BusinessTarget { namespace: String, target: String },
}
impl ThemeOrigin {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::NewsEvent { event_id } if digest(event_id) => Ok(()),
            Self::MarketGroup { group_id } if digest(group_id) => Ok(()),
            Self::BusinessTarget { namespace, target } => {
                bounded(namespace, 128, "business_namespace")?;
                bounded(target, 256, "business_target")
            }
            _ => Err(DomainError::invalid(
                "theme_origin",
                "valid immutable source identity required",
            )),
        }
    }
    pub fn theme_id(&self) -> Result<String> {
        self.validate()?;
        content_hash(&("theme-origin-v1", self))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    FundamentalLink,
    NewsLink,
    TradingLink,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceSupport {
    Supports,
    Refutes,
    Uncertain,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceQuality {
    BusinessSourceFact,
    ExplicitSecurityCode,
    VerifiedHistoricalName,
    CurrentNameHint,
    UnvalidatedGroup,
    PassedRegisteredNull,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ThemeEvidenceRef {
    News {
        report_id: Uuid,
        candidate_ordinal: usize,
        anchor_evidence_id: Uuid,
        entity_index: usize,
        fact_index: Option<usize>,
    },
    Group {
        report_id: Uuid,
        group_id: String,
    },
    BusinessFact {
        dataset_id: Uuid,
        revision_id: Uuid,
    },
}
impl ThemeEvidenceRef {
    pub fn validate(&self) -> Result<()> {
        let valid = match self {
            Self::News {
                report_id,
                candidate_ordinal,
                anchor_evidence_id,
                entity_index,
                fact_index,
            } => {
                !report_id.is_nil()
                    && !anchor_evidence_id.is_nil()
                    && *candidate_ordinal < 10000
                    && *entity_index < 100000
                    && fact_index.is_none_or(|i| i < 100000)
            }
            Self::Group {
                report_id,
                group_id,
            } => !report_id.is_nil() && digest(group_id),
            Self::BusinessFact {
                dataset_id,
                revision_id,
            } => !dataset_id.is_nil() && !revision_id.is_nil(),
        };
        if !valid {
            return Err(DomainError::invalid(
                "evidence_ref",
                "typed bounded source reference required",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeLinkEvidence {
    pub origin: ThemeOrigin,
    pub security_id: String,
    pub provenance: Provenance,
    pub link_kind: LinkKind,
    pub evidence: ThemeEvidenceRef,
    pub support: EvidenceSupport,
    pub quality: EvidenceQuality,
    pub validity: Validity,
    pub known_at: TimeEvidence,
    pub observed_at: DateTime<Utc>,
    pub source_delay_seconds: i64,
    pub limitations: Vec<String>,
}
impl ThemeLinkEvidence {
    pub fn validate(&self) -> Result<()> {
        self.origin.validate()?;
        let security = match self.provenance {
            Provenance::Source => self.security_id.as_str(),
            Provenance::Synthetic => self.security_id.strip_prefix("TEST.").ok_or_else(|| {
                DomainError::invalid("provenance", "synthetic security must use TEST. namespace")
            })?,
        };
        exchange_for_code(security)?;
        self.evidence.validate()?;
        self.validity.validate()?;
        self.known_at.validate("known_at")?;
        validate_timestamp(self.observed_at, "observed_at")?;
        if !(0..=31_536_000).contains(&self.source_delay_seconds) {
            return Err(DomainError::invalid(
                "source_delay_seconds",
                "delay must be between zero and one year",
            ));
        }
        let compatible = matches!(
            (&self.link_kind, &self.evidence, &self.quality),
            (
                LinkKind::FundamentalLink,
                ThemeEvidenceRef::BusinessFact { .. },
                EvidenceQuality::BusinessSourceFact
            ) | (
                LinkKind::NewsLink,
                ThemeEvidenceRef::News { .. },
                EvidenceQuality::ExplicitSecurityCode
                    | EvidenceQuality::VerifiedHistoricalName
                    | EvidenceQuality::CurrentNameHint
            ) | (
                LinkKind::TradingLink,
                ThemeEvidenceRef::Group { .. },
                EvidenceQuality::UnvalidatedGroup | EvidenceQuality::PassedRegisteredNull
            )
        );
        if !compatible {
            return Err(DomainError::invalid(
                "link_kind",
                "source and quality do not support this link kind",
            ));
        }
        if let (
            ThemeOrigin::MarketGroup { group_id: origin },
            ThemeEvidenceRef::Group {
                group_id: evidence, ..
            },
        ) = (&self.origin, &self.evidence)
            && origin != evidence
        {
            return Err(DomainError::new(
                "context_conflict",
                "group_id",
                "group source differs from theme origin",
            ));
        }
        if self.limitations.len() > 32 {
            return Err(DomainError::invalid(
                "limitations",
                "at most 32 limitations required",
            ));
        }
        for limitation in &self.limitations {
            bounded(limitation, 256, "limitation")?;
        }
        if self.quality == EvidenceQuality::CurrentNameHint
            && !self
                .limitations
                .iter()
                .any(|v| v == "current_names_are_hints")
        {
            return Err(DomainError::invalid(
                "quality",
                "current name hints require explicit historical limitation",
            ));
        }
        Ok(())
    }
    pub fn available_at(&self, mode: Mode) -> Result<Option<DateTime<Utc>>> {
        self.validate()?;
        if mode == Mode::HistoricalPublic && self.quality == EvidenceQuality::CurrentNameHint {
            return Ok(None);
        }
        let times = VersionTimes {
            version_published_at: self.known_at.clone(),
            version_first_seen_at: TimeEvidence::Trusted {
                at: self.observed_at,
                evidence: "immutable_source_observation".into(),
            },
            ingested_at: self.observed_at,
        };
        Ok(availability(mode, &times, self.source_delay_seconds)?.at)
    }
    pub fn visible_at(&self, as_of: DateTime<Utc>, mode: Mode) -> Result<bool> {
        validate_timestamp(as_of, "as_of")?;
        Ok(self.available_at(mode)?.is_some_and(|at| at <= as_of) && self.validity.contains(as_of))
    }
    pub fn fingerprint(&self) -> Result<String> {
        self.validate()?;
        content_hash(self)
    }
    /// Verify membership in the request context; adapters additionally verify source rows.
    pub fn validate_context(&self, report_id: Uuid, dataset_id: Option<Uuid>) -> Result<()> {
        self.validate()?;
        let matches = match &self.evidence {
            ThemeEvidenceRef::News { report_id: id, .. }
            | ThemeEvidenceRef::Group { report_id: id, .. } => *id == report_id,
            ThemeEvidenceRef::BusinessFact { dataset_id: id, .. } => Some(*id) == dataset_id,
        };
        if !matches {
            return Err(DomainError::new(
                "context_conflict",
                "evidence_ref",
                "evidence does not belong to requested source context",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn evidence() -> ThemeLinkEvidence {
        ThemeLinkEvidence {
            origin: ThemeOrigin::NewsEvent {
                event_id: "a".repeat(64),
            },
            security_id: "000001.SZ".into(),
            provenance: Provenance::Source,
            link_kind: LinkKind::NewsLink,
            evidence: ThemeEvidenceRef::News {
                report_id: Uuid::from_u128(1),
                candidate_ordinal: 0,
                anchor_evidence_id: Uuid::from_u128(2),
                entity_index: 0,
                fact_index: Some(0),
            },
            support: EvidenceSupport::Refutes,
            quality: EvidenceQuality::ExplicitSecurityCode,
            validity: Validity {
                valid_from: "2026-11-16T02:00:00Z".parse().unwrap(),
                valid_to: None,
            },
            known_at: TimeEvidence::Trusted {
                at: "2026-11-16T03:00:00Z".parse().unwrap(),
                evidence: "published_terminal_article".into(),
            },
            observed_at: "2026-11-18T08:00:00Z".parse().unwrap(),
            source_delay_seconds: 0,
            limitations: vec![],
        }
    }
    #[test]
    fn evidence_time_respects_publication_validity_and_actual_live_observation() {
        let mut e = evidence();
        let at = "2026-11-17T08:00:00Z".parse().unwrap();
        assert!(e.visible_at(at, Mode::Exploratory).unwrap());
        assert!(!e.visible_at(at, Mode::StrictLive).unwrap());
        e.validity.valid_from = "2026-11-18T00:00:00Z".parse().unwrap();
        assert!(!e.visible_at(at, Mode::Exploratory).unwrap());
        e.validity.valid_from = "2026-11-16T02:00:00Z".parse().unwrap();
        e.validity.valid_to = Some(at);
        assert!(!e.visible_at(at, Mode::Exploratory).unwrap());
        e.validity.valid_to = None;
        e.known_at = TimeEvidence::Missing {
            reason: "unknown_publication".into(),
        };
        assert!(!e.visible_at(at, Mode::Exploratory).unwrap());
    }
    #[test]
    fn link_kind_quality_and_source_context_cannot_be_silently_promoted() {
        let mut e = evidence();
        e.validate_context(Uuid::from_u128(1), None).unwrap();
        assert!(e.validate_context(Uuid::from_u128(3), None).is_err());
        e.link_kind = LinkKind::FundamentalLink;
        assert!(e.validate().is_err());
        e.link_kind = LinkKind::NewsLink;
        e.quality = EvidenceQuality::CurrentNameHint;
        assert!(e.validate().is_err());
        e.limitations.push("current_names_are_hints".into());
        e.validate().unwrap();
        assert_eq!(e.available_at(Mode::HistoricalPublic).unwrap(), None);
        let before = e.fingerprint().unwrap();
        e.support = EvidenceSupport::Supports;
        assert_ne!(before, e.fingerprint().unwrap());
        e.security_id = "invalid".into();
        assert!(e.validate().is_err());
    }
    #[test]
    fn theme_identity_is_typed_and_group_reference_must_match() {
        let event = ThemeOrigin::NewsEvent {
            event_id: "a".repeat(64),
        };
        let group = ThemeOrigin::MarketGroup {
            group_id: "a".repeat(64),
        };
        assert_ne!(event.theme_id().unwrap(), group.theme_id().unwrap());
        let mut e = evidence();
        e.origin = group;
        e.link_kind = LinkKind::TradingLink;
        e.quality = EvidenceQuality::UnvalidatedGroup;
        e.evidence = ThemeEvidenceRef::Group {
            report_id: Uuid::from_u128(1),
            group_id: "b".repeat(64),
        };
        assert!(e.validate().is_err());
    }
}
