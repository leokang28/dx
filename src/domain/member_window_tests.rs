use super::*;
use crate::domain::{
    market_features::{FitSummary, ResidualPoint},
    market_rules::ReturnPolicy,
    member_pools::tests::{calendar, fixture, report},
    member_reference::tests::feature,
};
use chrono::Duration;
pub(crate) fn market(report: &CandidateReport) -> MarketRunRequest {
    let mut calendar = calendar();
    calendar.to = report.session_date.succ_opt().unwrap();
    calendar.days.retain(|d, _| *d < calendar.to);
    calendar.source_content_hash = content_hash(&calendar.days).unwrap();
    MarketRunRequest {
        intent_key: "synthetic".into(),
        input_manifest_id: report.input_manifest_id,
        session_date: report.session_date,
        as_of: report.as_of,
        mode: report.mode,
        rules: MarketRules::baseline(),
        return_policy: ReturnPolicy::source_verified().unwrap(),
        calendar,
        numeric_environment: env!("DX_NUMERIC_ENV").into(),
    }
}
pub(crate) fn residual(date: NaiveDate, value: f64) -> ResidualPoint {
    ResidualPoint {
        date,
        status: "normal".into(),
        residual: Some(n::store(value).unwrap()),
        z: Some("0".into()),
        fit: Some(FitSummary {
            training_from: date - Duration::days(90),
            training_to: date - Duration::days(1),
            observations: 60,
            intercept: "0".into(),
            market_slope: "1".into(),
            residual_center: "0".into(),
            residual_scale: "0.001".into(),
            training_hash: "a".repeat(64),
        }),
    }
}
fn features(eval: &MarketRunRequest) -> Vec<SecurityFeature> {
    let mut f = feature("000001.SZ", eval.session_date, "1000000", "0.01");
    let days = eval.calendar.trading_days().unwrap();
    f.residuals = days
        .iter()
        .rev()
        .take(20)
        .rev()
        .enumerate()
        .map(|(i, d)| residual(*d, (i as f64 - 10.) / 1000.))
        .collect();
    vec![f]
}
#[test]
fn validation_dates_exclude_discovery_weekends_and_unfinished_sessions() {
    let mut f = fixture();
    let freeze = market(&f.freeze);
    let mut eval = market(&f.evaluation);
    let codes = vec!["000001.SZ".into()];
    let out = align_window(
        &f.request,
        &f.freeze,
        &f.evaluation,
        &freeze,
        &eval,
        &features(&eval),
        &codes,
    )
    .unwrap();
    assert_eq!(out.status, WindowStatus::Ready);
    assert_eq!(out.dates.len(), 20);
    assert_eq!(out.dates[0], "2026-11-03".parse::<NaiveDate>().unwrap());
    assert_eq!(out.dates[19], f.evaluation.session_date);
    assert!(out.series["000001.SZ"].missing_dates.is_empty());
    eval.calendar
        .days
        .insert("2026-11-04".parse().unwrap(), false);
    eval.calendar.source_content_hash = content_hash(&eval.calendar.days).unwrap();
    let holiday = align_window(
        &f.request,
        &f.freeze,
        &f.evaluation,
        &freeze,
        &eval,
        &features(&eval),
        &codes,
    )
    .unwrap();
    assert_eq!(holiday.status, WindowStatus::WaitingWindow);
    assert_eq!(holiday.ended_sessions, 19);
    f.evaluation = report(3, "2026-11-27");
    f.request.evaluation_context.as_of = f.evaluation.as_of;
    eval = market(&f.evaluation);
    let waiting = align_window(
        &f.request,
        &f.freeze,
        &f.evaluation,
        &freeze,
        &eval,
        &features(&eval),
        &codes,
    )
    .unwrap();
    assert_eq!(waiting.status, WindowStatus::WaitingWindow);
    assert_eq!(waiting.dates.len(), 19);
}
#[test]
fn missing_target_dates_are_not_replaced_by_later_rolling_history() {
    let mut f = fixture();
    f.freeze = report(2, "2026-10-30");
    let freeze = market(&f.freeze);
    let eval = market(&f.evaluation);
    let codes = vec!["000001.SZ".into(), "000002.SZ".into()];
    let out = align_window(
        &f.request,
        &f.freeze,
        &f.evaluation,
        &freeze,
        &eval,
        &features(&eval),
        &codes,
    )
    .unwrap();
    assert_eq!(out.status, WindowStatus::Ready);
    assert_eq!(out.ended_sessions, 21);
    assert_eq!(out.dates[19], "2026-11-27".parse::<NaiveDate>().unwrap());
    assert_eq!(
        out.series["000001.SZ"].missing_dates,
        vec!["2026-11-02".parse::<NaiveDate>().unwrap()]
    );
    assert_eq!(out.series["000002.SZ"].missing_dates.len(), 20);
    let mut missing = eval.clone();
    missing.calendar.from = "2026-11-03".parse().unwrap();
    missing
        .calendar
        .days
        .retain(|d, _| *d >= missing.calendar.from);
    missing.calendar.source_content_hash = content_hash(&missing.calendar.days).unwrap();
    let out = align_window(
        &f.request,
        &f.freeze,
        &f.evaluation,
        &freeze,
        &missing,
        &features(&missing),
        &codes,
    )
    .unwrap();
    assert_eq!(out.status, WindowStatus::Incomplete);
}
#[test]
fn mixed_policies_numeric_environments_calendars_and_future_fits_are_rejected() {
    let f = fixture();
    let freeze = market(&f.freeze);
    let eval = market(&f.evaluation);
    let codes = vec!["000001.SZ".into()];
    for case in 0..4 {
        let mut changed = eval.clone();
        match case {
            0 => changed.return_policy.version = "other-policy".into(),
            1 => changed.rules.fit_days += 1,
            2 => changed.numeric_environment = "other".into(),
            _ => {
                changed.calendar.days.insert(f.freeze.session_date, false);
                changed.calendar.source_content_hash =
                    content_hash(&changed.calendar.days).unwrap();
            }
        }
        assert!(
            align_window(
                &f.request,
                &f.freeze,
                &f.evaluation,
                &freeze,
                &changed,
                &features(&eval),
                &codes
            )
            .is_err(),
            "case {case}"
        );
    }
    let mut invalid = features(&eval);
    let date = invalid[0].residuals[0].date;
    invalid[0].residuals[0].fit.as_mut().unwrap().training_to = date;
    assert!(
        align_window(
            &f.request,
            &f.freeze,
            &f.evaluation,
            &freeze,
            &eval,
            &invalid,
            &codes
        )
        .is_err()
    );
    let mut capacity_only = eval.clone();
    capacity_only.rules.graph_candidate_cap = 512;
    assert!(
        align_window(
            &f.request,
            &f.freeze,
            &f.evaluation,
            &freeze,
            &capacity_only,
            &features(&eval),
            &codes
        )
        .is_ok()
    );
}
