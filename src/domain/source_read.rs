//! Contracts for bounded direct-source reads; no I/O or implicit clock.
use super::{
    error::{DomainError, Result},
    record::NormalizedRecord,
    time::validate_timestamp,
};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DailySourceKey {
    pub time: NaiveDateTime,
    pub code: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DailyReadRequest {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub as_of: DateTime<Utc>,
    pub securities: Option<BTreeSet<String>>,
}

impl DailyReadRequest {
    pub fn validate(&self) -> Result<()> {
        if self.from >= self.to || (self.to - self.from).num_days() > 7 {
            return Err(DomainError::invalid(
                "window",
                "nonempty date window <=7 days required",
            ));
        }
        validate_timestamp(self.as_of, "as_of")?;
        let last_close = self
            .to
            .pred_opt()
            .and_then(|date| date.and_hms_opt(15, 0, 0))
            .and_then(|at| chrono_tz::Asia::Shanghai.from_local_datetime(&at).single())
            .ok_or_else(|| DomainError::invalid("window", "unsupported local date"))?;
        if last_close.with_timezone(&Utc) > self.as_of {
            return Err(DomainError::invalid("as_of", "daily window has not closed"));
        }
        if let Some(securities) = &self.securities {
            if securities.is_empty() || securities.len() > 10_000 {
                return Err(DomainError::invalid(
                    "securities",
                    "explicit scope requires 1..10000 codes",
                ));
            }
            for code in securities {
                exchange_for_code(code)?;
            }
        }
        Ok(())
    }
}

pub fn exchange_for_code(code: &str) -> Result<&'static str> {
    let (number, suffix) = code
        .split_once('.')
        .ok_or_else(|| DomainError::invalid("code", "expected six digits and exchange suffix"))?;
    if number.len() != 6 || !number.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DomainError::invalid(
            "code",
            "expected six digits and exchange suffix",
        ));
    }
    match suffix {
        "SH" => Ok("SSE"),
        "SZ" => Ok("SZSE"),
        "BJ" => Ok("BSE"),
        _ => Err(DomainError::invalid("code", "unsupported exchange suffix")),
    }
}

#[derive(Debug, Serialize)]
pub struct DailySourceRef {
    pub key: DailySourceKey,
    pub source_content_hash: String,
}

#[derive(Debug)]
pub struct AcceptedDaily {
    pub reference: DailySourceRef,
    pub record: NormalizedRecord,
}

#[derive(Debug, Serialize)]
pub struct RejectedDaily {
    pub reference: DailySourceRef,
    pub error: DomainError,
}

#[derive(Debug, Serialize)]
pub struct DailyReadSummary {
    pub source: String,
    pub projection_version: String,
    pub parser_version: String,
    pub scope: DailyReadRequest,
    pub started_at: DateTime<Utc>,
    pub first_read_at: DateTime<Utc>,
    pub scanned: usize,
    pub accepted: usize,
    pub rejected: usize,
    pub pages: usize,
    pub raw_bytes: usize,
    pub elapsed_ms: u128,
    pub content_hash: String,
    pub scan_complete: bool,
    pub data_quality: String,
    pub research_eligible: bool,
}

#[derive(Debug)]
pub struct DailyRead {
    pub summary: DailyReadSummary,
    pub accepted: Vec<AcceptedDaily>,
    pub rejected: Vec<RejectedDaily>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_scope_and_completed_microsecond_window() {
        let request = DailyReadRequest {
            from: "2026-11-16".parse().unwrap(),
            to: "2026-11-18".parse().unwrap(),
            as_of: "2026-11-17T07:00:00Z".parse().unwrap(),
            securities: None,
        };
        request.validate().unwrap();
        for (from, to) in [
            ("2026-11-18", "2026-11-16"),
            ("2026-11-16", "2026-11-16"),
            ("2026-11-09", "2026-11-18"),
        ] {
            let mut bad = request.clone();
            bad.from = from.parse().unwrap();
            bad.to = to.parse().unwrap();
            assert!(bad.validate().is_err());
        }
        for at in [
            "2026-11-17T06:59:59.999999Z",
            "2026-11-17T07:00:00.000000001Z",
        ] {
            let mut bad = request.clone();
            bad.as_of = at.parse().unwrap();
            assert!(bad.validate().is_err());
        }
        for codes in [
            vec![],
            vec!["000001"],
            vec!["123456.US"],
            vec!["１２３４５６.SH"],
            vec!["000001.SZ;DELETE"],
        ] {
            let mut bad = request.clone();
            bad.securities = Some(codes.into_iter().map(str::to_owned).collect());
            assert!(bad.validate().is_err());
        }
        let mut valid = request;
        valid.securities = Some(
            ["600000.SH", "000001.SZ", "920001.BJ"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        );
        valid.validate().unwrap();
    }
}
