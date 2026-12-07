//! Synthetic work envelopes; no assertion here substitutes for sealed-row verification.
use super::*;
use crate::domain::{
    daily_report::ReportReadContext,
    history_outcome_plan::{HistoryOutcomeSelection, plan_outcome_version},
    history_state_plan::{HistoryStateCoordinate, plan_state_prefix},
    outcome_request::{OutcomePreviousRequest, OutcomeSourceRequest},
    outcome_version::OutcomePrevious,
    state_request::StateSourceRequest,
    time::Mode,
};
use chrono::Duration;

fn parent() -> Uuid {
    Uuid::from_u128(10)
}

fn history() -> HistoryRunRequest {
    let mut request: HistoryRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key": "synthetic-durable-history",
        "sources": [
            {"evidence_run_id": Uuid::from_u128(101), "as_of": "2026-11-12T08:00:00Z"},
            {"evidence_run_id": Uuid::from_u128(102), "as_of": "2026-11-13T08:00:00Z"}
        ],
        "previous_episode_run_id": null,
        "calendar": {
            "version": "synthetic-work-calendar-v1",
            "source": "synthetic exchange calendar",
            "observed_at": "2026-11-11T08:00:00Z",
            "from": "2026-11-12",
            "to": "2026-11-14",
            "days": {"2026-11-12": true, "2026-11-13": true},
            "source_content_hash": "c".repeat(64)
        }
    }))
    .unwrap();
    request.calendar.source_content_hash = content_hash(&request.calendar.days).unwrap();
    request.validate().unwrap();
    request
}

fn episode(history: &HistoryRunRequest, day: usize) -> HistoryChildRequest {
    HistoryChildRequest::Episode {
        request: Box::new(EpisodeRunRequest {
            intent_key: format!("synthetic-episode-{day}"),
            evidence_run_id: history.sources[day].evidence_run_id,
            context: ReportReadContext {
                as_of: history.sources[day].as_of,
                mode: Mode::Exploratory,
                input_manifest_id: Uuid::from_u128(201 + day as u128),
            },
            previous_run_id: None,
            rules: history.episode_rules.clone(),
            retry: history.retry.clone(),
        }),
        relation_hashes: vec![],
    }
}

fn state(history: &HistoryRunRequest, day: usize) -> HistoryChildRequest {
    let sources: Vec<_> = history.sources[..=day]
        .iter()
        .enumerate()
        .map(|(index, source)| StateSourceRequest {
            episode_run_id: Uuid::from_u128(301 + index as u128),
            as_of: source.as_of,
            member_run_id: None,
        })
        .collect();
    let episode_id = "a".repeat(64);
    let plan = plan_state_prefix(
        history,
        HistoryStateCoordinate {
            parent_id: parent(),
            episode_id: &episode_id,
            day_index: day,
        },
        &sources,
        None,
        None,
    )
    .unwrap();
    HistoryChildRequest::State {
        plan: Box::new(plan),
        target: HistoryStateTarget {
            episode_id,
            snapshot_id: "b".repeat(64),
            candidate: None,
            retired: false,
        },
        origin: ThemeOrigin::NewsEvent {
            event_id: "c".repeat(64),
        },
    }
}

fn outcome(history: &HistoryRunRequest, day: usize) -> HistoryChildRequest {
    let sources: Vec<_> = history.sources[..=day]
        .iter()
        .enumerate()
        .map(|(index, source)| OutcomeSourceRequest {
            report_id: Uuid::from_u128(401 + index as u128),
            as_of: source.as_of,
            episode_run_id: Some(Uuid::from_u128(301 + index as u128)),
            member_run_id: None,
            state_run_id: None,
        })
        .collect();
    HistoryChildRequest::Outcome {
        plan: Box::new(
            plan_outcome_version(
                history,
                HistoryOutcomeSelection {
                    parent_id: parent(),
                    trigger_day: day,
                    day_index: day,
                    episode_id: &"a".repeat(64),
                    source_prefix: &sources,
                    core_member_run_id: None,
                    predecessor: None,
                },
            )
            .unwrap(),
        ),
    }
}

#[test]
fn same_business_slot_retains_key_when_body_retry_or_intent_changes() {
    let history = history();
    let original = HistoryWork::new(parent(), 0, episode(&history, 0)).unwrap();
    original.validate(&history, parent()).unwrap();
    let mut child = original.child.clone();
    let HistoryChildRequest::Episode {
        request,
        relation_hashes,
    } = &mut child
    else {
        unreachable!()
    };
    request.intent_key = "another-synthetic-intent".into();
    request.retry.max_attempts += 1;
    relation_hashes.push("d".repeat(64));
    let changed = HistoryWork::new(parent(), 0, child).unwrap();
    changed.validate(&history, parent()).unwrap();
    assert_eq!(original.work_key, changed.work_key);
    assert_ne!(original.content_hash, changed.content_hash);
    let mut stale = changed.clone();
    stale.content_hash = original.content_hash.clone();
    assert_eq!(
        stale.validate(&history, parent()).unwrap_err().field,
        "history_work_hash"
    );
    assert_ne!(
        original.work_key,
        HistoryWork::new(Uuid::from_u128(11), 0, original.child.clone())
            .unwrap()
            .work_key
    );
    assert_ne!(
        original.work_key,
        HistoryWork::new(parent(), 1, episode(&history, 1))
            .unwrap()
            .work_key
    );
    assert!(original.validate(&history, Uuid::from_u128(11)).is_err());
    assert_eq!(original.episode_id(), None);
    assert_eq!(original.trigger_day(), None);
}

#[test]
fn complete_relation_selection_and_day_binding_are_required() {
    let history = history();
    for hashes in [
        vec!["not-a-digest".into()],
        vec!["b".repeat(64), "a".repeat(64)],
        vec!["a".repeat(64), "a".repeat(64)],
    ] {
        let mut child = episode(&history, 0);
        let HistoryChildRequest::Episode {
            relation_hashes, ..
        } = &mut child
        else {
            unreachable!()
        };
        *relation_hashes = hashes;
        assert_eq!(
            child.validate(&history, parent(), 0).unwrap_err().field,
            "history_work_relations"
        );
    }
    let mut child = episode(&history, 0);
    let HistoryChildRequest::Episode { request, .. } = &mut child else {
        unreachable!()
    };
    request.evidence_run_id = history.sources[1].evidence_run_id;
    assert_eq!(
        child.validate(&history, parent(), 0).unwrap_err().field,
        "history_work_episode"
    );
    assert!(
        episode(&history, 0)
            .validate(&history, parent(), 1)
            .is_err()
    );
    assert!(
        episode(&history, 0)
            .validate(&history, parent(), 2)
            .is_err()
    );
}

#[test]
fn state_work_binds_window_target_origin_and_frozen_prefix() {
    let history = history();
    let child = state(&history, 1);
    let work = HistoryWork::new(parent(), 1, child.clone()).unwrap();
    work.validate(&history, parent()).unwrap();
    assert_eq!(work.episode_id(), Some("a".repeat(64).as_str()));
    assert_eq!(work.child.kind(), "theme_states");
    assert_eq!(work.trigger_day(), None);
    let mut other_target = child.clone();
    let HistoryChildRequest::State { target, .. } = &mut other_target else {
        unreachable!()
    };
    target.episode_id = "d".repeat(64);
    assert!(other_target.validate(&history, parent(), 1).is_err());
    let mut bad_window = child.clone();
    let HistoryChildRequest::State { plan, .. } = &mut bad_window else {
        unreachable!()
    };
    plan.window.parent_id = Uuid::from_u128(11);
    assert!(bad_window.validate(&history, parent(), 1).is_err());
    let mut bad_origin = child.clone();
    let HistoryChildRequest::State { origin, .. } = &mut bad_origin else {
        unreachable!()
    };
    *origin = ThemeOrigin::NewsEvent {
        event_id: "invalid".into(),
    };
    assert_eq!(
        bad_origin
            .validate(&history, parent(), 1)
            .unwrap_err()
            .field,
        "theme_origin"
    );
    let mut wrong_time = child;
    let HistoryChildRequest::State { plan, .. } = &mut wrong_time else {
        unreachable!()
    };
    plan.request.sources[0].as_of += Duration::minutes(1);
    plan.source_prefix_hash = content_hash(&plan.request.sources).unwrap();
    assert_eq!(
        wrong_time
            .validate(&history, parent(), 1)
            .unwrap_err()
            .field,
        "history_work_state_sources"
    );
}

#[test]
fn outcome_work_retains_trigger_coordinate_and_rejects_later_or_corrected_clocks() {
    let history = history();
    let initial = outcome(&history, 0);
    let initial_work = HistoryWork::new(parent(), 0, initial.clone()).unwrap();
    initial_work.validate(&history, parent()).unwrap();
    assert_eq!(initial_work.trigger_day(), Some(0));
    assert_eq!(initial_work.child.kind(), "theme_outcomes");
    let mut completion = initial;
    let HistoryChildRequest::Outcome { plan } = &mut completion else {
        unreachable!()
    };
    plan.day_index = 1;
    plan.request.evaluation_as_of = history.sources[1].as_of;
    plan.plan_hash = Some("d".repeat(64));
    plan.previous = Some(OutcomePrevious {
        run_id: Uuid::from_u128(501),
        result_hash: "e".repeat(64),
        plan_hash: "d".repeat(64),
        evaluation_as_of: history.sources[0].as_of,
        visible_from: history.sources[0].as_of,
        correction_floor: None,
    });
    plan.request.previous = Some(OutcomePreviousRequest {
        run_id: Uuid::from_u128(501),
        kind: OutcomeRevisionKind::Completion,
    });
    let work = HistoryWork::new(parent(), 1, completion.clone()).unwrap();
    work.validate(&history, parent()).unwrap();
    let other_trigger = HistoryWork::new(parent(), 1, outcome(&history, 1)).unwrap();
    other_trigger.validate(&history, parent()).unwrap();
    assert_ne!(work.work_key, other_trigger.work_key);
    let mut later = completion.clone();
    let HistoryChildRequest::Outcome { plan } = &mut later else {
        unreachable!()
    };
    plan.request.evaluation_as_of += Duration::hours(1);
    assert_eq!(
        later.validate(&history, parent(), 1).unwrap_err().field,
        "history_work_outcome"
    );
    let HistoryChildRequest::Outcome { plan } = &mut completion else {
        unreachable!()
    };
    plan.request.previous.as_mut().unwrap().kind = OutcomeRevisionKind::Correction;
    assert_eq!(
        completion
            .validate(&history, parent(), 1)
            .unwrap_err()
            .field,
        "history_work_outcome_previous"
    );
}

#[test]
fn envelope_rejects_unknown_fields_tampered_keys_and_oversized_payloads() {
    let history = history();
    let mut work = HistoryWork::new(parent(), 0, episode(&history, 0)).unwrap();
    let encoded = serde_json::to_value(&work).unwrap();
    assert_eq!(encoded["child"]["kind"], "episode");
    let decoded: HistoryWork = serde_json::from_value(encoded.clone()).unwrap();
    decoded.validate(&history, parent()).unwrap();
    assert_eq!(decoded.content_hash, work.content_hash);
    let mut unknown = encoded.clone();
    unknown["latest"] = true.into();
    assert!(serde_json::from_value::<HistoryWork>(unknown).is_err());
    let mut unknown_child = encoded;
    unknown_child["child"]["live_relations"] = true.into();
    assert!(serde_json::from_value::<HistoryWork>(unknown_child).is_err());
    work.work_key = "f".repeat(64);
    assert_eq!(
        work.validate(&history, parent()).unwrap_err().field,
        "history_work_hash"
    );
    let mut too_many = episode(&history, 0);
    let HistoryChildRequest::Episode {
        relation_hashes, ..
    } = &mut too_many
    else {
        unreachable!()
    };
    *relation_hashes = vec!["a".repeat(64); history.episode_rules.max_event_relations + 1];
    assert_eq!(
        too_many.validate(&history, parent(), 0).unwrap_err().code,
        "capacity_exceeded"
    );
    let mut too_large = episode(&history, 0);
    let HistoryChildRequest::Episode { request, .. } = &mut too_large else {
        unreachable!()
    };
    request.intent_key = "x".repeat(history.rules.maximum_request_bytes);
    assert_eq!(
        HistoryWork::new(parent(), 0, too_large).unwrap_err().field,
        "history_work_bytes"
    );
}

#[test]
fn cursors_allow_exact_budgets_and_only_explicit_terminal_seal() {
    let history = history();
    let initial = HistoryCursor::initial();
    initial.validate(&history).unwrap();
    assert_eq!(initial.phase.as_str(), "episode");
    let mut cursor = HistoryCursor {
        day_index: 1,
        phase: HistoryPhase::Outcomes,
        after_key: Some("a".repeat(128)),
        micro_steps: history.rules.maximum_micro_steps,
        trigger_count: history.rules.maximum_triggers,
    };
    cursor.validate(&history).unwrap();
    cursor.micro_steps += 1;
    assert_eq!(
        cursor.validate(&history).unwrap_err().code,
        "capacity_exceeded"
    );
    cursor.micro_steps -= 1;
    cursor.trigger_count += 1;
    assert!(cursor.validate(&history).is_err());
    cursor.trigger_count -= 1;
    cursor.after_key = Some("a".repeat(129));
    assert!(cursor.validate(&history).is_err());
    cursor.after_key = None;
    cursor.day_index = history.sources.len();
    assert!(cursor.validate(&history).is_err());
    cursor.phase = HistoryPhase::Seal;
    cursor.validate(&history).unwrap();
    cursor.after_key = Some("a".repeat(64));
    assert!(cursor.validate(&history).is_err());
    cursor.after_key = None;
    cursor.day_index += 1;
    assert!(cursor.validate(&history).is_err());
    let mut unknown = serde_json::to_value(initial).unwrap();
    unknown["skip_wait"] = true.into();
    assert!(serde_json::from_value::<HistoryCursor>(unknown).is_err());
}

#[test]
fn receipts_require_the_kind_specific_hash_and_explicit_child() {
    let mut receipt = HistoryChildReceipt {
        child_id: Uuid::from_u128(601),
        result_hash: "a".repeat(64),
        snapshot_hash: None,
        plan_hash: None,
    };
    receipt.validate("theme_episodes").unwrap();
    assert!(receipt.validate("theme_states").is_err());
    assert!(receipt.validate("theme_outcomes").is_err());
    receipt.snapshot_hash = Some("b".repeat(64));
    receipt.validate("theme_states").unwrap();
    assert!(receipt.validate("theme_episodes").is_err());
    receipt.plan_hash = Some("c".repeat(64));
    assert!(receipt.validate("theme_states").is_err());
    assert!(receipt.validate("theme_outcomes").is_err());
    receipt.snapshot_hash = None;
    receipt.validate("theme_outcomes").unwrap();
    receipt.plan_hash = Some("invalid".into());
    assert!(receipt.validate("theme_outcomes").is_err());
    receipt.plan_hash = Some("c".repeat(64));
    receipt.child_id = Uuid::nil();
    assert!(receipt.validate("theme_outcomes").is_err());
    assert!(receipt.validate("unknown").is_err());
}
