//! Synthetic immutable read contracts; repository tests prove actual publication.
use super::*;
use crate::domain::{
    history_state_plan::{HistoryStateTargets, HistoryStateWindow},
    history_work::HistoryChildReceipt,
    outcome_access::OutcomeEligibility,
    outcome_clock::{OutcomeCensoring, OutcomeClockStatus, OutcomeWindowClock},
    outcome_measure::{OutcomeMeasure, OutcomeStatus},
    outcome_returns::{OutcomePathMeasures, OutcomeWindowReturns},
};
use chrono::Duration;
use std::collections::BTreeMap;

fn view() -> HistoryView {
    let first = "2026-11-12T07:00:00Z".parse::<DateTime<Utc>>().unwrap();
    let mut view = HistoryView {
        context: HistoryReadContext {
            parent_id: Uuid::from_u128(1),
            through_day: 1,
            as_of: first + Duration::days(1),
            mode: Mode::Exploratory,
            input_hash: "a".repeat(64),
            prefix_hash: "0".repeat(64),
            rule_hashes: HistoryRuleHashes {
                history: "b".repeat(64),
                episode: "c".repeat(64),
                state: "d".repeat(64),
                outcome: "e".repeat(64),
            },
        },
        build_fingerprint: "f".repeat(64),
        requested_first_as_of: first,
        requested_last_as_of: first + Duration::days(4),
        expected_days: 3,
        partial: true,
        days: (0..2)
            .map(|day| HistoryDayIndex {
                day_index: day,
                as_of: first + Duration::days(day as i64),
                source_hash: "1".repeat(64),
                day_plan_hash: "2".repeat(64),
                content_hash: "3".repeat(64),
                states: 1,
                outcomes: 1,
                retirements: 0,
            })
            .collect(),
        limitations: vec!["synthetic_read_contract_only".into()],
    };
    view.context.prefix_hash = view.fingerprint_prefix().unwrap();
    view
}
fn request(collection: HistoryCollection) -> HistoryPageRequest {
    HistoryPageRequest {
        context: view().context,
        collection,
        day_index: (collection != HistoryCollection::Days).then_some(0),
        limit: 1,
        after: None,
    }
}
fn reference(context: &HistoryReadContext, kind: &str, episode: &str) -> HistoryChildReference {
    let trigger = (kind == "theme_outcomes").then_some(0usize);
    HistoryChildReference {
        work_key: content_hash(&(
            "history-work-key-v1",
            context.parent_id,
            0usize,
            kind,
            Some(episode),
            trigger,
        ))
        .unwrap(),
        episode_id: Some(episode.into()),
        trigger_day: trigger,
        receipt: HistoryChildReceipt {
            child_id: Uuid::from_u128(2),
            result_hash: "4".repeat(64),
            snapshot_hash: (kind == "theme_states").then(|| "5".repeat(64)),
            plan_hash: (kind == "theme_outcomes").then(|| "6".repeat(64)),
        },
        state_window: (kind == "theme_states").then(|| HistoryStateWindow {
            parent_id: context.parent_id,
            episode_id: episode.into(),
            first_day_index: 0,
            window_index: 0,
            window_start_index: 0,
            window_start: view().requested_first_as_of,
            prior_member_run_id: None,
            previous_snapshot: None,
        }),
    }
}
fn outcome_item(context: &HistoryReadContext) -> HistoryPageItem {
    let reference = reference(context, "theme_outcomes", &"7".repeat(64));
    let evaluation = view().requested_first_as_of;
    let windows = [1, 3, 5, 10]
        .into_iter()
        .map(|horizon| {
            let clock = OutcomeWindowClock {
                horizon,
                evaluation_as_of: evaluation,
                planned_anchor_at: Some(evaluation),
                window_end: Some(evaluation + Duration::days(horizon as i64)),
                status: OutcomeClockStatus::Pending,
                censoring: OutcomeCensoring::RightCensored,
                reasons: vec!["synthetic_unfinished_window".into()],
            };
            let missing = OutcomeMeasure::missing(&clock, 0, 3, "window_not_finished");
            let path = OutcomePathMeasures {
                endpoint_return: missing.clone(),
                close_mfe: missing.clone(),
                close_mae: missing.clone(),
                close_max_drawdown: missing.clone(),
            };
            OutcomeWindowRead {
                result_hash: reference.receipt.result_hash.clone(),
                plan_hash: reference.receipt.plan_hash.clone().unwrap(),
                query_as_of: context.as_of,
                window: OutcomeWindowReturns {
                    clock,
                    total_return: path.clone(),
                    analysis_price: path,
                    benchmark_return: missing.clone(),
                    excess_return: missing,
                },
                eligibility: OutcomeTarget::ALL
                    .into_iter()
                    .map(|target| {
                        (
                            target,
                            OutcomeEligibility {
                                temporal_eligible: false,
                                research_eligible: false,
                                reasons: vec!["synthetic_pending_not_research_eligible".into()],
                            },
                        )
                    })
                    .collect(),
            }
        })
        .collect();
    HistoryPageItem::Outcome {
        reference: Box::new(reference),
        windows,
    }
}

#[test]
fn fixed_prefix_survives_later_queries_and_a_new_completed_day() {
    let original = view();
    original.validate().unwrap();
    let mut unsealed_header = original.clone();
    unsealed_header.context.prefix_hash.clear();
    assert_eq!(
        unsealed_header.fingerprint_prefix().unwrap(),
        original.context.prefix_hash
    );
    assert!(unsealed_header.validate().is_err());
    let mut later = original.clone();
    later.context.as_of += Duration::days(30);
    later.validate().unwrap();
    assert_eq!(
        later.fingerprint_prefix().unwrap(),
        original.context.prefix_hash
    );
    let mut completed = original.clone();
    completed.context.through_day = 2;
    completed.context.as_of = completed.requested_last_as_of;
    completed.partial = false;
    let mut last = original.days[1].clone();
    last.day_index = 2;
    last.as_of = completed.requested_last_as_of;
    completed.days.push(last);
    completed.context.prefix_hash = completed.fingerprint_prefix().unwrap();
    completed.validate().unwrap();
    assert_ne!(completed.context.prefix_hash, original.context.prefix_hash);
    original.validate().unwrap(); // An older exported prefix remains a valid partial scope.
}

#[test]
fn pagination_capacity_and_collection_coordinates_have_explicit_boundaries() {
    for collection in [
        HistoryCollection::Days,
        HistoryCollection::States,
        HistoryCollection::Outcomes,
    ] {
        let mut req = request(collection);
        let maximum_limit = if collection == HistoryCollection::Days {
            63
        } else {
            128
        };
        req.limit = maximum_limit;
        req.validate().unwrap();
        req.limit += 1;
        assert!(req.validate().is_err());
        req.limit = 0;
        assert!(req.validate().is_err());
        req.limit = 1;
        if collection == HistoryCollection::Days {
            assert!(req.after_ordinal(3).is_err());
            req.day_index = Some(0);
        } else {
            req.after_ordinal(collection.maximum()).unwrap();
            assert!(req.after_ordinal(collection.maximum() + 1).is_err());
            req.day_index = None;
        }
        assert!(req.validate().is_err());
    }
}

#[test]
fn inventory_hash_binds_sources_counts_rules_input_and_declared_range() {
    let original = view();
    for field in 0..9 {
        let mut changed = original.clone();
        match field {
            0 => changed.days[0].content_hash = "8".repeat(64),
            1 => changed.days[0].source_hash = "8".repeat(64),
            2 => changed.days[0].day_plan_hash = "8".repeat(64),
            3 => changed.days[0].outcomes += 1,
            4 => changed.days[0].retirements += 1,
            5 => changed.context.input_hash = "8".repeat(64),
            6 => changed.context.rule_hashes.state = "8".repeat(64),
            7 => changed.requested_last_as_of += Duration::days(1),
            _ => changed.build_fingerprint = "8".repeat(64),
        }
        assert_ne!(
            changed.fingerprint_prefix().unwrap(),
            original.context.prefix_hash
        );
        assert!(changed.validate().is_err(), "changed field {field}");
    }
}

#[test]
fn view_rejects_a_hidden_gap_false_completion_and_future_or_submicrosecond_clock() {
    for case in 0..7 {
        let mut changed = view();
        match case {
            0 => {
                changed.days.remove(0);
            }
            1 => changed.days[1].day_index = 0,
            2 => changed.days[1].as_of = changed.days[0].as_of,
            3 => changed.partial = false,
            4 => changed.context.as_of -= Duration::microseconds(1),
            5 => changed.context.as_of += Duration::nanoseconds(1),
            _ => changed.context.mode = Mode::StrictLive,
        }
        assert!(changed.fingerprint_prefix().is_err(), "case {case}");
    }
    let mut initial = HistoryViewRequest {
        parent_id: Uuid::from_u128(1),
        through_day: None,
        as_of: view().context.as_of,
    };
    initial.validate().unwrap();
    initial.through_day = Some(63);
    assert!(initial.validate().is_err());
    initial.through_day = None;
    initial.parent_id = Uuid::nil();
    assert!(initial.validate().is_err());
}

#[test]
fn json_cursor_binds_full_context_collection_day_limit_and_position() {
    let mut req = request(HistoryCollection::States);
    let encoded = req.next_cursor(0).unwrap();
    assert!(encoded.starts_with('{'));
    req.after = Some(encoded.clone());
    assert_eq!(req.after_ordinal(2).unwrap(), Some(0));
    let original: serde_json::Value = serde_json::from_str(&encoded).unwrap();
    for (path, value) in [
        ("/context/parent_id", serde_json::json!(Uuid::from_u128(99))),
        ("/context/through_day", serde_json::json!(0)),
        (
            "/context/as_of",
            serde_json::json!(view().context.as_of + Duration::days(1)),
        ),
        ("/context/mode", serde_json::json!("historical_public")),
        ("/context/input_hash", serde_json::json!("9".repeat(64))),
        ("/context/prefix_hash", serde_json::json!("9".repeat(64))),
        (
            "/context/rule_hashes/history",
            serde_json::json!("9".repeat(64)),
        ),
        (
            "/context/rule_hashes/episode",
            serde_json::json!("9".repeat(64)),
        ),
        (
            "/context/rule_hashes/state",
            serde_json::json!("9".repeat(64)),
        ),
        (
            "/context/rule_hashes/outcome",
            serde_json::json!("9".repeat(64)),
        ),
        ("/collection", serde_json::json!("outcomes")),
        ("/day_index", serde_json::json!(1)),
        ("/limit", serde_json::json!(2)),
        ("/ordinal", serde_json::json!(2)),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).unwrap() = value;
        req.after = Some(changed.to_string());
        assert_eq!(
            req.after_ordinal(2).unwrap_err().code(),
            "context_conflict",
            "{path}"
        );
    }
    req.after = Some("{".into());
    assert_eq!(req.after_ordinal(2).unwrap_err().code(), "invalid_schema");
    req.after = Some(" ".repeat(4097));
    assert!(req.validate().is_err());
    req.after = Some(encoded);
    assert!(req.after_ordinal(0).is_err());
}

#[test]
fn day_pages_reject_omitted_rows_false_end_and_wrong_ordinal() {
    let mut req = request(HistoryCollection::Days);
    let all = view().days;
    let first = HistoryPage::new(
        &req,
        2,
        vec![HistoryPageItem::Day {
            index: all[0].clone(),
        }],
    )
    .unwrap();
    assert!(first.next_cursor.is_some());
    let mut missing_cursor = first.clone();
    missing_cursor.next_cursor = None;
    assert!(missing_cursor.validate(&req).is_err());
    assert!(HistoryPage::new(&req, 2, vec![]).is_err());
    assert!(
        HistoryPage::new(
            &req,
            2,
            vec![HistoryPageItem::Day {
                index: all[1].clone()
            }]
        )
        .is_err()
    );
    assert!(
        HistoryPage::new(
            &req,
            1,
            vec![HistoryPageItem::Day {
                index: all[0].clone()
            }]
        )
        .is_err()
    );
    req.after = first.next_cursor;
    let last = HistoryPage::new(
        &req,
        2,
        vec![HistoryPageItem::Day {
            index: all[1].clone(),
        }],
    )
    .unwrap();
    assert!(last.next_cursor.is_none());
    req.after = Some(req.next_cursor(1).unwrap());
    HistoryPage::new(&req, 2, vec![]).unwrap();
}

#[test]
fn states_keep_windows_and_reject_duplicate_or_out_of_order_candidates() {
    let mut req = request(HistoryCollection::States);
    req.limit = 2;
    let a = HistoryPageItem::State {
        reference: Box::new(reference(&req.context, "theme_states", &"7".repeat(64))),
    };
    let b = HistoryPageItem::State {
        reference: Box::new(reference(&req.context, "theme_states", &"8".repeat(64))),
    };
    HistoryPage::new(&req, 2, vec![a.clone(), b.clone()]).unwrap();
    assert!(HistoryPage::new(&req, 2, vec![b, a.clone()]).is_err());
    assert!(HistoryPage::new(&req, 2, vec![a.clone(), a.clone()]).is_err());
    let mut encoded = serde_json::to_value(a).unwrap();
    encoded["reference"]["state_window"] = serde_json::Value::Null;
    let no_window = serde_json::from_value(encoded).unwrap();
    assert!(HistoryPage::new(&req, 1, vec![no_window]).is_err());
    req.day_index = Some(2);
    assert!(req.validate().is_err());
}

#[test]
fn outcomes_require_all_four_windows_and_ten_qualifications_without_maturing_old_metrics() {
    let mut req = request(HistoryCollection::Outcomes);
    req.context.as_of += Duration::days(30);
    let original = outcome_item(&req.context);
    let page = HistoryPage::new(&req, 1, vec![original.clone()]).unwrap();
    let HistoryPageItem::Outcome { windows, .. } = &page.items[0] else {
        panic!()
    };
    assert_eq!(windows[0].window.clock.status, OutcomeClockStatus::Pending);
    assert_eq!(
        windows[0].window.total_return.endpoint_return.status,
        OutcomeStatus::Pending
    );
    assert!(
        windows[0]
            .window
            .total_return
            .endpoint_return
            .value
            .is_none()
    );
    for case in 0..6 {
        let mut changed = original.clone();
        let HistoryPageItem::Outcome { windows, .. } = &mut changed else {
            panic!()
        };
        match case {
            0 => {
                windows.pop();
            }
            1 => {
                windows.swap(0, 1);
            }
            2 => {
                windows[0].eligibility.remove(&OutcomeTarget::ExcessReturn);
            }
            3 => windows[0].result_hash = "f".repeat(64),
            4 => windows[0].query_as_of -= Duration::microseconds(1),
            _ => windows[0].window.clock.evaluation_as_of = req.context.as_of + Duration::days(1),
        }
        assert!(
            HistoryPage::new(&req, 1, vec![changed]).is_err(),
            "case {case}"
        );
    }
}

fn detail() -> HistoryDayDetail {
    let context = view().context;
    let date = view().requested_first_as_of.date_naive();
    let calendar_days = BTreeMap::from([(date, true)]);
    let calendar = serde_json::json!({"version":"synthetic-v1","source":"synthetic","source_content_hash":content_hash(&calendar_days).unwrap(),"observed_at":view().requested_first_as_of,"from":date,"to":date.succ_opt().unwrap(),"days":calendar_days});
    let id = Uuid::from_u128(9);
    let h = "a".repeat(64);
    let source: HistoryDaySource = serde_json::from_value(serde_json::json!({
        "evidence_run_id":id,"evidence_hash":h,"evidence_business_hash":h,"report_id":id,"report_hash":h,
        "input_manifest_id":id,"input_manifest_hash":h,"as_of":view().requested_first_as_of,"session_date":date,
        "mode":"exploratory","provenance":"synthetic","policy_hash":h,"numeric_environment":"synthetic",
        "calendar":calendar,"calendar_hash":content_hash(&calendar).unwrap(),"return_policy_hash":h,"residual_contract_hash":h,
        "observations":0,"links":0,"projected_observations":0,"projection_hash":h,"current_event_ids":[],"relation_hashes":[],"members":[]
    })).unwrap();
    let plan = HistoryDayPlan::new(
        0,
        id,
        h.clone(),
        HistoryStateTargets {
            targets: vec![],
            retirements: vec![],
        },
    )
    .unwrap();
    let episode = HistoryChildReference {
        work_key: content_hash(&(
            "history-work-key-v1",
            context.parent_id,
            0usize,
            "theme_episodes",
            None::<String>,
            None::<usize>,
        ))
        .unwrap(),
        episode_id: None,
        trigger_day: None,
        state_window: None,
        receipt: HistoryChildReceipt {
            child_id: id,
            result_hash: h,
            snapshot_hash: None,
            plan_hash: None,
        },
    };
    let mut result = HistoryDayResult {
        parent_id: context.parent_id,
        day_index: 0,
        source_hash: content_hash(&source).unwrap(),
        day_plan_hash: plan.content_hash.clone(),
        episode,
        states: vec![],
        outcomes: vec![],
        limitations: vec!["synthetic".into()],
        content_hash: "0".repeat(64),
    };
    result.content_hash = result.fingerprint().unwrap();
    HistoryDayDetail {
        context,
        source,
        plan,
        result,
    }
}

#[test]
fn detail_binds_frozen_source_plan_parent_and_actual_episode_receipt() {
    let original = detail();
    original.validate().unwrap();
    for case in 0..5 {
        let mut changed = original.clone();
        match case {
            0 => changed.source.report_hash = "f".repeat(64),
            1 => changed.context.parent_id = Uuid::from_u128(99),
            2 => changed.context.as_of = changed.source.as_of - Duration::microseconds(1),
            3 => {
                changed.plan.episode_run_id = Uuid::from_u128(99);
                changed.plan.content_hash = changed.plan.fingerprint().unwrap();
                changed.result.day_plan_hash = changed.plan.content_hash.clone();
            }
            _ => changed.result.episode.receipt.result_hash = "f".repeat(64),
        }
        changed.result.content_hash = changed.result.fingerprint().unwrap();
        assert!(changed.validate().is_err(), "case {case}");
    }
}
