//! The target is the first registered sessions after discovery, never a later convenient window.
use super::{
    daily_report::CandidateReport,
    error::{DomainError, Result},
    market_features::SecurityFeature,
    market_numeric as n,
    market_result::MarketRunRequest,
    market_rules::MarketRules,
    member_reference::feature_index,
    member_request::MemberRunRequest,
    policy::content_hash,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowStatus {
    WaitingWindow,
    Ready,
    Incomplete,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberSeries {
    pub security_id: String,
    pub residuals: Vec<Option<String>>,
    pub missing_dates: Vec<NaiveDate>,
    pub source_feature_hash: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberWindow {
    pub status: WindowStatus,
    pub reasons: Vec<String>,
    pub freeze_date: NaiveDate,
    pub evaluation_date: NaiveDate,
    pub dates: Vec<NaiveDate>,
    pub ended_sessions: usize,
    pub residual_contract_hash: String,
    pub return_policy_hash: String,
    pub calendar_hash: String,
    pub series: BTreeMap<String, MemberSeries>,
}
fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "frozen market coordinates differ",
    )
}
pub(crate) fn residual_contract(r: &MarketRules) -> Result<String> {
    content_hash(&(
        r.fit_days,
        r.fit_min_obs,
        &r.factor_level,
        r.market_min_members,
        r.market_min_coverage_bps,
        &r.numeric_profile,
        &r.residual_scale_floor,
        &r.mad_multiplier,
        &r.residual_z_cutoff,
        &r.boundary_epsilon,
    ))
}
fn validate_market(report: &CandidateReport, market: &MarketRunRequest) -> Result<()> {
    market.validate()?;
    validate_market_recorded(report, market)
}
fn validate_market_recorded(report: &CandidateReport, market: &MarketRunRequest) -> Result<()> {
    market.validate_recorded()?;
    if report.input_manifest_id != market.input_manifest_id
        || report.session_date != market.session_date
        || report.as_of != market.as_of
        || report.mode != market.mode
    {
        return Err(conflict("market_request"));
    }
    Ok(())
}
pub fn align_window(
    request: &MemberRunRequest,
    freeze: &CandidateReport,
    evaluation: &CandidateReport,
    freeze_market: &MarketRunRequest,
    evaluation_market: &MarketRunRequest,
    features: &[SecurityFeature],
    codes: &[String],
) -> Result<MemberWindow> {
    request.validate()?;
    validate_market(freeze, freeze_market)?;
    validate_market(evaluation, evaluation_market)?;
    align_window_recorded(
        request,
        freeze,
        evaluation,
        freeze_market,
        evaluation_market,
        features,
        codes,
    )
}

pub(crate) fn align_window_recorded(
    request: &MemberRunRequest,
    freeze: &CandidateReport,
    evaluation: &CandidateReport,
    freeze_market: &MarketRunRequest,
    evaluation_market: &MarketRunRequest,
    features: &[SecurityFeature],
    codes: &[String],
) -> Result<MemberWindow> {
    request.validate_recorded()?;
    validate_market_recorded(freeze, freeze_market)?;
    validate_market_recorded(evaluation, evaluation_market)?;
    request.evaluation_context.validate_report(evaluation)?;
    let contract = residual_contract(&freeze_market.rules)?;
    if freeze.id != request.freeze_report_id
        || evaluation.id != request.evaluation_report_id
        || freeze.as_of > evaluation.as_of
        || freeze.session_date > evaluation.session_date
        || freeze_market.return_policy != evaluation_market.return_policy
        || contract != residual_contract(&evaluation_market.rules)?
        || freeze_market.numeric_environment != evaluation_market.numeric_environment
    {
        return Err(conflict("member_window"));
    }
    let code_set = codes.iter().cloned().collect::<BTreeSet<_>>();
    if code_set.len() != codes.len()
        || codes.len() > request.rules.max_candidates + usize::from(request.rules.reference_cap)
    {
        return Err(DomainError::invalid(
            "window_securities",
            "unique bounded frozen candidate and reference union required",
        ));
    }
    for (day, open) in &freeze_market.calendar.days {
        if evaluation_market
            .calendar
            .days
            .get(day)
            .is_some_and(|other| open != other)
        {
            return Err(conflict("calendar_history"));
        }
    }
    let calendar = &evaluation_market.calendar;
    let calendar_complete = calendar.from <= freeze.session_date;
    let ended = calendar
        .days
        .range((
            std::ops::Bound::Excluded(freeze.session_date),
            std::ops::Bound::Included(evaluation.session_date),
        ))
        .filter_map(|(d, open)| open.then_some(*d))
        .collect::<Vec<_>>();
    let n = usize::from(request.rules.validation_sessions);
    let dates = ended.iter().take(n).copied().collect::<Vec<_>>();
    let (status, reasons) = if !calendar_complete {
        (
            WindowStatus::Incomplete,
            vec!["target_calendar_unavailable".into()],
        )
    } else if dates.len() < n {
        (
            WindowStatus::WaitingWindow,
            vec!["future_sessions_not_finished".into()],
        )
    } else {
        (WindowStatus::Ready, vec![])
    };
    let index = feature_index(features, evaluation.session_date)?;
    let mut series = BTreeMap::new();
    for code in code_set {
        let f = index.get(code.as_str());
        let mut points = BTreeMap::new();
        if let Some(f) = f {
            if f.residuals.len() > 60 {
                return Err(DomainError::invalid(
                    "residuals",
                    "bounded M1 window required",
                ));
            }
            for p in &f.residuals {
                if p.date > evaluation.session_date || points.insert(p.date, p).is_some() {
                    return Err(conflict("residual_dates"));
                }
                if let Some(fit) = &p.fit
                    && (fit.training_to >= p.date || fit.training_from > fit.training_to)
                {
                    return Err(conflict("residual_training"));
                }
            }
        }
        let mut residuals = Vec::new();
        let mut missing_dates = Vec::new();
        for date in &dates {
            let value = points
                .get(date)
                .filter(|p| p.fit.is_some())
                .and_then(|p| p.residual.clone());
            if let Some(v) = &value {
                n::number(v)?;
            } else {
                missing_dates.push(*date);
            }
            residuals.push(value);
        }
        series.insert(
            code.clone(),
            MemberSeries {
                security_id: code,
                residuals,
                missing_dates,
                source_feature_hash: f.map(content_hash).transpose()?,
            },
        );
    }
    Ok(MemberWindow {
        status,
        reasons,
        freeze_date: freeze.session_date,
        evaluation_date: evaluation.session_date,
        dates,
        ended_sessions: ended.len(),
        residual_contract_hash: contract,
        return_policy_hash: content_hash(&freeze_market.return_policy)?,
        calendar_hash: content_hash(calendar)?,
        series,
    })
}

#[cfg(test)]
#[path = "member_window_tests.rs"]
pub(crate) mod tests;
