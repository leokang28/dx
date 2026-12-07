//! Schema-boundary checks preserve field-specific errors before serde erases them.
use crate::domain::{
    error::{DomainError, Result},
    record::NormalizedRecord,
    time::validate_timestamp,
    value::Exact,
};
use serde_json::Value;

pub fn decode_record(raw: &Value) -> Result<NormalizedRecord> {
    if let Some(object) = raw.as_object() {
        const FIELDS: &[&str] = &[
            "schema_version",
            "validity_from_capture",
            "source",
            "logical_fact_id",
            "source_revision_key",
            "source_order",
            "source_order_evidence",
            "parser_version",
            "operation",
            "retraction_reason",
            "times",
            "raw_payload",
            "provenance_kind",
            "fact_kind",
            "payload",
        ];
        if object.keys().any(|key| !FIELDS.contains(&key.as_str())) {
            return Err(DomainError::invalid("record", "unknown envelope field"));
        }
    }
    if raw.get("fact_kind").and_then(Value::as_str) == Some("market_bar") {
        for field in [
            "open",
            "high",
            "low",
            "close",
            "volume",
            "amount",
            "amount_unit/multiplier",
        ] {
            let pointer = format!("/payload/{field}");
            if let Some(value) = raw.pointer(&pointer) {
                let text = value.as_str().ok_or_else(|| {
                    DomainError::new("invalid_decimal", &pointer, "decimal string required")
                })?;
                Exact::parse(text).map_err(|mut error| {
                    error.field = pointer;
                    error
                })?;
            }
        }
    }
    for pointer in [
        "/times/ingested_at",
        "/times/version_published_at/at",
        "/times/version_first_seen_at/at",
        "/payload/original_published_at/at",
        "/payload/event_time/at",
        "/payload/interval_start",
        "/payload/interval_end",
        "/payload/validity/valid_from",
        "/payload/validity/valid_to",
    ] {
        if let Some(value) = raw.pointer(pointer) {
            if value.is_null() && pointer.ends_with("valid_to") {
                continue;
            }
            timestamp(value, pointer)?;
        }
    }
    if let Some(sessions) = raw.pointer("/payload/sessions").and_then(Value::as_array) {
        for session in sessions {
            for field in ["start", "end"] {
                if let Some(value) = session.get(field) {
                    timestamp(value, &format!("/payload/sessions/{field}"))?;
                }
            }
        }
    }
    serde_json::from_value(raw.clone()).map_err(|_| {
        DomainError::invalid(
            "record",
            "invalid normalized schema; inspect quarantine evidence",
        )
    })
}
fn timestamp(value: &Value, field: &str) -> Result<()> {
    let invalid = || {
        DomainError::new(
            "invalid_timestamp",
            field,
            "RFC3339 timestamp with timezone required",
        )
    };
    let at = chrono::DateTime::parse_from_rfc3339(value.as_str().ok_or_else(invalid)?)
        .map_err(|_| invalid())?
        .with_timezone(&chrono::Utc);
    validate_timestamp(at, field)
}
