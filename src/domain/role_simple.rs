use super::{
    error::Result,
    market_features::ResidualPoint,
    member_window::{MemberWindow, WindowStatus},
    role_evidence::*,
    role_inputs::{RoleInputs, RoleMemberInput},
    role_request::RoleRules,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;

pub(super) fn point(
    row: &RoleMemberInput,
    date: NaiveDate,
    freeze: NaiveDate,
) -> Option<&ResidualPoint> {
    let f = if date == freeze {
        row.freeze_feature.as_ref()
    } else {
        row.evaluation_feature.as_ref()
    }?;
    f.residuals
        .iter()
        .find(|p| p.date == date && p.fit.is_some() && p.residual.is_some() && p.z.is_some())
}
pub(super) fn complete_points<'a>(
    input: &RoleInputs,
    row: &'a RoleMemberInput,
    w: &MemberWindow,
) -> Option<Vec<&'a ResidualPoint>> {
    if w.status != WindowStatus::Ready
        || w.dates.len() != RoleRules::baseline().sessions
        || w.dates.last() != Some(&input.evaluation.session_date)
    {
        return None;
    }
    w.dates
        .iter()
        .map(|d| point(row, *d, input.freeze.session_date))
        .collect()
}
pub fn first_response(
    input: &RoleInputs,
    row: &RoleMemberInput,
    w: &MemberWindow,
) -> Result<RoleEvidence> {
    let dates = std::iter::once(input.freeze.session_date)
        .chain(w.dates.iter().copied())
        .collect::<Vec<_>>();
    let mut evidence = RoleEvidence::new(
        "first_response",
        input,
        input.freeze.session_date,
        *dates.last().expect("freeze"),
        RoleDetails::FirstResponse {
            first_observed_date: None,
            direction: None,
            z: None,
            missing_dates: vec![],
        },
    );
    let mut missing = Vec::new();
    let mut found = None;
    for date in dates {
        match point(row, date, input.freeze.session_date) {
            Some(p) => {
                evidence.sample_count += 1;
                let z = number(p.z.as_deref().expect("point"))?;
                if found.is_none() && z.abs() >= number(&RoleRules::baseline().anomaly_z)? {
                    found = Some((date, z, p.z.clone()));
                }
            }
            None => missing.push(date),
        }
    }
    if let Some((date, z, _)) = &found {
        if w.status == WindowStatus::Incomplete {
            evidence.reason("target_calendar_unavailable");
        } else if missing.iter().any(|d| d < date) {
            evidence.reason("earlier_observation_missing");
        } else {
            evidence.status = "candidate".into();
            evidence.value = Some(date.to_string());
        }
        evidence.details = RoleDetails::FirstResponse {
            first_observed_date: Some(*date),
            direction: Some(
                if *z < Decimal::ZERO {
                    "negative"
                } else {
                    "positive"
                }
                .into(),
            ),
            z: found.as_ref().and_then(|v| v.2.clone()),
            missing_dates: missing,
        };
    } else {
        if w.status == WindowStatus::Incomplete {
            evidence.reason("target_calendar_unavailable");
        } else if missing.is_empty() {
            evidence.status = "no_candidate".into();
            evidence.reason("no_significant_daily_response");
        } else {
            evidence.reason("daily_observation_missing");
        }
        evidence.details = RoleDetails::FirstResponse {
            first_observed_date: None,
            direction: None,
            z: None,
            missing_dates: missing,
        };
    }
    Ok(evidence)
}
pub fn elasticity(
    input: &RoleInputs,
    row: &RoleMemberInput,
    w: &MemberWindow,
) -> Result<RoleEvidence> {
    let mut evidence = RoleEvidence::new(
        "elasticity",
        input,
        w.dates.first().copied().unwrap_or(w.freeze_date),
        w.dates.last().copied().unwrap_or(w.freeze_date),
        RoleDetails::Elasticity {
            peak_date: None,
            peak_residual: None,
            peak_z: None,
            residual_sum: None,
        },
    );
    let Some(points) = complete_points(input, row, w) else {
        evidence.reason("complete_target_window_required");
        return Ok(evidence);
    };
    let mut values = Vec::new();
    let mut peak: Option<(&ResidualPoint, Decimal)> = None;
    for p in points {
        let value = number(p.residual.as_deref().expect("point"))?;
        values.push(value);
        if number(p.z.as_deref().expect("point"))? >= number(&RoleRules::baseline().anomaly_z)?
            && value > Decimal::ZERO
            && peak.as_ref().is_none_or(|(_, v)| value > *v)
        {
            peak = Some((p, value));
        }
    }
    evidence.sample_count = values.len();
    evidence.status = if peak.is_some() {
        "candidate"
    } else {
        "no_candidate"
    }
    .into();
    if peak.is_none() {
        evidence.reason("no_positive_residual_anomaly");
    }
    evidence.value = peak.as_ref().map(|(_, v)| store(*v));
    evidence.details = RoleDetails::Elasticity {
        peak_date: peak.as_ref().map(|(p, _)| p.date),
        peak_residual: evidence.value.clone(),
        peak_z: peak.and_then(|(p, _)| p.z.clone()),
        residual_sum: Some(store(sum(values)?)),
    };
    Ok(evidence)
}
pub fn liquidity(input: &RoleInputs, row: &RoleMemberInput) -> Result<RoleEvidence> {
    let calendar = input.evaluation_market.calendar.trading_days()?;
    let history = calendar
        .iter()
        .copied()
        .filter(|d| *d < input.evaluation.session_date)
        .rev()
        .take(RoleRules::baseline().sessions)
        .collect::<Vec<_>>();
    let activity = row.evaluation_feature.as_ref().map(|f| &f.activity);
    let mut evidence = RoleEvidence::new(
        "liquidity",
        input,
        history
            .last()
            .copied()
            .unwrap_or(input.evaluation.session_date),
        input.evaluation.session_date,
        RoleDetails::Liquidity {
            current_amount_cny: activity.and_then(|a| a.current_amount.clone()),
            median_amount_cny: activity.and_then(|a| a.median_amount.clone()),
            amount_ratio: activity.and_then(|a| a.ratio.clone()),
            history_count: activity.map_or(0, |a| a.historical_count),
            activity_status: activity.map_or("missing", |a| a.status.as_str()).into(),
            history_hash: activity.map(|a| a.history_hash.clone()),
        },
    );
    if row
        .evaluation_feature
        .as_ref()
        .is_none_or(|f| f.source_status != "accepted")
    {
        evidence.reason("current_source_unavailable");
        return Ok(evidence);
    }
    let a = activity.expect("accepted feature");
    evidence.sample_count = a.historical_count;
    if history.len() != RoleRules::baseline().sessions
        || a.historical_count != RoleRules::baseline().sessions
    {
        evidence.reason("amount_history_incomplete");
        return Ok(evidence);
    }
    let (Some(current), Some(median)) = (&a.current_amount, &a.median_amount) else {
        evidence.reason("amount_unavailable");
        return Ok(evidence);
    };
    let current = number(current)?;
    let median = number(median)?;
    if current < Decimal::ZERO || median < Decimal::ZERO {
        return Err(super::role_inputs::conflict("negative_amount"));
    }
    evidence.value = a.median_amount.clone();
    if current.is_zero() || median.is_zero() {
        evidence.status = "no_candidate".into();
        evidence.reason("zero_amount_or_baseline");
    } else if median < number(&input.evaluation_market.rules.minimum_median_amount)? {
        evidence.status = "no_candidate".into();
        evidence.reason("low_historical_liquidity");
    } else {
        evidence.status = "candidate".into();
    }
    Ok(evidence)
}
pub fn trend(input: &RoleInputs, row: &RoleMemberInput, w: &MemberWindow) -> Result<RoleEvidence> {
    let mut evidence = RoleEvidence::new(
        "trend",
        input,
        w.dates.first().copied().unwrap_or(w.freeze_date),
        w.dates.last().copied().unwrap_or(w.freeze_date),
        RoleDetails::Trend {
            residual_sum: None,
            positive_days: 0,
            longest_positive_run: 0,
        },
    );
    let Some(points) = complete_points(input, row, w) else {
        evidence.reason("complete_target_window_required");
        return Ok(evidence);
    };
    let mut values = Vec::new();
    let mut positive = 0;
    let mut consecutive = 0;
    let mut longest = 0;
    for p in points {
        let v = number(p.residual.as_deref().expect("point"))?;
        values.push(v);
        if v > Decimal::ZERO {
            positive += 1;
            consecutive += 1;
            longest = longest.max(consecutive);
        } else {
            consecutive = 0;
        }
    }
    evidence.sample_count = values.len();
    let total = sum(values)?;
    evidence.value = Some(store(total));
    evidence.status =
        if positive >= RoleRules::baseline().trend_positive_days && total > Decimal::ZERO {
            "candidate"
        } else {
            "no_candidate"
        }
        .into();
    if evidence.status == "no_candidate" {
        evidence.reason("positive_residual_persistence_not_met");
    }
    evidence.details = RoleDetails::Trend {
        residual_sum: evidence.value.clone(),
        positive_days: positive,
        longest_positive_run: longest,
    };
    Ok(evidence)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::role_inputs::tests::{fixture, refresh};
    #[test]
    fn trend_uses_twenty_sessions_exact_sum_and_registered_positive_day_boundary() {
        let (r, mut input) = fixture();
        for (i, p) in input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals
            .iter_mut()
            .enumerate()
        {
            p.residual = Some(if i < 12 { "0.01" } else { "-0.001" }.into());
        }
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        let result = trend(&input, &input.members[0], &w).unwrap();
        assert_eq!(result.status, "candidate");
        assert_eq!(result.value.as_deref(), Some("0.112"));
        assert!(matches!(
            result.details,
            RoleDetails::Trend {
                positive_days: 12,
                longest_positive_run: 12,
                ..
            }
        ));
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals[11]
            .residual = Some("0".into());
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        assert_eq!(
            trend(&input, &input.members[0], &w).unwrap().status,
            "no_candidate"
        );
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals[0]
            .residual = None;
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        assert_eq!(
            trend(&input, &input.members[0], &w).unwrap().status,
            "unknown"
        );
    }
    #[test]
    fn liquidity_keeps_large_amounts_exact_and_zero_separate_from_missing() {
        let (_, mut input) = fixture();
        let a = &mut input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .activity;
        a.current_amount = Some("9007199254740993.0001".into());
        a.median_amount = a.current_amount.clone();
        assert_eq!(
            liquidity(&input, &input.members[0])
                .unwrap()
                .value
                .as_deref(),
            Some("9007199254740993.0001")
        );
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .activity
            .median_amount = Some("0".into());
        assert_eq!(
            liquidity(&input, &input.members[0]).unwrap().status,
            "no_candidate"
        );
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .activity
            .median_amount = None;
        assert_eq!(
            liquidity(&input, &input.members[0]).unwrap().status,
            "unknown"
        );
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .activity
            .median_amount = Some("1".into());
        assert!(
            liquidity(&input, &input.members[0])
                .unwrap()
                .reasons
                .contains(&"low_historical_liquidity".into())
        );
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .activity
            .historical_count = 19;
        assert_eq!(
            liquidity(&input, &input.members[0]).unwrap().status,
            "unknown"
        );
    }
    #[test]
    fn elasticity_requires_positive_anomaly_and_complete_window() {
        let (r, mut input) = fixture();
        for p in &mut input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals
        {
            p.z = Some("-4".into());
            p.residual = Some("-0.1".into());
        }
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        assert_eq!(
            elasticity(&input, &input.members[0], &w).unwrap().status,
            "no_candidate"
        );
        let p = &mut input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals[5];
        p.z = Some("3".into());
        p.residual = Some("0.040000000001".into());
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        let out = elasticity(&input, &input.members[0], &w).unwrap();
        assert_eq!(out.value.as_deref(), Some("0.040000000001"));
        assert_eq!(out.status, "candidate");
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals[0]
            .residual = None;
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        assert_eq!(
            elasticity(&input, &input.members[0], &w).unwrap().status,
            "unknown"
        );
    }
    #[test]
    fn first_response_keeps_daily_direction_missing_earlier_and_no_event_distinct() {
        let (r, mut input) = fixture();
        let w = input.validate(&r).unwrap();
        assert_eq!(
            first_response(&input, &input.members[0], &w)
                .unwrap()
                .status,
            "no_candidate"
        );
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals[3]
            .z = Some("-3".into());
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        let event = first_response(&input, &input.members[0], &w).unwrap();
        assert_eq!(event.value, Some(w.dates[3].to_string()));
        assert!(
            matches!(event.details,RoleDetails::FirstResponse{direction:Some(ref d),..} if d=="negative")
        );
        input.members[0]
            .evaluation_feature
            .as_mut()
            .unwrap()
            .residuals[0]
            .z = None;
        refresh(&mut input);
        let w = input.validate(&r).unwrap();
        assert_eq!(
            first_response(&input, &input.members[0], &w)
                .unwrap()
                .status,
            "unknown"
        );
    }
}
