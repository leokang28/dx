use super::{
    error::{DomainError, Result},
    time::{TimeEvidence, VersionTimes, validate_timestamp},
    value::{Exact, MoneyUnit, VolumeUnit},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactKind {
    News,
    MarketBar,
    Security,
    Calendar,
    SecurityRelation,
}
impl FactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::News => "news",
            Self::MarketBar => "market_bar",
            Self::Security => "security",
            Self::Calendar => "calendar",
            Self::SecurityRelation => "security_relation",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Upsert,
    Retract,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    Source,
    Synthetic,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityStatus {
    Unverified,
    Supported,
    Partial,
    Unsupported,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    pub name: String,
    pub status: CapabilityStatus,
    pub evidence: String,
    pub limitations: Vec<String>,
}
impl Capability {
    pub fn validate(&self) -> Result<()> {
        required(&self.name, "capability.name")?;
        if self.status != CapabilityStatus::Unverified {
            required(&self.evidence, "capability.evidence")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawPayload {
    pub media_type: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NormalizedRecord {
    /// Current-state observations begin at this project's first durable capture.
    /// Omitted for old records so their canonical evidence hashes do not change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub validity_from_capture: bool,
    pub schema_version: String,
    pub source: String,
    pub logical_fact_id: String,
    pub source_revision_key: String,
    pub source_order: Option<i64>,
    pub source_order_evidence: Option<String>,
    pub parser_version: String,
    pub operation: Operation,
    pub retraction_reason: Option<String>,
    pub times: VersionTimes,
    pub raw_payload: RawPayload,
    pub provenance_kind: Provenance,
    #[serde(flatten)]
    pub fact: Payload,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "fact_kind", content = "payload", rename_all = "snake_case")]
pub enum Payload {
    News(News),
    MarketBar(Bar),
    Security(Security),
    Calendar(Calendar),
    SecurityRelation(Relation),
}
impl Payload {
    pub fn kind(&self) -> FactKind {
        match self {
            Self::News(_) => FactKind::News,
            Self::MarketBar(_) => FactKind::MarketBar,
            Self::Security(_) => FactKind::Security,
            Self::Calendar(_) => FactKind::Calendar,
            Self::SecurityRelation(_) => FactKind::SecurityRelation,
        }
    }
    pub fn security_id(&self) -> Option<&str> {
        match self {
            Self::MarketBar(v) => Some(&v.security_id),
            Self::Security(v) => Some(&v.security_id),
            Self::SecurityRelation(v) => Some(&v.security_id),
            _ => None,
        }
    }
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::News(v) => v.validate(),
            Self::MarketBar(v) => v.validate(),
            Self::Security(v) => v.validate(),
            Self::Calendar(v) => v.validate(),
            Self::SecurityRelation(v) => v.validate(),
        }
    }
}

impl NormalizedRecord {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != "normalized-0.1" {
            return Err(DomainError::invalid("schema_version", "unsupported schema"));
        }
        for (v, name) in [
            (&self.source, "source"),
            (&self.logical_fact_id, "logical_fact_id"),
            (&self.source_revision_key, "source_revision_key"),
            (&self.parser_version, "parser_version"),
            (&self.raw_payload.media_type, "raw_payload.media_type"),
            (&self.raw_payload.text, "raw_payload.text"),
        ] {
            required(v, name)?;
        }
        if self.raw_payload.text.len() > 1_048_576 {
            return Err(DomainError::invalid(
                "raw_payload",
                "maximum 1 MiB per record",
            ));
        }
        if let Some(order) = self.source_order {
            if order < 0 {
                return Err(DomainError::invalid("source_order", "negative order"));
            }
            required(
                self.source_order_evidence.as_deref().unwrap_or(""),
                "source_order_evidence",
            )?;
        }
        if self.operation == Operation::Retract {
            required(
                self.retraction_reason.as_deref().unwrap_or(""),
                "retraction_reason",
            )?;
        }
        if self.provenance_kind == Provenance::Synthetic
            && (!self.source.starts_with("TEST.")
                || !self.logical_fact_id.starts_with("TEST.")
                || self
                    .fact
                    .security_id()
                    .is_some_and(|v| !v.starts_with("TEST.")))
        {
            return Err(DomainError::invalid(
                "provenance_kind",
                "synthetic identifiers must use TEST. namespace",
            ));
        }
        if self.provenance_kind == Provenance::Source
            && (self.source.starts_with("TEST.") || self.logical_fact_id.starts_with("TEST."))
        {
            return Err(DomainError::invalid(
                "provenance_kind",
                "TEST. namespace cannot claim source provenance",
            ));
        }
        self.times.validate()?;
        if self.validity_from_capture
            && (self.provenance_kind != Provenance::Source
                || !matches!(&self.fact,Payload::Security(v) if v.validity.valid_to.is_none()))
        {
            return Err(DomainError::invalid(
                "validity_from_capture",
                "only an open-ended source security observation can anchor validity to capture",
            ));
        }
        self.fact.validate()
    }
}

pub fn required(value: &str, field: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(DomainError::invalid(field, "required nonempty value"));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct News {
    pub title: String,
    pub body: Option<String>,
    pub title_only: bool,
    pub body_version_id: String,
    pub backfilled: bool,
    pub url: Option<String>,
    pub url_missing_reason: Option<String>,
    pub original_published_at: TimeEvidence,
    pub event_time: TimeEvidence,
}
impl News {
    pub fn validate(&self) -> Result<()> {
        required(&self.title, "title")?;
        required(&self.body_version_id, "body_version_id")?;
        if self.title_only != self.body.is_none()
            || self.body.as_ref().is_some_and(|v| v.trim().is_empty())
        {
            return Err(DomainError::invalid(
                "body",
                "body required unless explicit title_only capability",
            ));
        }
        if self.url.is_none() {
            required(
                self.url_missing_reason.as_deref().unwrap_or(""),
                "url_missing_reason",
            )?;
        }
        self.original_published_at
            .validate("original_published_at")?;
        self.event_time.validate("event_time")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntervalKind {
    Daily,
    Minute,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PriceBasis {
    Raw,
    Adjusted { factor_version: String },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bar {
    pub security_id: String,
    pub exchange: String,
    pub session_date: NaiveDate,
    pub interval_kind: IntervalKind,
    pub interval_start: DateTime<Utc>,
    pub interval_end: DateTime<Utc>,
    pub price_basis: PriceBasis,
    pub open: Exact,
    pub high: Exact,
    pub low: Exact,
    pub close: Exact,
    pub volume: Exact,
    pub volume_unit: VolumeUnit,
    pub amount: Exact,
    pub amount_unit: MoneyUnit,
}
impl Bar {
    pub fn validate(&self) -> Result<()> {
        required(&self.security_id, "security_id")?;
        required(&self.exchange, "exchange")?;
        validate_timestamp(self.interval_start, "interval_start")?;
        validate_timestamp(self.interval_end, "interval_end")?;
        if self.interval_start >= self.interval_end {
            return Err(DomainError::new(
                "invalid_timestamp",
                "interval_end",
                "must be after interval_start",
            ));
        }
        for (v, name) in [
            (&self.open, "open"),
            (&self.high, "high"),
            (&self.low, "low"),
            (&self.close, "close"),
            (&self.volume, "volume"),
            (&self.amount, "amount"),
        ] {
            v.nonnegative(name)?;
        }
        if self.low > self.high
            || self.open < self.low
            || self.open > self.high
            || self.close < self.low
            || self.close > self.high
        {
            return Err(DomainError::invalid("ohlc", "prices outside low/high"));
        }
        if let PriceBasis::Adjusted { factor_version } = &self.price_basis {
            required(factor_version, "factor_version")?;
        }
        self.amount_unit.validate()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Validity {
    pub valid_from: DateTime<Utc>,
    pub valid_to: Option<DateTime<Utc>>,
}
impl Validity {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.valid_from, "valid_from")?;
        if let Some(end) = self.valid_to {
            validate_timestamp(end, "valid_to")?;
            if end <= self.valid_from {
                return Err(DomainError::invalid(
                    "valid_to",
                    "empty or reversed validity",
                ));
            }
        }
        Ok(())
    }
    pub fn contains(&self, at: DateTime<Utc>) -> bool {
        self.valid_from <= at && self.valid_to.is_none_or(|end| at < end)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Security {
    pub security_id: String,
    pub code: String,
    pub exchange: String,
    pub security_type: String,
    pub board: Option<String>,
    pub listed: Option<bool>,
    pub st: Option<bool>,
    pub suspended: Option<bool>,
    pub regime_reference: Option<String>,
    pub validity: Validity,
}
impl Security {
    pub fn validate(&self) -> Result<()> {
        for (v, n) in [
            (&self.security_id, "security_id"),
            (&self.code, "code"),
            (&self.exchange, "exchange"),
            (&self.security_type, "security_type"),
        ] {
            required(v, n)?;
        }
        self.validity.validate()
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Calendar {
    pub exchange: String,
    pub session_date: NaiveDate,
    pub timezone: String,
    pub is_open: bool,
    pub sessions: Vec<Session>,
}
impl Calendar {
    pub fn validate(&self) -> Result<()> {
        required(&self.exchange, "exchange")?;
        let zone = self
            .timezone
            .parse::<chrono_tz::Tz>()
            .map_err(|_| DomainError::invalid("timezone", "explicit IANA timezone required"))?;
        if self.is_open == self.sessions.is_empty() {
            return Err(DomainError::invalid(
                "sessions",
                "open calendar requires sessions; closed calendar forbids them",
            ));
        }
        let mut previous_end = None;
        for session in &self.sessions {
            validate_timestamp(session.start, "session.start")?;
            validate_timestamp(session.end, "session.end")?;
            if session.start >= session.end
                || previous_end.is_some_and(|end| session.start < end)
                || session.end.with_timezone(&zone).date_naive() != self.session_date
            {
                return Err(DomainError::invalid(
                    "sessions",
                    "ordered nonoverlapping sessions must end on the named local date",
                ));
            }
            previous_end = Some(session.end);
        }
        Ok(())
    }
    pub fn close(&self) -> Option<DateTime<Utc>> {
        self.sessions.last().map(|v| v.end)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    Business,
    NewsMention,
    Concept,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relation {
    pub security_id: String,
    pub target: String,
    pub relation_type: RelationKind,
    pub validity: Validity,
    pub evidence_revision_id: Option<Uuid>,
    pub source_evidence: String,
}
impl Relation {
    pub fn validate(&self) -> Result<()> {
        for (v, n) in [
            (&self.security_id, "security_id"),
            (&self.target, "target"),
            (&self.source_evidence, "source_evidence"),
        ] {
            required(v, n)?;
        }
        self.validity.validate()
    }
}
