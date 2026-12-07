use super::{
    error::{DomainError, Result},
    role_inputs::RoleInputs,
    role_request::ROLE_VERSION,
};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

pub const ROLE_KINDS: [&str; 6] = [
    "first_response",
    "historical_lead",
    "elasticity",
    "liquidity",
    "trend",
    "resilience",
];
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LeadSample {
    pub date: NaiveDate,
    pub end: NaiveDate,
    pub sample_kind: String,
    pub own_z: String,
    pub peer_same_day: String,
    pub peer_next_day: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShockSample {
    pub date: NaiveDate,
    pub end: NaiveDate,
    pub own_shock: String,
    pub peer_shock: String,
    pub relative_shock: String,
    pub own_repair: String,
    pub peer_repair: String,
    pub relative_repair: String,
    pub repaired_peers: usize,
    pub peer_count: usize,
    pub supported: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RoleDetails {
    FirstResponse {
        first_observed_date: Option<NaiveDate>,
        direction: Option<String>,
        z: Option<String>,
        missing_dates: Vec<NaiveDate>,
    },
    HistoricalLead {
        reference_kind: String,
        peer_ids: Vec<String>,
        samples: Vec<LeadSample>,
        event_count: usize,
        control_count: usize,
        event_mean: Option<String>,
        control_mean: Option<String>,
    },
    Elasticity {
        peak_date: Option<NaiveDate>,
        peak_residual: Option<String>,
        peak_z: Option<String>,
        residual_sum: Option<String>,
    },
    Liquidity {
        current_amount_cny: Option<String>,
        median_amount_cny: Option<String>,
        amount_ratio: Option<String>,
        history_count: usize,
        activity_status: String,
        history_hash: Option<String>,
    },
    Trend {
        residual_sum: Option<String>,
        positive_days: usize,
        longest_positive_run: usize,
    },
    Resilience {
        peer_ids: Vec<String>,
        events: Vec<ShockSample>,
        pending_dates: Vec<NaiveDate>,
        mean_relative_shock: Option<String>,
        mean_relative_repair: Option<String>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RoleEvidence {
    pub kind: String,
    pub status: String,
    pub reasons: Vec<String>,
    pub window_start: DateTime<Utc>,
    pub window_end: DateTime<Utc>,
    pub available_at: DateTime<Utc>,
    pub sample_count: usize,
    pub rule_version: String,
    pub value: Option<String>,
    pub rank: Option<usize>,
    pub details: RoleDetails,
}
pub(super) fn close(date: NaiveDate) -> DateTime<Utc> {
    chrono_tz::Asia::Shanghai
        .from_local_datetime(&date.and_hms_opt(15, 0, 0).expect("close"))
        .single()
        .expect("Shanghai")
        .with_timezone(&Utc)
}
impl RoleEvidence {
    pub(super) fn new(
        kind: &str,
        input: &RoleInputs,
        start: NaiveDate,
        end: NaiveDate,
        details: RoleDetails,
    ) -> Self {
        Self {
            kind: kind.into(),
            status: "unknown".into(),
            reasons: vec![],
            window_start: close(start),
            window_end: close(end),
            available_at: input.evaluation.as_of,
            sample_count: 0,
            rule_version: ROLE_VERSION.into(),
            value: None,
            rank: None,
            details,
        }
    }
    pub(super) fn reason(&mut self, reason: &str) {
        self.reasons.push(reason.into());
    }
}
pub(super) fn number(s: &str) -> Result<Decimal> {
    let unsigned = s.strip_prefix('-').unwrap_or(s);
    let (whole, frac) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    if whole.is_empty()
        || (whole.len() > 1 && whole.starts_with('0'))
        || !whole.bytes().all(|c| c.is_ascii_digit())
        || !frac.bytes().all(|c| c.is_ascii_digit())
        || (unsigned.contains('.') && frac.is_empty())
        || frac.len() > 28
        || format!("{whole}{frac}").trim_start_matches('0').len() > 28
    {
        return Err(DomainError::invalid(
            "role_decimal",
            "bounded plain decimal required",
        ));
    }
    Decimal::from_str_exact(s).map_err(|_| arithmetic())
}
pub(super) fn arithmetic() -> DomainError {
    DomainError::new(
        "numeric_overflow",
        "roles",
        "exact role arithmetic exceeds supported capacity",
    )
}
pub(super) fn sum(values: impl IntoIterator<Item = Decimal>) -> Result<Decimal> {
    values.into_iter().try_fold(Decimal::ZERO, |a, b| {
        let result = a.checked_add(b).ok_or_else(arithmetic)?;
        // checked_add may reduce scale to fit the mantissa. Exact sums must reject that loss.
        if result.checked_sub(a) != Some(b) || result.checked_sub(b) != Some(a) {
            return Err(arithmetic());
        }
        Ok(result)
    })
}
pub(super) fn mean(values: &[Decimal]) -> Result<Decimal> {
    sum(values.iter().copied())?
        .checked_div(Decimal::from(values.len()))
        .ok_or_else(arithmetic)
}
pub(super) fn store(d: Decimal) -> String {
    super::market_series::rounded(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn role_decimal_sum_rejects_silent_scale_loss_and_means_use_half_even() {
        let a = number("9999999999999999999999999999").unwrap();
        let b = number("0.000000000001").unwrap();
        assert!(a.checked_add(b).is_some());
        assert_eq!(sum([a, b]).unwrap_err().code, "numeric_overflow");
        assert_eq!(
            store(mean(&[number("0.000000000001").unwrap(), Decimal::ZERO]).unwrap()),
            "0"
        );
        assert_eq!(
            store(mean(&[number("0.000000000003").unwrap(), Decimal::ZERO]).unwrap()),
            "0.000000000002"
        );
        for invalid in [
            "1e3",
            "NaN",
            "0.",
            "01.2",
            "+1",
            "0.12345678901234567890123456789",
        ] {
            assert!(number(invalid).is_err());
        }
    }
}
