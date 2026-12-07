use crate::domain::{
    market_series::MarketReference,
    outcome_inputs::*,
    outcome_plan::{OutcomePlan, session_close, tests::fixture as plan_fixture},
    outcome_rules::OutcomeRules,
    policy::content_hash,
    time::{Mode, TimeEvidence, VersionTimes},
};
use chrono::{Duration, NaiveDate};
use uuid::Uuid;

fn evidence(date: NaiveDate, key: &str) -> OutcomeEvidence {
    let close = session_close(date).unwrap();
    OutcomeEvidence {
        source_hash: content_hash(&("synthetic-outcome-evidence", date, key)).unwrap(),
        times: VersionTimes {
            version_published_at: TimeEvidence::Unverified {
                at: close,
                reason: "synthetic stable daily close; exact publication unverified".into(),
            },
            version_first_seen_at: TimeEvidence::Missing {
                reason: "synthetic first-seen evidence unavailable".into(),
            },
            ingested_at: close + Duration::days(2),
        },
        correction_known_at: None,
    }
}

/// Synthetic three-security facts, including explicit no-action coverage.
/// Late actual reception remains intact; these are not real research observations.
pub(crate) fn fixture() -> OutcomeInputs {
    let rules = OutcomeRules::baseline();
    let (candidate, calendar, closes) = plan_fixture();
    let plan = OutcomePlan::new(candidate, calendar, closes, &rules).unwrap();
    fixture_with_plan(plan)
}

pub(crate) fn fixture_with_plan(plan: OutcomePlan) -> OutcomeInputs {
    let rules = OutcomeRules::baseline();
    let dates = plan
        .calendar
        .trading_days()
        .unwrap()
        .into_iter()
        .filter(|date| *date >= plan.anchor.session_date.unwrap())
        .take(rules.maximum_path_days)
        .collect::<Vec<_>>();
    let calendar_hash = content_hash(&plan.calendar).unwrap();
    let days = dates
        .iter()
        .enumerate()
        .map(|(index, date)| OutcomeDailyInput {
            session_date: *date,
            report: Some(OutcomeReportSource {
                report_id: if index == 0 {
                    plan.candidate.report_id
                } else {
                    Uuid::from_u128(100 + index as u128)
                },
                report_hash: if index == 0 {
                    plan.candidate.report_hash.clone()
                } else {
                    content_hash(&("synthetic-report", date)).unwrap()
                },
                input_manifest_id: if index == 0 {
                    plan.candidate.input_manifest_id
                } else {
                    Uuid::from_u128(200 + index as u128)
                },
                as_of: if index == 0 {
                    plan.candidate.trigger_at
                } else {
                    session_close(*date).unwrap() + Duration::hours(1)
                },
                analysis_policy_hash: plan.candidate.analysis_policy_hash.clone(),
                calendar_hash: calendar_hash.clone(),
            }),
            observations: plan
                .candidate
                .securities
                .iter()
                .enumerate()
                .map(|(ordinal, security)| {
                    let quote_evidence = evidence(*date, security);
                    OutcomeSecurityInput {
                        security_id: security.clone(),
                        quote: Some(OutcomeQuote {
                            raw_close: "100".into(),
                            adj_factor: Some("1".into()),
                            amount_cny: "100".into(),
                            reference: MarketReference {
                                input_unit_id: Uuid::from_u128(1000 + index as u128),
                                member_ordinal: ordinal,
                                source_content_hash: quote_evidence.source_hash.clone(),
                            },
                            evidence: quote_evidence,
                        }),
                        derived: Some(OutcomeDerived {
                            feature_hash: content_hash(&("synthetic-feature", date, security))
                                .unwrap(),
                            residual: Some("0.01".into()),
                            z: Some("3".into()),
                            amount_baseline_cny: Some("100".into()),
                        }),
                        actions: (index > 0).then(|| OutcomeActionCoverage {
                            from_date: dates[index - 1],
                            through_date: *date,
                            complete: true,
                            events: vec![],
                            evidence: evidence(*date, &format!("no-action:{security}")),
                        }),
                        special: None,
                    }
                })
                .collect(),
            benchmark: None,
        })
        .collect();
    OutcomeInputs {
        plan,
        evaluation_as_of: "2026-11-30T08:00:00Z".parse().unwrap(),
        days,
    }
}

fn rejects(input: &OutcomeInputs, field: &str) {
    assert_eq!(
        input.validate(&OutcomeRules::baseline()).unwrap_err().field,
        field
    );
}

fn quote(input: &mut OutcomeInputs) -> &mut OutcomeQuote {
    input.days[0].observations[0].quote.as_mut().unwrap()
}

fn actions(input: &mut OutcomeInputs) -> &mut OutcomeActionCoverage {
    input.days[1].observations[0].actions.as_mut().unwrap()
}

fn preannounced_evidence(date: NaiveDate, key: &str, known_date: NaiveDate) -> OutcomeEvidence {
    let mut value = evidence(date, key);
    let known = session_close(known_date).unwrap();
    value.times.version_published_at = TimeEvidence::Trusted {
        at: known,
        evidence: "synthetic prior-session announcement of future effect".into(),
    };
    value.times.ingested_at = known;
    value
}

#[test]
fn outcome_input_fixture_preserves_the_frozen_pool_and_all_eleven_closes() {
    let input = fixture();
    let rules = OutcomeRules::baseline();
    input.validate(&rules).unwrap();
    assert_eq!(input.days.len(), 11);
    assert_eq!(input.days[0].session_date.to_string(), "2026-11-13");
    assert_eq!(input.days[10].session_date.to_string(), "2026-11-27");
    assert_eq!(
        input.path_dates(&rules).unwrap(),
        input
            .days
            .iter()
            .map(|day| day.session_date)
            .collect::<Vec<_>>()
    );
    assert_eq!(input.plan.total_weight_units, 3);
    assert!(
        input
            .days
            .iter()
            .all(|day| day.observations.len() == 3 && day.benchmark.is_none())
    );
    let roundtrip: OutcomeInputs =
        serde_json::from_value(serde_json::to_value(&input).unwrap()).unwrap();
    assert_eq!(
        input.fingerprint(&rules).unwrap(),
        roundtrip.fingerprint(&rules).unwrap()
    );
}

#[test]
fn outcome_inputs_reject_new_members_duplicates_and_unordered_sets_without_shrinking_the_pool() {
    let original = fixture();
    let mut input = original.clone();
    input.days[1].observations[2].security_id = "TEST.Z".into();
    rejects(&input, "outcome_frozen_membership");
    input = original.clone();
    input.days[1].observations.swap(0, 1);
    rejects(&input, "outcome_security_order");
    input = original.clone();
    let duplicate = input.days[1].observations[0].clone();
    input.days[1].observations.insert(1, duplicate);
    rejects(&input, "outcome_security_order");
    input = original.clone();
    input.days.swap(0, 1);
    rejects(&input, "outcome_day_order");
    input = original.clone();
    let duplicate = input.days[0].clone();
    input.days.insert(1, duplicate);
    rejects(&input, "outcome_day_order");
    input = original;
    input.days[1].observations.pop();
    input.validate(&OutcomeRules::baseline()).unwrap();
    assert_eq!(input.plan.weights.len(), 3);
    assert_eq!(input.plan.total_weight_units, 3);
}

#[test]
fn outcome_quotes_bind_source_references_and_reports_bind_the_original_trigger_and_policy() {
    let original = fixture();
    for kind in 0..8 {
        let mut input = original.clone();
        let expected = match kind {
            0 => {
                quote(&mut input).reference.input_unit_id = Uuid::nil();
                "outcome_quote_reference"
            }
            1 => {
                quote(&mut input).reference.source_content_hash = "f".repeat(64);
                "outcome_quote_reference"
            }
            2 => {
                input.days[0].report = None;
                "outcome_quote_reference"
            }
            3 => {
                input.days[0].report.as_mut().unwrap().report_id = Uuid::from_u128(999);
                "outcome_trigger_report"
            }
            4 => {
                input.days[0].report.as_mut().unwrap().report_hash = "f".repeat(64);
                "outcome_trigger_report"
            }
            5 => {
                input.days[0].report.as_mut().unwrap().input_manifest_id = Uuid::from_u128(999);
                "outcome_trigger_report"
            }
            6 => {
                input.days[0].report.as_mut().unwrap().as_of += Duration::minutes(1);
                "outcome_trigger_report"
            }
            _ => {
                input.days[1].report.as_mut().unwrap().analysis_policy_hash = "f".repeat(64);
                "outcome_report_context"
            }
        };
        rejects(&input, expected);
    }
    let mut input = original.clone();
    input.days[1].report.as_mut().unwrap().as_of = input.evaluation_as_of + Duration::days(1);
    rejects(&input, "outcome_report_context");
    input = original;
    let quote = input.days[0].observations[0].quote.as_mut().unwrap();
    quote.reference.source_content_hash = "invalid".into();
    quote.evidence.source_hash = "invalid".into();
    rejects(&input, "outcome_evidence_hash");
}

#[test]
fn outcome_actions_require_adjacent_close_intervals_order_and_the_registered_event_bound() {
    let original = fixture();
    for change_from in [true, false] {
        let mut input = original.clone();
        let actions = input.days[1].observations[0].actions.as_mut().unwrap();
        if change_from {
            actions.from_date += Duration::days(1);
        } else {
            actions.through_date += Duration::days(1);
        }
        rejects(&input, "outcome_action_interval");
    }
    let mut input = original.clone();
    input.days[0].observations[0].actions = input.days[1].observations[0].actions.clone();
    rejects(&input, "outcome_action_interval");
    input = original;
    // Knowledge precedes the effective interval's endpoint; this is not a quote.
    actions(&mut input).evidence = preannounced_evidence(
        input.days[1].session_date,
        "announced-actions",
        input.days[0].session_date,
    );
    actions(&mut input).events = (0..64)
        .map(|sequence| OutcomeActionEvent {
            sequence,
            share_multiplier: "1".into(),
            cash_per_pre_action_share: "0".into(),
        })
        .collect();
    input.validate(&OutcomeRules::baseline()).unwrap();
    actions(&mut input).events.swap(0, 1);
    rejects(&input, "outcome_action_order");
    actions(&mut input).events.swap(0, 1);
    actions(&mut input).events.push(OutcomeActionEvent {
        sequence: 64,
        share_multiplier: "1".into(),
        cash_per_pre_action_share: "0".into(),
    });
    let error = input.validate(&OutcomeRules::baseline()).unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.field.as_str()),
        ("capacity_exceeded", "outcome_actions")
    );
}

#[test]
fn adjustment_factors_do_not_fill_missing_or_incomplete_action_coverage() {
    use crate::domain::{outcome_measure::OutcomeStatus, outcome_returns::calculate_returns};
    let complete = fixture();
    let rules = OutcomeRules::baseline();
    let mut absent = complete.clone();
    absent.days[1].observations[0].actions = None;
    let mut incomplete = complete.clone();
    actions(&mut incomplete).complete = false;
    for input in [&complete, &absent, &incomplete] {
        input.validate(&rules).unwrap();
    }
    assert_ne!(
        complete.fingerprint(&rules).unwrap(),
        absent.fingerprint(&rules).unwrap()
    );
    assert_ne!(
        complete.fingerprint(&rules).unwrap(),
        incomplete.fingerprint(&rules).unwrap()
    );
    let restored: OutcomeInputs =
        serde_json::from_value(serde_json::to_value(&absent).unwrap()).unwrap();
    assert_eq!(
        restored.days[1].observations[0]
            .quote
            .as_ref()
            .unwrap()
            .adj_factor
            .as_deref(),
        Some("1")
    );
    assert!(restored.days[1].observations[0].actions.is_none());
    assert!(
        complete.days[1].observations[0]
            .actions
            .as_ref()
            .unwrap()
            .events
            .is_empty()
    );
    assert_eq!(restored.plan.total_weight_units, 3);
    let observed = calculate_returns(&complete, &rules, &mut || Ok(())).unwrap();
    assert_eq!(
        observed.windows[0].total_return.endpoint_return.status,
        OutcomeStatus::Observed
    );
    for input in [&absent, &incomplete] {
        let result = calculate_returns(input, &rules, &mut || Ok(())).unwrap();
        let window = &result.windows[0];
        assert_eq!(
            window.total_return.endpoint_return.status,
            OutcomeStatus::Incomplete
        );
        assert_eq!(window.total_return.endpoint_return.value, None);
        assert_eq!(window.total_return.endpoint_return.denominator, 3);
        assert_eq!(
            window.analysis_price.endpoint_return.status,
            OutcomeStatus::Observed
        );
        assert_eq!(
            window.analysis_price.endpoint_return.value.as_deref(),
            Some("0")
        );
    }
}

#[test]
fn suspension_requires_historical_evidence_and_registered_marking_without_a_traded_quote() {
    let original = fixture();
    let mut suspended = original.clone();
    suspended.days[1].observations[0].quote = None;
    suspended.days[1].observations[0].special = Some(OutcomeSpecialValuation::SuspendedMarked {
        raw_mark: "100".into(),
        marked_from_date: original.days[0].session_date,
        historical_status_hash: "a".repeat(64),
        valuation_source_hash: "b".repeat(64),
        policy_version: "m3-outcome-suspension-mark-v1".into(),
        evidence: preannounced_evidence(
            original.days[1].session_date,
            "announced-suspension",
            original.days[0].session_date,
        ),
    });
    let known_at = session_close(original.days[0].session_date).unwrap();
    assert_eq!(
        suspended.days[1].observations[0]
            .special
            .as_ref()
            .unwrap()
            .evidence()
            .visible_at(Mode::Exploratory, known_at)
            .unwrap(),
        Some(known_at)
    );
    suspended.validate(&OutcomeRules::baseline()).unwrap();
    for kind in 0..5 {
        let mut input = suspended.clone();
        let Some(OutcomeSpecialValuation::SuspendedMarked {
            marked_from_date,
            historical_status_hash,
            valuation_source_hash,
            policy_version,
            ..
        }) = &mut input.days[1].observations[0].special
        else {
            unreachable!()
        };
        match kind {
            0 => historical_status_hash.clear(),
            1 => valuation_source_hash.clear(),
            2 => *policy_version = "unregistered".into(),
            3 => *marked_from_date = "2026-11-17".parse().unwrap(),
            _ => *marked_from_date = "2026-11-14".parse().unwrap(),
        }
        rejects(&input, "outcome_suspension_evidence");
    }
    let mut input = suspended.clone();
    input.days[1].observations[0].quote = original.days[1].observations[0].quote.clone();
    rejects(&input, "outcome_quote_reference");
    suspended.days[0].observations[0].quote = None;
    suspended.days[0].observations[0].special = suspended.days[1].observations[0].special.clone();
    rejects(&suspended, "outcome_special_anchor");
}

#[test]
fn explicit_zero_settlement_is_valid_and_distinct_from_unknown_recovery() {
    let mut settled = fixture();
    settled.days[1].observations[0].quote = None;
    settled.days[1].observations[0].special = Some(OutcomeSpecialValuation::CashSettled {
        cash_per_current_share: "0".into(),
        historical_status_hash: "a".repeat(64),
        settlement_source_hash: "b".repeat(64),
        evidence: evidence(settled.days[1].session_date, "settlement"),
    });
    let rules = OutcomeRules::baseline();
    settled.validate(&rules).unwrap();
    let mut unknown = settled.clone();
    unknown.days[1].observations[0].special = None;
    unknown.validate(&rules).unwrap();
    assert_ne!(
        settled.fingerprint(&rules).unwrap(),
        unknown.fingerprint(&rules).unwrap()
    );
    for kind in 0..3 {
        let mut input = settled.clone();
        let Some(OutcomeSpecialValuation::CashSettled {
            cash_per_current_share,
            historical_status_hash,
            settlement_source_hash,
            ..
        }) = &mut input.days[1].observations[0].special
        else {
            unreachable!()
        };
        match kind {
            0 => *cash_per_current_share = "-1".into(),
            1 => historical_status_hash.clear(),
            _ => settlement_source_hash.clear(),
        }
        rejects(
            &input,
            if kind == 0 {
                "outcome_nonnegative_value"
            } else {
                "outcome_settlement_evidence"
            },
        );
    }
}

#[test]
fn evidence_modes_keep_actual_receipt_and_corrections_cannot_borrow_earlier_visibility() {
    let input = fixture();
    let quote = input.days[0].observations[0].quote.as_ref().unwrap();
    let close = session_close(input.days[0].session_date).unwrap();
    let received = quote.evidence.times.ingested_at;
    assert!(received > input.plan.candidate.trigger_at);
    assert_eq!(
        quote.evidence.visible_at(Mode::Exploratory, close).unwrap(),
        Some(close)
    );
    assert_eq!(
        quote
            .evidence
            .visible_at(Mode::StrictLive, received - Duration::microseconds(1))
            .unwrap(),
        None
    );
    assert_eq!(
        quote
            .evidence
            .visible_at(Mode::StrictLive, received)
            .unwrap(),
        Some(received)
    );
    assert_eq!(
        quote
            .evidence
            .visible_at(Mode::HistoricalPublic, input.evaluation_as_of)
            .unwrap(),
        None
    );
    let mut correction = quote.evidence.clone();
    let known = input.evaluation_as_of + Duration::days(1);
    correction.correction_known_at = Some(known);
    assert_eq!(
        correction
            .visible_at(Mode::Exploratory, input.evaluation_as_of)
            .unwrap(),
        None
    );
    assert_eq!(
        correction.visible_at(Mode::Exploratory, known).unwrap(),
        Some(known)
    );
    assert_eq!(
        correction.visible_at(Mode::StrictLive, known).unwrap(),
        Some(known)
    );
    assert_eq!(correction.times.ingested_at, received);
    assert!(
        correction
            .available(Mode::Exploratory)
            .unwrap()
            .reasons
            .contains(&"correction_knowledge_boundary".into())
    );
    correction.times.version_published_at = TimeEvidence::Trusted {
        at: close,
        evidence: "synthetic trusted publication".into(),
    };
    assert_eq!(
        correction
            .visible_at(Mode::HistoricalPublic, known - Duration::microseconds(1))
            .unwrap(),
        None
    );
    assert_eq!(
        correction
            .visible_at(Mode::HistoricalPublic, known)
            .unwrap(),
        Some(known)
    );
}

#[test]
fn quote_precision_is_preserved_and_zero_negative_or_unrepresentable_prices_are_rejected() {
    let original = fixture();
    let mut input = original.clone();
    let exact = "100.1234567890123456789012345";
    quote(&mut input).raw_close = exact.into();
    quote(&mut input).amount_cny = "0".into();
    input.validate(&OutcomeRules::baseline()).unwrap();
    let restored: OutcomeInputs =
        serde_json::from_value(serde_json::to_value(&input).unwrap()).unwrap();
    assert_eq!(
        restored.days[0].observations[0]
            .quote
            .as_ref()
            .unwrap()
            .raw_close,
        exact
    );
    for bad in [
        "0".to_string(),
        "-1".into(),
        "1e2".into(),
        "01".into(),
        format!("0.{}", "1".repeat(29)),
        "123456789012345678901234567890".into(),
    ] {
        let mut input = original.clone();
        quote(&mut input).raw_close = bad;
        assert!(input.validate(&OutcomeRules::baseline()).is_err());
    }
    input = original.clone();
    quote(&mut input).adj_factor = Some("0".into());
    rejects(&input, "outcome_positive_price_or_factor");
    input = original.clone();
    quote(&mut input).amount_cny = "-1".into();
    rejects(&input, "outcome_nonnegative_value");
    input = original;
    let before = session_close(input.days[0].session_date).unwrap() - Duration::microseconds(1);
    quote(&mut input).evidence.times.version_published_at = TimeEvidence::Unverified {
        at: before,
        reason: "synthetic pre-close contradiction".into(),
    };
    rejects(&input, "outcome_evidence_before_close");
}

#[test]
fn outcome_source_scope_rejects_non_sessions_outside_windows_and_oversized_inputs() {
    let original = fixture();
    for outside in ["2026-11-28", "2026-11-30", "2026-12-01"] {
        let mut input = original.clone();
        input.days.last_mut().unwrap().session_date = outside.parse().unwrap();
        rejects(&input, "outcome_day_scope");
    }
    let mut input = original.clone();
    input.days[0].session_date = "2026-11-12".parse().unwrap();
    rejects(&input, "outcome_day_scope");
    input = original.clone();
    input.evaluation_as_of = input.plan.candidate.trigger_at - Duration::microseconds(1);
    rejects(&input, "outcome_evaluation_as_of");
    input = original;
    let duplicate = input.days[0].clone();
    input.days.extend([duplicate.clone(), duplicate]);
    let error = input.validate(&OutcomeRules::baseline()).unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.field.as_str()),
        ("capacity_exceeded", "outcome_observations")
    );
}
