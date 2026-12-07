//! Synthetic DTO integrity checks; complete targets and sealed children require SQL evidence.
use super::*;
use crate::domain::history_state_plan::{
    HistoryRetirement, HistoryRetirementReason, HistoryStateSnapshotRef, HistoryStateTarget,
};

fn parent() -> Uuid {
    Uuid::from_u128(1)
}

fn plan() -> HistoryDayPlan {
    HistoryDayPlan::new(
        1,
        Uuid::from_u128(2),
        "a".repeat(64),
        HistoryStateTargets {
            targets: vec![
                HistoryStateTarget {
                    episode_id: "a".repeat(64),
                    snapshot_id: "c".repeat(64),
                    candidate: Some(true),
                    retired: false,
                },
                HistoryStateTarget {
                    episode_id: "b".repeat(64),
                    snapshot_id: "d".repeat(64),
                    candidate: None,
                    retired: false,
                },
            ],
            retirements: vec![HistoryRetirement {
                episode_id: "e".repeat(64),
                reason: HistoryRetirementReason::StructurallyReplaced,
            }],
        },
    )
    .unwrap()
}

fn reference(
    kind: &str,
    child: u128,
    episode_id: Option<&str>,
    trigger_day: Option<usize>,
) -> HistoryChildReference {
    let episode_id = episode_id.map(str::to_owned);
    HistoryChildReference {
        work_key: content_hash(&(
            "history-work-key-v1",
            parent(),
            1usize,
            kind,
            &episode_id,
            trigger_day,
        ))
        .unwrap(),
        state_window: (kind == "theme_states").then(|| HistoryStateWindow {
            parent_id: parent(),
            episode_id: episode_id.clone().unwrap(),
            first_day_index: 0,
            window_index: 0,
            window_start_index: 0,
            window_start: "2026-11-12T08:00:00Z".parse().unwrap(),
            prior_member_run_id: None,
            previous_snapshot: None,
        }),
        episode_id,
        trigger_day,
        receipt: HistoryChildReceipt {
            child_id: Uuid::from_u128(child),
            result_hash: content_hash(&("synthetic-result", child)).unwrap(),
            snapshot_hash: (kind == "theme_states")
                .then(|| content_hash(&("synthetic-snapshot", child)).unwrap()),
            plan_hash: (kind == "theme_outcomes")
                .then(|| content_hash(&("synthetic-plan", child)).unwrap()),
        },
    }
}

fn result() -> HistoryDayResult {
    let mut result = HistoryDayResult {
        parent_id: parent(),
        day_index: 1,
        source_hash: "f".repeat(64),
        day_plan_hash: plan().content_hash,
        episode: reference("theme_episodes", 2, None, None),
        states: vec![
            reference("theme_states", 3, Some(&"a".repeat(64)), None),
            reference("theme_states", 4, Some(&"b".repeat(64)), None),
        ],
        outcomes: vec![
            reference("theme_outcomes", 5, Some(&"a".repeat(64)), Some(0)),
            reference("theme_outcomes", 6, Some(&"b".repeat(64)), Some(0)),
            reference("theme_outcomes", 7, Some(&"a".repeat(64)), Some(1)),
        ],
        limitations: vec!["synthetic_fixture_exploratory_only".into()],
        content_hash: "0".repeat(64),
    };
    result.content_hash = result.fingerprint().unwrap();
    result
}

fn field(error: super::super::error::AppError) -> String {
    match error {
        super::super::error::AppError::Domain(error) => error.field,
        other => panic!("expected contract error, got {other}"),
    }
}

#[test]
fn day_plan_hash_binds_payload_and_requires_ordered_unique_valid_targets() {
    let original = plan();
    original.validate().unwrap();
    let restored: HistoryDayPlan =
        serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored.fingerprint().unwrap(), original.content_hash);
    let mut stale = original.clone();
    stale.targets.targets[0].candidate = Some(false);
    assert_ne!(stale.fingerprint().unwrap(), original.content_hash);
    assert_eq!(
        field(stale.validate().unwrap_err()),
        "history_day_plan_hash"
    );
    stale.content_hash = "b".repeat(64);
    assert_eq!(stale.fingerprint().unwrap(), {
        stale.content_hash.clear();
        stale.fingerprint().unwrap()
    });
    let mut duplicate = original.clone();
    duplicate.targets.targets[1] = duplicate.targets.targets[0].clone();
    assert!(duplicate.fingerprint().is_err());
    let mut unsorted = original.clone();
    unsorted.targets.targets.reverse();
    assert!(unsorted.fingerprint().is_err());
    let mut duplicate_retirement = original.clone();
    duplicate_retirement
        .targets
        .retirements
        .push(original.targets.retirements[0].clone());
    assert!(duplicate_retirement.fingerprint().is_err());
    let mut missing_hash = original;
    missing_hash.targets.targets[0].snapshot_id.clear();
    assert_eq!(
        field(missing_hash.fingerprint().unwrap_err()),
        "history_day_plan_targets"
    );
}

#[test]
fn day_plan_coordinates_and_capacities_are_explicit_without_guessing_completeness() {
    let empty = HistoryStateTargets {
        targets: vec![],
        retirements: vec![],
    };
    // An empty sealed episode can have no targets; only its repository can establish that.
    HistoryDayPlan::new(0, Uuid::from_u128(2), "a".repeat(64), empty.clone())
        .unwrap()
        .validate()
        .unwrap();
    assert!(HistoryDayPlan::new(63, Uuid::from_u128(2), "a".repeat(64), empty.clone()).is_err());
    assert!(HistoryDayPlan::new(0, Uuid::nil(), "a".repeat(64), empty.clone()).is_err());
    assert!(HistoryDayPlan::new(0, Uuid::from_u128(2), String::new(), empty).is_err());
    let mut oversized = plan();
    let rules = EpisodeRules::baseline();
    oversized.targets.targets =
        vec![oversized.targets.targets[0].clone(); rules.max_observations + rules.max_previous + 1];
    assert_eq!(
        field(oversized.fingerprint().unwrap_err()),
        "history_day_plan_targets"
    );
}

#[test]
fn day_result_hash_covers_limitations_and_references_without_self_reference() {
    let original = result();
    original.validate().unwrap();
    let restored: HistoryDayResult =
        serde_json::from_value(serde_json::to_value(&original).unwrap()).unwrap();
    restored.validate().unwrap();
    assert_eq!(restored.fingerprint().unwrap(), original.content_hash);
    let mut changed = original.clone();
    changed.limitations.push("synthetic_missing_context".into());
    assert_eq!(
        field(changed.validate().unwrap_err()),
        "history_day_result_hash"
    );
    changed.content_hash = changed.fingerprint().unwrap();
    changed.validate().unwrap();
    assert_ne!(changed.content_hash, original.content_hash);
    changed.content_hash.clear();
    assert!(changed.validate().is_err());
    assert_eq!(changed.fingerprint().unwrap(), {
        changed.content_hash = "f".repeat(64);
        changed.fingerprint().unwrap()
    });
    let mut unknown = serde_json::to_value(original).unwrap();
    unknown["research_eligible"] = true.into();
    assert!(serde_json::from_value::<HistoryDayResult>(unknown).is_err());
}

#[test]
fn child_references_cannot_move_to_another_parent_day_or_kind() {
    let original = result();
    assert_eq!(
        field(
            original
                .episode
                .validate("theme_episodes", parent(), 0)
                .unwrap_err()
        ),
        "history_child_work_key"
    );
    assert!(
        original
            .episode
            .validate("theme_episodes", Uuid::from_u128(9), 1)
            .is_err()
    );
    assert!(
        original.states[0]
            .validate("theme_outcomes", parent(), 1)
            .is_err()
    );
    let mut mixed_day = original.clone();
    mixed_day.day_index = 0;
    assert!(mixed_day.fingerprint().is_err());
    let mut missing_source = original.clone();
    missing_source.source_hash.clear();
    assert_eq!(
        field(missing_source.fingerprint().unwrap_err()),
        "history_day_result"
    );
    let mut missing_plan = original.clone();
    missing_plan.day_plan_hash.clear();
    assert!(missing_plan.fingerprint().is_err());
    let mut missing_snapshot = original.clone();
    missing_snapshot.states[0].receipt.snapshot_hash = None;
    assert_eq!(
        field(missing_snapshot.fingerprint().unwrap_err()),
        "history_child_receipt"
    );
    let mut missing_outcome_plan = original.clone();
    missing_outcome_plan.outcomes[0].receipt.plan_hash = None;
    assert!(missing_outcome_plan.fingerprint().is_err());
    let mut extra_coordinate = original.episode;
    extra_coordinate.episode_id = Some("a".repeat(64));
    assert!(
        extra_coordinate
            .validate("theme_episodes", parent(), 1)
            .is_err()
    );
}

#[test]
fn state_windows_and_outcome_triggers_remain_causal_and_bound_to_the_reference() {
    let original = result();
    let mut wrong_parent = original.states[0].clone();
    wrong_parent.state_window.as_mut().unwrap().parent_id = Uuid::from_u128(8);
    assert_eq!(
        field(
            wrong_parent
                .validate("theme_states", parent(), 1)
                .unwrap_err()
        ),
        "history_child_window"
    );
    let mut wrong_episode = original.states[0].clone();
    wrong_episode.state_window.as_mut().unwrap().episode_id = "b".repeat(64);
    assert!(wrong_episode.validate("theme_states", parent(), 1).is_err());
    let mut future_window = original.states[0].clone();
    future_window
        .state_window
        .as_mut()
        .unwrap()
        .window_start_index = 2;
    assert!(future_window.validate("theme_states", parent(), 1).is_err());
    let mut wrong_previous = original.states[0].clone();
    wrong_previous
        .state_window
        .as_mut()
        .unwrap()
        .previous_snapshot = Some(HistoryStateSnapshotRef {
        run_id: Uuid::from_u128(8),
        snapshot_as_of: "2026-11-11T08:00:00Z".parse().unwrap(),
        content_hash: "a".repeat(64),
    });
    assert!(
        wrong_previous
            .validate("theme_states", parent(), 1)
            .is_err()
    );
    let future_trigger = reference("theme_outcomes", 8, Some(&"a".repeat(64)), Some(2));
    assert_eq!(
        field(
            future_trigger
                .validate("theme_outcomes", parent(), 1)
                .unwrap_err()
        ),
        "history_child_reference_kind"
    );
    let mut missing_window = original.states[0].clone();
    missing_window.state_window = None;
    assert!(
        missing_window
            .validate("theme_states", parent(), 1)
            .is_err()
    );
}

#[test]
fn references_preserve_semantic_order_reject_duplicates_and_bound_encoded_output() {
    let original = result();
    let mut duplicate_state = original.clone();
    duplicate_state.states[1] = duplicate_state.states[0].clone();
    assert_eq!(
        field(duplicate_state.fingerprint().unwrap_err()),
        "history_day_reference_order"
    );
    let mut wrong_state_order = original.clone();
    wrong_state_order.states.reverse();
    assert!(wrong_state_order.fingerprint().is_err());
    let mut wrong_outcome_order = original.clone();
    wrong_outcome_order.outcomes.swap(1, 2);
    assert!(wrong_outcome_order.fingerprint().is_err());
    let mut duplicate_outcome = original.clone();
    duplicate_outcome
        .outcomes
        .push(original.outcomes[2].clone());
    assert!(duplicate_outcome.fingerprint().is_err());
    let mut reused_key = original.clone();
    reused_key.outcomes[0].work_key = original.states[0].work_key.clone();
    assert_eq!(
        field(reused_key.fingerprint().unwrap_err()),
        "history_child_work_key"
    );
    let mut oversized = original;
    oversized.limitations = vec!["x".repeat(HistoryRules::baseline().maximum_day_output_bytes)];
    assert_eq!(
        field(oversized.fingerprint().unwrap_err()),
        "history_day_bytes"
    );
}
