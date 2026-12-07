//! Exact market observations and trading-day alignment. No date gap is filled.
use super::{
    error::{DomainError, Result},
    market_rules::{CalendarSnapshot, MarketRules, ReturnPolicy},
    policy::content_hash,
    source_read::exchange_for_code,
    value::Exact,
};
use chrono::NaiveDate;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketReference {
    pub input_unit_id: Uuid,
    pub member_ordinal: usize,
    pub source_content_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketObservation {
    pub security_id: String,
    pub date: NaiveDate,
    pub close: String,
    pub amount: String,
    pub adj_factor: Option<String>,
    pub reference: MarketReference,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketRejection {
    pub security_id: String,
    pub date: NaiveDate,
    pub error: DomainError,
    pub reference: MarketReference,
}
pub struct AlignedMarket {
    pub dates: Vec<NaiveDate>,
    pub securities: Vec<String>,
    pub points: Vec<Vec<Option<MarketObservation>>>,
    pub roster_counts: Vec<usize>,
    pub rejections: BTreeMap<(String, NaiveDate), DomainError>,
    pub complete_market_scope: bool,
}
pub fn align(
    calendar: &CalendarSnapshot,
    observations: Vec<MarketObservation>,
    rejections: Vec<MarketRejection>,
    complete_market_scope: bool,
) -> Result<AlignedMarket> {
    let dates = calendar.trading_days()?;
    if dates.is_empty() || dates.len() > 261 {
        return Err(DomainError::invalid(
            "calendar",
            "expected 1..261 trading dates",
        ));
    }
    let day_index = dates
        .iter()
        .enumerate()
        .map(|(i, d)| (*d, i))
        .collect::<BTreeMap<_, _>>();
    let mut seen = BTreeSet::new();
    let mut securities = BTreeSet::new();
    let mut roster_counts = vec![0; dates.len()];
    for (code, date) in observations
        .iter()
        .map(|o| (&o.security_id, o.date))
        .chain(rejections.iter().map(|r| (&r.security_id, r.date)))
    {
        exchange_for_code(code)?;
        let d = *day_index.get(&date).ok_or_else(|| {
            DomainError::invalid("calendar", "source row on unknown or closed date")
        })?;
        if !seen.insert((code.clone(), date)) {
            return Err(DomainError::invalid("input", "duplicate market key"));
        }
        securities.insert(code.clone());
        roster_counts[d] += 1;
    }
    if securities.len() > 10000 {
        return Err(DomainError::new(
            "capacity_exceeded",
            "market",
            "more than 10000 securities",
        ));
    }
    let securities = securities.into_iter().collect::<Vec<_>>();
    let codes = securities
        .iter()
        .enumerate()
        .map(|(i, c)| (c.clone(), i))
        .collect::<BTreeMap<_, _>>();
    let mut points = vec![vec![None; dates.len()]; securities.len()];
    for row in observations {
        Exact::parse(&row.close)?.nonnegative("close")?;
        Exact::parse(&row.amount)?.nonnegative("amount")?;
        let i = codes[&row.security_id];
        let d = day_index[&row.date];
        points[i][d] = Some(row);
    }
    Ok(AlignedMarket {
        dates,
        securities,
        points,
        roster_counts,
        rejections: rejections
            .into_iter()
            .map(|r| ((r.security_id, r.date), r.error))
            .collect(),
        complete_market_scope,
    })
}
fn decimal(s: &str) -> Result<Decimal> {
    Exact::parse(s)?;
    Decimal::from_str_exact(s).map_err(|_| DomainError::invalid("decimal", "invalid exact decimal"))
}
fn arithmetic() -> DomainError {
    DomainError::new(
        "numeric_overflow",
        "decimal",
        "exact arithmetic exceeds supported precision",
    )
}
pub fn factor_decimal(s: &str) -> Result<Decimal> {
    let (whole, fraction) = s.split_once('.').unwrap_or((s, ""));
    if whole.is_empty()
        || whole.len() > 1 && whole.starts_with('0')
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || s.contains('.') && fraction.is_empty()
        || fraction.len() > 28
        || format!("{whole}{fraction}").trim_start_matches('0').len() > 28
    {
        return Err(DomainError::new(
            "invalid_adjustment_factor",
            "adj_factor",
            "positive plain decimal with at most 28 digits required",
        ));
    }
    let value = Decimal::from_str_exact(s).map_err(|_| arithmetic())?;
    if value <= Decimal::ZERO {
        return Err(DomainError::new(
            "invalid_adjustment_factor",
            "adj_factor",
            "positive factor required",
        ));
    }
    Ok(value)
}
fn product(a: Decimal, b: Decimal) -> Result<Decimal> {
    let a = a.normalize();
    let b = b.normalize();
    // Avoid Decimal's automatic scale reduction when an intermediate product is too precise.
    let mantissa = a
        .mantissa()
        .checked_mul(b.mantissa())
        .ok_or_else(arithmetic)?;
    let scale = a.scale() + b.scale();
    if scale > 28 || mantissa.unsigned_abs() > ((1u128 << 96) - 1) {
        return Err(arithmetic());
    }
    Ok(Decimal::from_i128_with_scale(mantissa, scale))
}
pub fn rounded(v: Decimal) -> String {
    v.round_dp_with_strategy(12, RoundingStrategy::MidpointNearestEven)
        .normalize()
        .to_string()
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReturnPoint {
    pub status: String,
    pub adjusted_change: Option<String>,
    pub raw_close_change: Option<String>,
    pub previous_reference: Option<MarketReference>,
    pub current_reference: Option<MarketReference>,
}
pub(crate) fn price_return(
    previous: Option<&MarketObservation>,
    current: Option<&MarketObservation>,
    policy: &ReturnPolicy,
) -> ReturnPoint {
    let mut out = ReturnPoint {
        status: "missing_current".into(),
        adjusted_change: None,
        raw_close_change: None,
        previous_reference: previous.map(|r| r.reference.clone()),
        current_reference: current.map(|r| r.reference.clone()),
    };
    let Some(current) = current else {
        return out;
    };
    let Some(previous) = previous else {
        out.status = "missing_previous_trading_day".into();
        return out;
    };
    let result = (|| -> Result<String> {
        policy.validate()?;
        let c = decimal(&current.close)?;
        let p = decimal(&previous.close)?;
        if c <= Decimal::ZERO || p <= Decimal::ZERO {
            return Err(DomainError::new(
                "zero_price",
                "close",
                "positive prices required",
            ));
        }
        out.raw_close_change = Some(rounded(
            c.checked_div(p)
                .and_then(|r| r.checked_sub(Decimal::ONE))
                .ok_or_else(arithmetic)?,
        ));
        let missing = || {
            DomainError::new(
                "missing_adjustment_factor",
                "adj_factor",
                "per-day factor absent",
            )
        };
        let current_factor = factor_decimal(current.adj_factor.as_deref().ok_or_else(missing)?)?;
        let previous_factor = factor_decimal(previous.adj_factor.as_deref().ok_or_else(missing)?)?;
        let p = product(p, previous_factor)?;
        let c = product(c, current_factor)?;
        Ok(rounded(
            c.checked_div(p)
                .and_then(|r| r.checked_sub(Decimal::ONE))
                .ok_or_else(arithmetic)?,
        ))
    })();
    match result {
        Ok(value) => {
            out.status = "qualified".into();
            out.adjusted_change = Some(value);
        }
        Err(error) => out.status = error.code,
    }
    out
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActivityFeature {
    pub status: String,
    pub current_amount: Option<String>,
    pub historical_count: usize,
    pub median_amount: Option<String>,
    pub ratio: Option<String>,
    pub anomaly: bool,
    pub history_hash: String,
}
pub fn activity(
    points: &[Option<MarketObservation>],
    t: usize,
    rules: &MarketRules,
) -> Result<ActivityFeature> {
    rules.validate()?;
    if t >= points.len() {
        return Err(DomainError::invalid(
            "session",
            "scoring date outside aligned series",
        ));
    }
    let current = points.get(t).and_then(Option::as_ref);
    let history = &points[t.saturating_sub(rules.amount_lookback)..t.min(points.len())];
    let references = history
        .iter()
        .map(|p| p.as_ref().map(|r| (&r.reference, &r.amount, r.date)))
        .collect::<Vec<_>>();
    let mut out = ActivityFeature {
        status: "missing_current".into(),
        current_amount: current.map(|r| r.amount.clone()),
        historical_count: history.iter().flatten().count(),
        median_amount: None,
        ratio: None,
        anomaly: false,
        history_hash: content_hash(&references)?,
    };
    let Some(current) = current else {
        return Ok(out);
    };
    if history.len() != rules.amount_lookback || out.historical_count != rules.amount_lookback {
        out.status = "insufficient_history".into();
        return Ok(out);
    }
    let mut values = history
        .iter()
        .flatten()
        .map(|p| decimal(&p.amount))
        .collect::<Result<Vec<_>>>()?;
    values.sort();
    let m = values.len() / 2;
    let median = if values.len().is_multiple_of(2) {
        values[m - 1]
            .checked_add(values[m])
            .and_then(|v| v.checked_div(Decimal::TWO))
            .ok_or_else(arithmetic)?
    } else {
        values[m]
    };
    out.median_amount = Some(median.normalize().to_string());
    if median.is_zero() {
        out.status = "zero_baseline".into();
        return Ok(out);
    }
    let amount = decimal(&current.amount)?;
    out.ratio = Some(rounded(amount.checked_div(median).ok_or_else(arithmetic)?));
    if median < decimal(&rules.minimum_median_amount)? {
        out.status = "low_baseline".into();
        return Ok(out);
    }
    // Compare exact products, so display rounding cannot change membership.
    out.anomaly = amount >= product(median, decimal(&rules.amount_ratio_cutoff)?)?;
    out.status = if out.anomaly { "anomaly" } else { "normal" }.into();
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn policy() -> ReturnPolicy {
        ReturnPolicy {
            version: "synthetic-v1".into(),
            formula: "source_back_adjusted_close_change".into(),
            currency: "CNY".into(),
            factor_unit: "dimensionless_positive".into(),
            evidence: "synthetic controlled formula".into(),
            evidence_hash: "a".repeat(64),
            missing_rule: "reject_missing_or_nonconsecutive".into(),
            rounding: "checked_decimal_products_division_then_12dp_half_even".into(),
        }
    }
    fn row(close: &str, factor: &str, amount: &str) -> MarketObservation {
        MarketObservation {
            security_id: "000001.SZ".into(),
            date: "2026-11-16".parse().unwrap(),
            close: close.into(),
            adj_factor: Some(factor.into()),
            amount: amount.into(),
            reference: MarketReference {
                input_unit_id: Uuid::nil(),
                member_ordinal: 0,
                source_content_hash: "a".repeat(64),
            },
        }
    }
    #[test]
    fn exact_activity_excludes_current_preserves_zero_and_missing() {
        let rules = MarketRules::baseline();
        let mut points = vec![Some(row("1", "1", "1000000")); 21];
        points[20].as_mut().unwrap().amount = "2000000".into();
        let a = activity(&points, 20, &rules).unwrap();
        assert!(a.anomaly);
        assert_eq!(a.median_amount.as_deref(), Some("1000000"));
        points[20].as_mut().unwrap().amount = "0".into();
        assert_eq!(
            activity(&points, 20, &rules).unwrap().ratio.as_deref(),
            Some("0")
        );
        points[2] = None;
        assert_eq!(
            activity(&points, 20, &rules).unwrap().status,
            "insufficient_history"
        );
        let z = vec![Some(row("1", "1", "0")); 21];
        assert_eq!(activity(&z, 20, &rules).unwrap().status, "zero_baseline");
        let low = vec![Some(row("1", "1", "1")); 21];
        assert_eq!(activity(&low, 20, &rules).unwrap().status, "low_baseline");
    }
    #[test]
    fn factors_and_daily_gaps_are_explicit() {
        let p = row("10", "1", "1");
        let c = row("5", "2", "1");
        let r = price_return(Some(&p), Some(&c), &policy());
        assert_eq!(r.adjusted_change.as_deref(), Some("0"));
        assert_eq!(r.raw_close_change.as_deref(), Some("-0.5"));
        assert_eq!(c.close, "5");
        assert_eq!(
            price_return(None, Some(&c), &policy()).status,
            "missing_previous_trading_day"
        );
        for f in ["0", "-1", "NaN", "1e2", "0.12345678901234567890123456789"] {
            assert!(factor_decimal(f).is_err());
        }
        assert!(factor_decimal("0.1234567890123456789012345678").is_ok());
    }
    #[test]
    fn real_factor_changes_match_independent_80_digit_decimal_reference() {
        let fixtures: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../tests/fixtures/m1-factor-jumps.json"))
                .unwrap();
        assert_eq!(fixtures.len(), 19);
        for f in fixtures {
            let p = &f["previous"];
            let c = &f["current"];
            let p = row(
                p["close"].as_str().unwrap(),
                p["factor"].as_str().unwrap(),
                "1",
            );
            let c = row(
                c["close"].as_str().unwrap(),
                c["factor"].as_str().unwrap(),
                "1",
            );
            let r = price_return(Some(&p), Some(&c), &policy());
            assert_eq!(r.status, "qualified");
            assert_eq!(
                Decimal::from_str_exact(r.adjusted_change.as_ref().unwrap()).unwrap(),
                Decimal::from_str_exact(f["adjusted_close_change_12dp"].as_str().unwrap()).unwrap()
            );
        }
    }
}

/// Each pair occupies adjacent slots in the frozen exchange calendar.
pub fn return_series(
    input: &AlignedMarket,
    policy: &ReturnPolicy,
) -> Result<Vec<Vec<ReturnPoint>>> {
    policy.validate()?;
    Ok(input
        .points
        .iter()
        .map(|points| {
            (0..points.len())
                .map(|t| {
                    price_return(
                        t.checked_sub(1).and_then(|p| points[p].as_ref()),
                        points[t].as_ref(),
                        policy,
                    )
                })
                .collect()
        })
        .collect())
}
#[cfg(test)]
mod alignment_tests {
    use super::*;
    #[test]
    fn calendar_gap_cannot_become_one_day_return_and_rejected_rows_count_in_denominator() {
        let days = [
            ("2026-11-16", true),
            ("2026-11-17", true),
            ("2026-11-18", true),
        ]
        .into_iter()
        .map(|(d, v)| (d.parse().unwrap(), v))
        .collect();
        let calendar = CalendarSnapshot {
            version: "synthetic".into(),
            source: "synthetic".into(),
            observed_at: "2026-11-19T00:00:00Z".parse().unwrap(),
            from: "2026-11-16".parse().unwrap(),
            to: "2026-11-19".parse().unwrap(),
            source_content_hash: content_hash(&days).unwrap(),
            days,
        };
        let r = MarketReference {
            input_unit_id: Uuid::nil(),
            member_ordinal: 0,
            source_content_hash: "a".repeat(64),
        };
        let rows = ["2026-11-16", "2026-11-18"]
            .into_iter()
            .map(|d| MarketObservation {
                security_id: "000001.SZ".into(),
                date: d.parse().unwrap(),
                close: "10".into(),
                amount: "100".into(),
                adj_factor: Some("1".into()),
                reference: r.clone(),
            })
            .collect();
        let rejected = MarketRejection {
            security_id: "000002.SZ".into(),
            date: "2026-11-18".parse().unwrap(),
            error: DomainError::invalid("close", "missing"),
            reference: r,
        };
        let a = align(&calendar, rows, vec![rejected], true).unwrap();
        assert_eq!(a.securities.len(), 2);
        assert_eq!(a.roster_counts, vec![1, 0, 2]);
        let returns = return_series(&a, &ReturnPolicy::source_verified().unwrap()).unwrap();
        assert_eq!(returns[0][2].status, "missing_previous_trading_day");
        assert_eq!(returns[1][2].status, "missing_current");
    }
}
