//! Synthetic orchestration fixtures only: generated ids/calendar, never real source receipts.
use super::*;
use crate::domain::{
    episode_contract::EpisodeRules,
    history_request::HistorySourceRequest,
    history_rules::HistoryRules,
    outcome_input_tests::fixture as input_fixture,
    outcome_plan::{AnchorSelection, OutcomeCore, session_close},
    outcome_rules::OutcomeRules,
    replay::RetryPolicy,
    state_rules::StateRules,
};
use chrono::{Datelike, Duration};

struct Fixture {
    request: HistoryRunRequest,
    sources: Vec<OutcomeSourceRequest>,
    plan: OutcomePlan,
}

fn fixture(sessions: usize, delayed_anchor: bool) -> Fixture {
    let input = input_fixture();
    let mut calendar = input.plan.calendar.clone();
    calendar.to = input.plan.candidate.session_date + Duration::days((sessions * 2 + 3) as i64);
    calendar.days = (0..(calendar.to - calendar.from).num_days())
        .map(|offset| {
            let date = calendar.from + Duration::days(offset);
            (date, date.weekday().number_from_monday() <= 5)
        })
        .collect();
    calendar.source_content_hash = content_hash(&calendar.days).unwrap();
    let dates: Vec<_> = calendar
        .trading_days()
        .unwrap()
        .into_iter()
        .filter(|date| *date >= input.plan.candidate.session_date)
        .take(sessions)
        .collect();
    let mut closes = input.plan.available_closes;
    closes[0].complete_prices = !delayed_anchor;
    let plan = OutcomePlan::new(
        input.plan.candidate,
        calendar.clone(),
        closes,
        &OutcomeRules::baseline(),
    )
    .unwrap();
    let sources: Vec<_> = dates
        .iter()
        .enumerate()
        .map(|(index, date)| OutcomeSourceRequest {
            report_id: if index == 0 {
                plan.candidate.report_id
            } else {
                Uuid::from_u128(100 + index as u128)
            },
            as_of: session_close(*date).unwrap() + Duration::hours(1),
            episode_run_id: Some(if index == 0 {
                plan.candidate.episode_run_id
            } else {
                Uuid::from_u128(200 + index as u128)
            }),
            member_run_id: None,
            state_run_id: Some(Uuid::from_u128(300 + index as u128)),
        })
        .collect();
    let request = HistoryRunRequest {
        intent_key: "synthetic-outcome-history".into(),
        sources: sources
            .iter()
            .enumerate()
            .map(|(index, source)| HistorySourceRequest {
                evidence_run_id: Uuid::from_u128(400 + index as u128),
                as_of: source.as_of,
                member_run_ids: vec![],
            })
            .collect(),
        prior_member_run_ids: vec![],
        previous_episode_run_id: None,
        calendar,
        rules: HistoryRules::baseline(),
        episode_rules: EpisodeRules::baseline(),
        state_rules: StateRules::history_compatible(),
        outcome_rules: OutcomeRules::baseline(),
        retry: RetryPolicy {
            unit_timeout_seconds: 300,
            progress_timeout_seconds: 360,
            total_timeout_seconds: 86400,
            ..Default::default()
        },
    };
    request.validate().unwrap();
    Fixture {
        request,
        sources,
        plan,
    }
}

fn previous(fixture: &Fixture, day: usize) -> OutcomePrevious {
    OutcomePrevious {
        run_id: Uuid::from_u128(900 + day as u128),
        result_hash: content_hash(&("synthetic-sealed-outcome", day)).unwrap(),
        plan_hash: fixture.plan.content_hash.clone(),
        evaluation_as_of: fixture.request.sources[day].as_of,
        visible_from: fixture.request.sources[day].as_of,
        correction_floor: None,
    }
}

fn selection<'a>(
    fixture: &'a Fixture,
    day: usize,
    previous: Option<&'a OutcomePrevious>,
) -> HistoryOutcomeSelection<'a> {
    HistoryOutcomeSelection {
        parent_id: Uuid::from_u128(800),
        trigger_day: 0,
        day_index: day,
        episode_id: &fixture.plan.candidate.episode_id,
        source_prefix: &fixture.sources[..=day],
        core_member_run_id: fixture
            .plan
            .candidate
            .core
            .as_ref()
            .map(|core| core.member_run_id),
        predecessor: previous.map(|previous| HistoryOutcomePredecessor {
            plan: &fixture.plan,
            previous,
        }),
    }
}

#[test]
fn maturity_uses_actual_anchor_and_preserves_all_four_horizons() {
    let regular = fixture(15, false);
    assert_eq!(
        maturity_days(&regular.request, 0, &regular.plan).unwrap(),
        [0, 1, 3, 5, 10, 14]
    );
    let delayed = fixture(15, true);
    assert_eq!(delayed.plan.anchor.selection, AnchorSelection::FutureClose);
    assert_eq!(
        maturity_days(&delayed.request, 0, &delayed.plan).unwrap(),
        [0, 2, 4, 6, 11, 14]
    );
}

#[test]
fn coincident_final_day_is_unique_and_unknown_calendar_is_not_guessed() {
    let one = fixture(1, false);
    assert_eq!(maturity_days(&one.request, 0, &one.plan).unwrap(), [0]);
    let two = fixture(2, false);
    assert_eq!(maturity_days(&two.request, 0, &two.plan).unwrap(), [0, 1]);
    let mut short = fixture(2, true);
    let end = short
        .sources
        .last()
        .unwrap()
        .as_of
        .date_naive()
        .succ_opt()
        .unwrap();
    short.request.calendar.to = end;
    short.request.calendar.days.retain(|date, _| *date < end);
    short.request.calendar.source_content_hash =
        content_hash(&short.request.calendar.days).unwrap();
    short.plan = OutcomePlan::new(
        short.plan.candidate,
        short.request.calendar.clone(),
        short.plan.available_closes,
        &short.request.outcome_rules,
    )
    .unwrap();
    assert!(
        short
            .plan
            .windows
            .iter()
            .all(|window| window.end_date.is_none())
    );
    assert_eq!(
        maturity_days(&short.request, 0, &short.plan).unwrap(),
        [0, 1]
    );
}

#[test]
fn initial_reads_only_trigger_even_when_the_range_has_earlier_and_later_days() {
    let fixture = fixture(15, false);
    let mut selected = selection(&fixture, 3, None);
    selected.trigger_day = 3;
    let work = plan_outcome_version(&fixture.request, selected).unwrap();
    assert_eq!(work.request.sources.len(), 1);
    assert_eq!(
        work.request.sources[0].report_id,
        fixture.sources[3].report_id
    );
    assert_eq!(work.request.trigger_as_of, fixture.sources[3].as_of);
    assert_eq!(work.request.evaluation_as_of, fixture.sources[3].as_of);
    assert_eq!(
        work.request.sources[0].state_run_id,
        fixture.sources[3].state_run_id
    );
    assert!(work.previous.is_none() && work.plan_hash.is_none() && work.request.previous.is_none());
}

#[test]
fn delayed_anchor_accepts_twelve_sources_and_excludes_every_post_h10_date() {
    let fixture = fixture(15, true);
    let prior = previous(&fixture, 11);
    let work =
        plan_outcome_version(&fixture.request, selection(&fixture, 14, Some(&prior))).unwrap();
    assert_eq!(work.request.sources.len(), 12);
    assert_eq!(
        work.request.sources[0].report_id,
        fixture.sources[0].report_id
    );
    assert_eq!(
        work.request.sources.last().unwrap().report_id,
        fixture.sources[11].report_id
    );
    assert_eq!(work.request.evaluation_as_of, fixture.sources[14].as_of);
    assert_eq!(work.previous.as_ref(), Some(&prior));
    assert_eq!(
        work.plan_hash.as_deref(),
        Some(fixture.plan.content_hash.as_str())
    );
    assert_eq!(
        work.request.previous.unwrap().kind,
        OutcomeRevisionKind::Completion
    );
}

#[test]
fn completion_selects_full_intermediate_path_but_never_future_reports() {
    let fixture = fixture(15, false);
    let prior = previous(&fixture, 3);
    let work =
        plan_outcome_version(&fixture.request, selection(&fixture, 5, Some(&prior))).unwrap();
    assert_eq!(
        work.request
            .sources
            .iter()
            .map(|source| source.report_id)
            .collect::<Vec<_>>(),
        fixture.sources[..=5]
            .iter()
            .map(|source| source.report_id)
            .collect::<Vec<_>>()
    );
    assert!(
        work.request
            .sources
            .iter()
            .all(|source| source.as_of <= work.request.evaluation_as_of)
    );
}

#[test]
fn nonmaturity_initial_completion_and_skipped_predecessors_are_rejected() {
    let fixture = fixture(15, false);
    let initial = previous(&fixture, 0);
    assert_eq!(
        plan_outcome_version(&fixture.request, selection(&fixture, 1, None))
            .unwrap_err()
            .field,
        "history_outcome_initial"
    );
    for day in [0, 2] {
        assert_eq!(
            plan_outcome_version(&fixture.request, selection(&fixture, day, Some(&initial)))
                .unwrap_err()
                .field,
            "history_outcome_schedule"
        );
    }
    assert_eq!(
        plan_outcome_version(&fixture.request, selection(&fixture, 3, Some(&initial)))
            .unwrap_err()
            .field,
        "history_outcome_previous"
    );
}

#[test]
fn predecessor_must_bind_exact_plan_full_result_hash_and_uncorrected_visible_clock() {
    let fixture = fixture(15, false);
    for mutation in 0..5 {
        let mut prior = previous(&fixture, 1);
        match mutation {
            0 => prior.plan_hash = "f".repeat(64),
            1 => prior.result_hash = "invalid".into(),
            2 => prior.run_id = Uuid::nil(),
            3 => prior.visible_from += Duration::seconds(1),
            _ => prior.correction_floor = Some(prior.visible_from),
        }
        assert_eq!(
            plan_outcome_version(&fixture.request, selection(&fixture, 3, Some(&prior)))
                .unwrap_err()
                .field,
            "history_outcome_previous"
        );
    }
}

#[test]
fn future_core_is_rejected_and_a_missing_initial_core_cannot_be_backfilled() {
    let mut fixture = fixture(5, false);
    let future_core = Uuid::from_u128(1000);
    fixture.request.sources[1].member_run_ids.push(future_core);
    let mut selected = selection(&fixture, 0, None);
    selected.core_member_run_id = Some(future_core);
    assert_eq!(
        plan_outcome_version(&fixture.request, selected)
            .unwrap_err()
            .field,
        "history_outcome_core"
    );
    let prior_core = Uuid::from_u128(1001);
    fixture.request.prior_member_run_ids.push(prior_core);
    let mut initial = selection(&fixture, 0, None);
    initial.core_member_run_id = Some(prior_core);
    assert_eq!(
        plan_outcome_version(&fixture.request, initial)
            .unwrap()
            .request
            .core_member_run_id,
        Some(prior_core)
    );
    let prior = previous(&fixture, 0);
    let mut selected = selection(&fixture, 1, Some(&prior));
    selected.core_member_run_id = Some(prior_core);
    assert_eq!(
        plan_outcome_version(&fixture.request, selected)
            .unwrap_err()
            .field,
        "history_outcome_previous"
    );
}

#[test]
fn initial_core_from_selected_trigger_members_is_frozen_in_completion() {
    let mut fixture = fixture(5, false);
    let core = Uuid::from_u128(1000);
    fixture.request.sources[0].member_run_ids.push(core);
    fixture.sources[0].member_run_id = Some(core);
    let mut candidate = fixture.plan.candidate.clone();
    candidate.core = Some(OutcomeCore {
        member_run_id: core,
        source_hash: "a".repeat(64),
        as_of: candidate.trigger_at,
        securities: vec![candidate.securities[0].clone()],
    });
    fixture.plan = OutcomePlan::new(
        candidate,
        fixture.request.calendar.clone(),
        fixture.plan.available_closes,
        &fixture.request.outcome_rules,
    )
    .unwrap();
    let initial = plan_outcome_version(&fixture.request, selection(&fixture, 0, None)).unwrap();
    assert_eq!(initial.request.core_member_run_id, Some(core));
    let prior = previous(&fixture, 0);
    let completion =
        plan_outcome_version(&fixture.request, selection(&fixture, 1, Some(&prior))).unwrap();
    assert_eq!(completion.request.core_member_run_id, Some(core));
    let mut removed = selection(&fixture, 1, Some(&prior));
    removed.core_member_run_id = None;
    assert_eq!(
        plan_outcome_version(&fixture.request, removed)
            .unwrap_err()
            .field,
        "history_outcome_previous"
    );
}

#[test]
fn full_prefix_rejects_missing_future_duplicate_and_unregistered_coordinates() {
    let fixture = fixture(5, false);
    let prior = previous(&fixture, 1);
    for mutation in 0..10 {
        let mut sources = fixture.sources[..=3].to_vec();
        match mutation {
            0 => {
                sources.pop();
            }
            1 => sources.push(fixture.sources[4].clone()),
            2 => sources[1].report_id = sources[0].report_id,
            3 => sources[1].episode_run_id = sources[0].episode_run_id,
            4 => sources[1].episode_run_id = None,
            5 => sources[1].as_of += Duration::seconds(1),
            6 => sources[1].member_run_id = Some(Uuid::from_u128(1000)),
            7 => sources[1].state_run_id = Some(Uuid::nil()),
            8 => sources[1].report_id = Uuid::nil(),
            _ => sources[1].episode_run_id = Some(Uuid::nil()),
        }
        let mut selected = selection(&fixture, 3, Some(&prior));
        selected.source_prefix = &sources;
        assert!(
            plan_outcome_version(&fixture.request, selected).is_err(),
            "mutation {mutation}"
        );
    }
}

#[test]
fn frozen_plan_cannot_be_rebound_to_another_trigger_or_calendar() {
    let fixture = fixture(5, false);
    assert_eq!(
        maturity_days(&fixture.request, 1, &fixture.plan)
            .unwrap_err()
            .field,
        "history_outcome_plan"
    );
    let mut request = fixture.request.clone();
    request.calendar.observed_at += Duration::seconds(1);
    assert_eq!(
        maturity_days(&request, 0, &fixture.plan).unwrap_err().field,
        "history_outcome_plan"
    );
    let prior = previous(&fixture, 0);
    let mut selected = selection(&fixture, 1, Some(&prior));
    let other_episode = "b".repeat(64);
    selected.episode_id = &other_episode;
    assert_eq!(
        plan_outcome_version(&fixture.request, selected)
            .unwrap_err()
            .field,
        "history_outcome_previous"
    );
}

#[test]
fn later_source_changes_do_not_change_an_already_planned_child() {
    let fixture = fixture(15, false);
    let initial = plan_outcome_version(&fixture.request, selection(&fixture, 0, None)).unwrap();
    let mut request = fixture.request.clone();
    request.sources[10].evidence_run_id = Uuid::from_u128(1500);
    request.sources[10]
        .member_run_ids
        .push(Uuid::from_u128(1501));
    let same = plan_outcome_version(&request, selection(&fixture, 0, None)).unwrap();
    assert_eq!(same.request.intent_key, initial.request.intent_key);
    assert_eq!(
        content_hash(&same).unwrap(),
        content_hash(&initial).unwrap()
    );
    let prior = previous(&fixture, 1);
    let completed =
        plan_outcome_version(&fixture.request, selection(&fixture, 3, Some(&prior))).unwrap();
    let unchanged = plan_outcome_version(&request, selection(&fixture, 3, Some(&prior))).unwrap();
    assert_eq!(
        content_hash(&unchanged).unwrap(),
        content_hash(&completed).unwrap()
    );
    let mut different_parent = selection(&fixture, 0, None);
    different_parent.parent_id = Uuid::from_u128(801);
    assert_ne!(
        plan_outcome_version(&fixture.request, different_parent)
            .unwrap()
            .request
            .intent_key,
        initial.request.intent_key
    );
}

#[test]
fn empty_candidate_is_still_scheduled_without_success_or_mapping_filters() {
    let mut fixture = fixture(2, false);
    let mut candidate = fixture.plan.candidate;
    candidate.securities.clear();
    fixture.plan = OutcomePlan::new(
        candidate,
        fixture.request.calendar.clone(),
        fixture.plan.available_closes,
        &fixture.request.outcome_rules,
    )
    .unwrap();
    assert_eq!(fixture.plan.total_weight_units, 0);
    assert_eq!(
        maturity_days(&fixture.request, 0, &fixture.plan).unwrap(),
        [0, 1]
    );
    plan_outcome_version(&fixture.request, selection(&fixture, 0, None)).unwrap();
    let prior = previous(&fixture, 0);
    plan_outcome_version(&fixture.request, selection(&fixture, 1, Some(&prior))).unwrap();
}
