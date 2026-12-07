use super::*;
use crate::domain::{
    episode_contract::tests::{context, observation},
    episode_match::tests::inputs,
};

fn prior(snapshot: &EpisodeSnapshot) -> EpisodePrior {
    EpisodePrior {
        snapshot: snapshot.clone(),
        missing_sessions: 0,
        unknown_sessions: 0,
    }
}

#[test]
fn compact_output_budget_includes_utf8_escaping_and_final_digest_width() {
    let input = inputs(vec![], vec![observation("new", &[])]);
    let step = track_episodes(&input, || false).unwrap();
    let bytes = serde_json::to_vec(&step).unwrap().len();
    assert_eq!(step.content_hash.len(), 64);
    check_output_bytes(&step, bytes).unwrap();
    let error = check_output_bytes(&step, bytes - 1).unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.field.as_str()),
        ("capacity_exceeded", "episode_output_bytes")
    );
    // UTF-8 and escaped quotes/newlines are byte counts, not character counts.
    let text = "证据\"\n";
    let bytes = serde_json::to_vec(&text).unwrap().len();
    check_output_bytes(&text, bytes).unwrap();
    assert_eq!(
        check_output_bytes(&text, bytes - 1).unwrap_err().code,
        "capacity_exceeded"
    );
}

#[test]
fn continuation_retains_identity_without_rewriting_the_original_members() {
    let old = observation("same", &["000001.SZ"]);
    let new = observation("same", &["000001.SZ", "000002.SZ"]);
    let input = inputs(vec![old], vec![new]);
    let original_hash = input.previous[0].snapshot.snapshot_id.clone();
    let result = track_episodes(&input, || false).unwrap();
    assert_eq!(result.snapshots[0].transition, EpisodeTransition::Continued);
    assert_eq!(
        result.snapshots[0].episode_id,
        input.previous[0].snapshot.episode_id
    );
    assert_ne!(result.snapshots[0].snapshot_id, original_hash);
    assert_eq!(input.previous[0].snapshot.observation.members.len(), 1);
    assert_eq!(result.snapshots[0].observation.members.len(), 2);
    assert!(result.replaced_episode_ids.is_empty());
}

#[test]
fn split_then_merge_creates_new_children_and_preserves_all_parents() {
    let all = [
        "000001.SZ",
        "000002.SZ",
        "000003.SZ",
        "000004.SZ",
        "000005.SZ",
        "000006.SZ",
    ];
    let input = inputs(
        vec![observation("parent", &all)],
        vec![
            observation("left", &all[..3]),
            observation("right", &all[3..]),
        ],
    );
    let first = track_episodes(&input, || false).unwrap();
    let parent_id = &input.previous[0].snapshot.episode_id;
    assert_eq!(first.snapshots.len(), 2);
    assert_eq!(first.replaced_episode_ids, std::slice::from_ref(parent_id));
    for child in &first.snapshots {
        assert_eq!(child.transition, EpisodeTransition::Split);
        assert_ne!(&child.episode_id, parent_id);
        assert_eq!(child.parents[0].episode_id, *parent_id);
    }
    let mut merge = inputs(vec![], vec![observation("merged", &all)]);
    merge.context = context(12, 2);
    merge.previous = first.snapshots.iter().map(prior).collect();
    let merged = track_episodes(&merge, || false).unwrap();
    assert_eq!(merged.snapshots.len(), 1);
    assert_eq!(merged.snapshots[0].transition, EpisodeTransition::Merged);
    assert_eq!(merged.snapshots[0].parents.len(), 2);
    assert_eq!(merged.replaced_episode_ids.len(), 2);
    assert!(
        first
            .snapshots
            .iter()
            .all(|p| p.episode_id != merged.snapshots[0].episode_id)
    );
}

#[test]
fn connected_many_to_many_uses_complete_lineage_and_is_order_independent() {
    let all = ["000001.SZ", "000002.SZ", "000003.SZ"];
    let mut input = inputs(
        vec![observation("old-a", &all), observation("old-b", &all)],
        vec![observation("new-a", &all), observation("new-b", &all)],
    );
    let first = track_episodes(&input, || false).unwrap();
    assert_eq!(first.components.len(), 1);
    assert_eq!(
        first.components[0].transition,
        EpisodeTransition::Restructured
    );
    assert_eq!(first.components[0].previous_episode_ids.len(), 2);
    assert_eq!(first.components[0].current_theme_ids.len(), 2);
    assert!(first.snapshots.iter().all(|s| s.parents.len() == 2));
    input.previous.reverse();
    input.observations.reverse();
    let reordered = track_episodes(&input, || false).unwrap();
    assert_eq!(first.input_hash, reordered.input_hash);
    assert_eq!(first.content_hash, reordered.content_hash);
}

#[test]
fn new_and_unmapped_observations_survive_without_forced_continuity() {
    let input = inputs(
        vec![],
        vec![
            observation("unmapped", &[]),
            observation("single", &["000001.SZ"]),
        ],
    );
    let result = track_episodes(&input, || false).unwrap();
    assert_eq!(result.snapshots.len(), 2);
    assert_eq!(result.components.len(), 2);
    assert!(
        result
            .snapshots
            .iter()
            .all(|s| s.transition == EpisodeTransition::Started && s.parents.is_empty())
    );
    let empty = track_episodes(&inputs(vec![], vec![]), || false).unwrap();
    assert!(empty.snapshots.is_empty());
    assert_eq!(empty.content_hash, empty.fingerprint().unwrap());
}

#[test]
fn complete_absence_expires_after_four_days_but_missing_coverage_does_not() {
    use crate::domain::episode_inputs::EpisodeCoverageStatus;
    let mut input = inputs(vec![observation("old", &[])], vec![]);
    input.context = context(16, 4);
    input.previous[0].missing_sessions = 3;
    let complete = track_episodes(&input, || false).unwrap();
    assert_eq!(complete.absences.len(), 1);
    assert_eq!(complete.absences[0].missing_sessions, 4);
    assert!(complete.absences[0].continuation_expired);
    assert!(complete.replaced_episode_ids.is_empty());
    for coverage in [
        EpisodeCoverageStatus::Partial,
        EpisodeCoverageStatus::Unavailable,
    ] {
        input.coverage.news = coverage;
        let missing = track_episodes(&input, || false).unwrap();
        assert_eq!(missing.absences[0].missing_sessions, 3);
        assert_eq!(missing.absences[0].unknown_sessions, 1);
        assert!(!missing.absences[0].continuation_expired);
        assert_eq!(missing.absences[0].coverage, coverage);
    }
}

#[test]
fn three_absent_days_continue_four_restart_and_unknown_days_do_not_expire() {
    let original = observation("returning", &["000001.SZ"]);
    let mut input = inputs(vec![original.clone()], vec![original]);
    input.context = context(16, 4);
    input.previous[0].missing_sessions = 3;
    let continued = track_episodes(&input, || false).unwrap();
    assert_eq!(
        continued.snapshots[0].transition,
        EpisodeTransition::Continued
    );
    assert_eq!(
        continued.snapshots[0].episode_id,
        input.previous[0].snapshot.episode_id
    );
    assert!(continued.absences.is_empty());
    input.context = context(17, 5);
    input.previous[0].missing_sessions = 0;
    input.previous[0].unknown_sessions = 4;
    let unknown = track_episodes(&input, || false).unwrap();
    assert_eq!(
        unknown.snapshots[0].transition,
        EpisodeTransition::Continued
    );
    input.previous[0].unknown_sessions = 0;
    input.previous[0].missing_sessions = 4;
    input.restart_candidates = std::mem::take(&mut input.previous);
    let restarted = track_episodes(&input, || false).unwrap();
    let old = &input.restart_candidates[0].snapshot;
    assert_eq!(
        restarted.snapshots[0].transition,
        EpisodeTransition::Restarted
    );
    assert_ne!(restarted.snapshots[0].episode_id, old.episode_id);
    assert_eq!(
        restarted.snapshots[0].parents[0].snapshot_id,
        old.snapshot_id
    );
    assert_eq!(
        restarted.components[0].previous_episode_ids,
        std::slice::from_ref(&old.episode_id)
    );
}

#[test]
fn history_state_rules_accept_episode_continuation_after_three_absent_sessions() {
    use crate::domain::{
        state_inputs::tests::fixture,
        state_rules::{StateRules, ThemeState},
        state_tracking::{StateStatus, track_states},
    };
    // Synthetic prices and evidence on consecutive, real exchange dates.
    let original = observation(
        "history-returning",
        &[
            "000001.SZ",
            "000002.SZ",
            "000003.SZ",
            "000004.SZ",
            "000005.SZ",
        ],
    );
    let mut episode = inputs(vec![original.clone()], vec![original.clone()]);
    episode.previous[0].snapshot = EpisodeSnapshot::new(
        context(12, 0),
        original,
        EpisodeTransition::Started,
        vec![],
        &episode.rules,
    )
    .unwrap();
    episode.context = context(18, 4);
    episode.previous[0].missing_sessions = 3;
    let returned = track_episodes(&episode, || false).unwrap();
    assert_eq!(
        returned.snapshots[0].transition,
        EpisodeTransition::Continued
    );
    assert_eq!(
        returned.snapshots[0].episode_id,
        episode.previous[0].snapshot.episode_id
    );
    let mut state = fixture();
    state.episode_id = returned.snapshots[0].episode_id.clone();
    state.days.truncate(5);
    for day in &mut state.days[1..4] {
        day.candidate = Some(false);
        day.discovery.clear();
        for row in &mut day.observations {
            row.z = Some("0".into());
        }
    }
    let v1_error = track_states(&state, &StateRules::baseline(), None).unwrap_err();
    assert_eq!(v1_error.code, "context_conflict");
    assert_eq!(v1_error.field, "inactive_requires_new_episode");
    let mut absent_prefix = state.clone();
    absent_prefix.days.truncate(4);
    let v1 = track_states(&absent_prefix, &StateRules::baseline(), None).unwrap();
    assert_eq!(v1.snapshots[3].state, ThemeState::Inactive);

    let rules = StateRules::history_compatible();
    let v2 = track_states(&state, &rules, None).unwrap();
    v2.validate_for(&state, &rules, None).unwrap();
    assert_eq!(v2.snapshots.len(), 5);
    assert!(v2.snapshots.iter().all(|snapshot| {
        snapshot.episode_id == state.episode_id && snapshot.state != ThemeState::Inactive
    }));
    let inactivity = v2.snapshots[3]
        .evidence
        .iter()
        .find(|evidence| evidence.state == ThemeState::Inactive)
        .unwrap();
    assert_eq!(inactivity.consecutive_sessions, 3);
    assert_eq!(inactivity.duration_required, 4);

    // If the candidate stays absent for a fourth session, both boundaries close.
    episode.observations.clear();
    let expired = track_episodes(&episode, || false).unwrap();
    assert!(expired.snapshots.is_empty());
    assert_eq!(expired.absences[0].episode_id, state.episode_id);
    assert_eq!(expired.absences[0].missing_sessions, 4);
    assert!(expired.absences[0].continuation_expired);
    let fourth_absence = &mut state.days[4];
    fourth_absence.candidate = Some(false);
    fourth_absence.discovery.clear();
    for row in &mut fourth_absence.observations {
        row.z = Some("0".into());
    }
    let inactive = track_states(&state, &rules, None).unwrap();
    inactive.validate_for(&state, &rules, None).unwrap();
    assert!(
        inactive.snapshots[..4]
            .iter()
            .all(|s| s.state != ThemeState::Inactive)
    );
    assert_eq!(inactive.snapshots[4].state, ThemeState::Inactive);
    assert_eq!(inactive.snapshots[4].state_status, StateStatus::Supported);
    assert_eq!(inactive.snapshots[4].changed_at, state.days[4].as_of);
}

#[test]
fn active_parent_wins_continuity_over_expired_matching_history() {
    let members = ["000001.SZ", "000002.SZ", "000003.SZ"];
    let mut input = inputs(
        vec![observation("old", &members)],
        vec![observation("today", &members)],
    );
    input.context = context(17, 5);
    input.previous[0].missing_sessions = 4;
    input.restart_candidates = std::mem::take(&mut input.previous);
    let active = EpisodeSnapshot::new(
        context(16, 4),
        observation("active", &members),
        EpisodeTransition::Started,
        vec![],
        &input.rules,
    )
    .unwrap();
    input.previous.push(prior(&active));
    let result = track_episodes(&input, || false).unwrap();
    assert_eq!(result.matching.edges.len(), 2);
    assert_eq!(result.snapshots[0].transition, EpisodeTransition::Continued);
    assert_eq!(result.snapshots[0].episode_id, active.episode_id);
    assert_eq!(result.snapshots[0].parents.len(), 1);
}
