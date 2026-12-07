use super::*;
use crate::domain::{
    episode_contract::tests::{context, observation},
    episode_match::tests::inputs,
    episode_tracking::{EpisodeAbsence, track_episodes},
    history_request::HistorySourceRequest,
    history_rules::HistoryRules,
    market_rules::CalendarSnapshot,
    outcome_rules::OutcomeRules,
    replay::RetryPolicy,
    state_rules::StateRules,
};
use chrono::{Datelike, Duration, NaiveDate};

// Synthetic sealed identities and values on consecutive November/December exchange dates.
fn fixture(sessions: usize) -> (HistoryRunRequest, Vec<StateSourceRequest>) {
    let from: NaiveDate = "2026-11-12".parse().unwrap();
    let mut date = from;
    let mut days = BTreeMap::new();
    let mut sources = Vec::new();
    while sources.len() < sessions {
        let open = date.weekday().number_from_monday() <= 5;
        days.insert(date, open);
        if open {
            sources.push(HistorySourceRequest {
                evidence_run_id: Uuid::from_u128(100 + sources.len() as u128),
                as_of: date.and_hms_opt(8, 0, 0).unwrap().and_utc(),
                member_run_ids: vec![Uuid::from_u128(1000 + sources.len() as u128)],
            });
        }
        date += Duration::days(1);
    }
    let resolved = sources
        .iter()
        .enumerate()
        .map(|(i, source)| StateSourceRequest {
            episode_run_id: Uuid::from_u128(2000 + i as u128),
            as_of: source.as_of,
            member_run_id: source.member_run_ids.first().copied(),
        })
        .collect();
    let history = HistoryRunRequest {
        intent_key: "synthetic-history-state-plan".into(),
        sources,
        prior_member_run_ids: vec![Uuid::from_u128(9000)],
        previous_episode_run_id: None,
        calendar: CalendarSnapshot {
            version: "synthetic-history-plan-calendar-v1".into(),
            source: "synthetic declared exchange calendar".into(),
            observed_at: (from - Duration::days(1))
                .and_hms_opt(8, 0, 0)
                .unwrap()
                .and_utc(),
            from,
            to: date,
            source_content_hash: content_hash(&days).unwrap(),
            days,
        },
        rules: HistoryRules::baseline(),
        episode_rules: EpisodeRules::baseline(),
        state_rules: StateRules::history_compatible(),
        outcome_rules: OutcomeRules::baseline(),
        retry: RetryPolicy {
            unit_timeout_seconds: 300,
            progress_timeout_seconds: 360,
            total_timeout_seconds: 86400,
            ..RetryPolicy::default()
        },
    };
    history.validate().unwrap();
    (history, resolved)
}

fn coordinate(day_index: usize) -> HistoryStateCoordinate<'static> {
    HistoryStateCoordinate {
        parent_id: Uuid::from_u128(99),
        episode_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        day_index,
    }
}

fn completed(plan: &HistoryStatePlan) -> HistoryStateProgress {
    HistoryStateProgress {
        window: plan.window.clone(),
        day_index: plan.day_index,
        source_prefix_hash: plan.source_prefix_hash.clone(),
        last_sealed: Some(HistoryStateSnapshotRef {
            run_id: Uuid::from_u128(3000 + plan.day_index as u128),
            snapshot_as_of: plan.request.sources.last().unwrap().as_of,
            content_hash: content_hash(&("synthetic-sealed-state", plan)).unwrap(),
        }),
    }
}

fn rehash(step: &mut EpisodeStep) {
    step.content_hash = step.fingerprint().unwrap();
}

#[test]
fn complete_targets_retain_unmapped_absent_expired_and_unknown_episodes() {
    let mut input = inputs(
        vec![observation("expired", &[]), observation("unknown", &[])],
        vec![
            observation("unmapped", &[]),
            observation("mapped", &["000001.SZ"]),
        ],
    );
    input.context = context(16, 4);
    for previous in &mut input.previous {
        previous.missing_sessions = 3;
    }
    let mut step = track_episodes(&input, || false).unwrap();
    let expired_id = step.absences[0].episode_id.clone();
    // One origin has no complete coverage: retain it as unknown, not absent/retired.
    step.absences[1].missing_sessions = 3;
    step.absences[1].unknown_sessions = 1;
    step.absences[1].coverage = EpisodeCoverageStatus::Unavailable;
    step.absences[1].continuation_expired = false;
    rehash(&mut step);
    let targets = state_targets(&step, 2, &input.rules).unwrap();
    assert_eq!(targets.targets.len(), 4);
    assert!(
        targets
            .targets
            .windows(2)
            .all(|w| w[0].episode_id < w[1].episode_id)
    );
    assert_eq!(
        targets
            .targets
            .iter()
            .filter(|t| t.candidate == Some(true))
            .count(),
        2
    );
    assert_eq!(
        targets
            .targets
            .iter()
            .filter(|t| t.candidate.is_none())
            .count(),
        1
    );
    assert_eq!(
        targets.retirements,
        vec![HistoryRetirement {
            episode_id: expired_id.clone(),
            reason: HistoryRetirementReason::ContinuationExpired
        }]
    );
    assert!(
        targets
            .targets
            .iter()
            .find(|t| t.episode_id == expired_id)
            .unwrap()
            .retired
    );
    step.snapshots.reverse();
    step.components.reverse();
    step.absences.reverse();
    rehash(&mut step);
    assert_eq!(state_targets(&step, 2, &input.rules).unwrap(), targets);
    step.absences.push(step.absences[0].clone());
    rehash(&mut step);
    assert!(state_targets(&step, 2, &input.rules).is_err());
}

#[test]
fn structurally_replaced_parents_retire_without_fabricated_state_candidates() {
    let members = [
        "000001.SZ",
        "000002.SZ",
        "000003.SZ",
        "000004.SZ",
        "000005.SZ",
        "000006.SZ",
    ];
    let input = inputs(
        vec![observation("parent", &members)],
        vec![
            observation("left", &members[..3]),
            observation("right", &members[3..]),
        ],
    );
    let step = track_episodes(&input, || false).unwrap();
    let targets = state_targets(&step, 2, &input.rules).unwrap();
    let parent = &input.previous[0].snapshot.episode_id;
    assert_eq!(targets.targets.len(), 2);
    assert!(
        targets
            .targets
            .iter()
            .all(|t| &t.episode_id != parent && !t.retired)
    );
    assert_eq!(
        targets.retirements,
        vec![HistoryRetirement {
            episode_id: parent.clone(),
            reason: HistoryRetirementReason::StructurallyReplaced
        }]
    );
}

#[test]
fn observation_count_precedes_theme_grouping_and_corrupted_output_is_rejected() {
    let mut grouped = observation("two-source-observations", &[]);
    grouped
        .source_observation_ids
        .push(content_hash(&"second-synthetic-observation").unwrap());
    grouped.source_observation_ids.sort();
    let input = inputs(vec![], vec![grouped]);
    let step = track_episodes(&input, || false).unwrap();
    assert_eq!(
        state_targets(&step, 2, &input.rules).unwrap().targets.len(),
        1
    );
    assert!(state_targets(&step, 1, &input.rules).is_err());
    for kind in 0..5 {
        let mut broken = step.clone();
        match kind {
            0 => broken.content_hash = "f".repeat(64),
            1 => {
                broken.snapshots.push(broken.snapshots[0].clone());
                rehash(&mut broken);
            }
            2 => {
                broken.rule_hash = "f".repeat(64);
                rehash(&mut broken);
            }
            3 => {
                broken.components.clear();
                rehash(&mut broken);
            }
            _ => {
                broken.replaced_episode_ids.push("f".repeat(64));
                rehash(&mut broken);
            }
        }
        assert!(state_targets(&broken, 2, &input.rules).is_err(), "{kind}");
    }
    let empty = track_episodes(&inputs(vec![], vec![]), || false).unwrap();
    assert!(
        state_targets(&empty, 0, &input.rules)
            .unwrap()
            .targets
            .is_empty()
    );
}

#[test]
fn target_capacity_includes_the_full_prior_frontier_in_addition_to_current_observations() {
    let input = inputs(vec![], vec![observation("current-unmapped", &[])]);
    let mut step = track_episodes(&input, || false).unwrap();
    step.absences = (0..input.rules.max_previous)
        .map(|i| EpisodeAbsence {
            episode_id: content_hash(&("synthetic-prior-episode", i)).unwrap(),
            last_snapshot_id: content_hash(&("synthetic-prior-snapshot", i)).unwrap(),
            missing_sessions: 1,
            unknown_sessions: 0,
            coverage: EpisodeCoverageStatus::Complete,
            continuation_expired: false,
        })
        .collect();
    rehash(&mut step);
    let targets = state_targets(&step, 1, &input.rules).unwrap();
    assert_eq!(targets.targets.len(), input.rules.max_previous + 1);
    assert!(targets.targets.len() > input.rules.max_observations);
    step.absences.push(step.absences[0].clone());
    assert_eq!(
        state_targets(&step, 1, &input.rules).unwrap_err().code,
        "capacity_exceeded"
    );
}

#[test]
fn twenty_two_sessions_start_a_new_window_and_later_prefixes_keep_the_cross_window_parent() {
    let (history, sources) = fixture(23);
    let original_prior = history.prior_member_run_ids[0];
    let next_prior = history.sources[20].member_run_ids[0];
    let mut progress = None;
    let mut boundary = None;
    for day in 0..23 {
        let selection = if day == 0 {
            Some(original_prior)
        } else {
            Some(next_prior)
        };
        let plan = plan_state_prefix(
            &history,
            coordinate(day),
            &sources[..=day],
            progress.as_ref(),
            selection,
        )
        .unwrap();
        assert_eq!(plan.request.rules, StateRules::history_compatible());
        assert_eq!(plan.request.retry, history.retry);
        if day < 21 {
            assert_eq!(plan.window.window_index, 0);
            assert_eq!(plan.window.window_start_index, 0);
            assert_eq!(plan.request.sources.len(), day + 1);
            assert_eq!(plan.request.prior_member_run_id, Some(original_prior));
            assert!(plan.request.previous.is_none());
        } else {
            assert_eq!(plan.window.window_index, 1);
            assert_eq!(plan.window.window_start_index, 21);
            assert_eq!(plan.request.sources.len(), day - 20);
            assert_eq!(plan.request.prior_member_run_id, Some(next_prior));
            assert_eq!(plan.window.previous_snapshot, boundary);
            let previous = plan.request.previous.as_ref().unwrap();
            assert_eq!(previous.run_id, Uuid::from_u128(3020));
            assert_eq!(previous.snapshot_as_of, history.sources[20].as_of);
            assert!(previous.snapshot_as_of < plan.request.sources[0].as_of);
        }
        let encoded = serde_json::to_vec(&plan).unwrap();
        let restored: HistoryStatePlan = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(
            content_hash(&restored).unwrap(),
            content_hash(&plan).unwrap()
        );
        let done = completed(&plan);
        if day == 20 {
            boundary = done.last_sealed.clone();
        }
        progress = Some(done);
    }
}

#[test]
fn missing_initial_pool_stays_missing_and_new_or_imported_episodes_start_at_their_first_day() {
    let (history, sources) = fixture(5);
    let initial = plan_state_prefix(&history, coordinate(0), &sources[..1], None, None).unwrap();
    let done = completed(&initial);
    let next = plan_state_prefix(
        &history,
        coordinate(1),
        &sources[..2],
        Some(&done),
        Some(history.sources[0].member_run_ids[0]),
    )
    .unwrap();
    assert!(next.request.prior_member_run_id.is_none());
    assert_eq!(next.request.sources.len(), 2);
    assert!(next.request.previous.is_none());
    let new = plan_state_prefix(
        &history,
        coordinate(3),
        &sources[..4],
        None,
        Some(history.sources[2].member_run_ids[0]),
    )
    .unwrap();
    assert_eq!(new.window.first_day_index, 3);
    assert_eq!(new.window.window_start_index, 3);
    assert_eq!(new.request.sources.len(), 1);
    assert_eq!(new.request.sources[0].as_of, history.sources[3].as_of);
    assert!(new.request.previous.is_none());
    assert!(
        plan_state_prefix(
            &history,
            coordinate(3),
            &sources[..4],
            None,
            Some(history.sources[3].member_run_ids[0])
        )
        .is_err()
    );
    for prior in [
        history.sources[0].member_run_ids[0],
        history.sources[4].member_run_ids[0],
        Uuid::from_u128(99999),
        Uuid::nil(),
    ] {
        assert!(
            plan_state_prefix(&history, coordinate(0), &sources[..1], None, Some(prior)).is_err()
        );
    }
}

#[test]
fn future_changes_do_not_change_past_plans_but_future_sources_cannot_enter_the_prefix() {
    let (history, sources) = fixture(5);
    let original = plan_state_prefix(&history, coordinate(1), &sources[..2], None, None).unwrap();
    let mut changed = history.clone();
    changed.sources[4].evidence_run_id = Uuid::from_u128(5000);
    changed.sources[4].member_run_ids = vec![Uuid::from_u128(6000)];
    let replayed = plan_state_prefix(&changed, coordinate(1), &sources[..2], None, None).unwrap();
    assert_eq!(
        content_hash(&original).unwrap(),
        content_hash(&replayed).unwrap()
    );
    assert!(plan_state_prefix(&history, coordinate(1), &sources, None, None).is_err());
    let mut future = sources[..2].to_vec();
    future[1] = sources[4].clone();
    assert!(plan_state_prefix(&history, coordinate(1), &future, None, None).is_err());
    let mut other_parent = coordinate(1);
    other_parent.parent_id = Uuid::from_u128(98);
    let separate = plan_state_prefix(&history, other_parent, &sources[..2], None, None).unwrap();
    assert_ne!(original.request.intent_key, separate.request.intent_key);
}

#[test]
fn progression_requires_a_complete_unchanged_prefix_and_the_actual_previous_day_reference() {
    let (history, sources) = fixture(4);
    let initial = plan_state_prefix(&history, coordinate(0), &sources[..1], None, None).unwrap();
    let done = completed(&initial);
    for kind in 0..7 {
        let mut bad = done.clone();
        match kind {
            0 => bad.last_sealed = None,
            1 => bad.last_sealed.as_mut().unwrap().snapshot_as_of = sources[1].as_of,
            2 => bad.last_sealed.as_mut().unwrap().content_hash = "not-a-hash".into(),
            3 => bad.window.parent_id = Uuid::from_u128(98),
            4 => bad.window.episode_id = "b".repeat(64),
            5 => bad.window.previous_snapshot = bad.last_sealed.clone(),
            _ => bad.source_prefix_hash = "f".repeat(64),
        }
        assert!(
            plan_state_prefix(&history, coordinate(1), &sources[..2], Some(&bad), None).is_err(),
            "{kind}"
        );
    }
    assert!(plan_state_prefix(&history, coordinate(2), &sources[..3], Some(&done), None).is_err());
    assert!(plan_state_prefix(&history, coordinate(1), &[], Some(&done), None).is_err());
    let mut changed = sources[..2].to_vec();
    changed[0].episode_run_id = Uuid::from_u128(8000);
    assert_eq!(
        plan_state_prefix(&history, coordinate(1), &changed, Some(&done), None)
            .unwrap_err()
            .field,
        "history_state_frozen_sources"
    );
    changed[0] = sources[1].clone();
    assert!(plan_state_prefix(&history, coordinate(1), &changed, None, None).is_err());
    changed = sources[..2].to_vec();
    changed[1].episode_run_id = changed[0].episode_run_id;
    assert!(plan_state_prefix(&history, coordinate(1), &changed, None, None).is_err());
    changed = sources[..2].to_vec();
    changed[0].member_run_id = sources[1].member_run_id;
    assert!(plan_state_prefix(&history, coordinate(1), &changed, None, None).is_err());
}
