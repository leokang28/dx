use super::*;
use crate::domain::{
    member_null::{MemberStop, evaluate_response},
    member_reference::ReferenceKind,
    member_response::{prepare_responses, tests::fixture},
    member_window::WindowStatus,
};

#[test]
fn recorded_family_retains_positive_negative_constant_and_exact_rank_tail() {
    let (p, r, w) = fixture();
    let rules = MemberRules::baseline();
    let prepared = prepare_responses(&p, &r, &w, &rules).unwrap();
    let response = evaluate_response(&prepared, &rules, || None).unwrap();
    let before = content_hash(&response).unwrap();
    verify_statistics(&p, &r, &w, &response, &rules).unwrap();
    assert_eq!(content_hash(&response).unwrap(), before);
    assert!(response.results[0].passed);
    assert_eq!(response.results[4].max_statistic_tail.as_deref(), Some("1"));
    assert!(response.results[5].max_statistic_tail.is_none());
    assert_eq!(response.null.completed, 999);
}

#[test]
fn family_peers_source_binding_control_and_tail_cannot_be_locally_replaced() {
    let (p, r, w) = fixture();
    let rules = MemberRules::baseline();
    let prepared = prepare_responses(&p, &r, &w, &rules).unwrap();
    let response = evaluate_response(&prepared, &rules, || None).unwrap();
    for change in 0..14 {
        let mut v = response.clone();
        match change {
            0 => {
                v.results.pop();
            }
            1 => v.results[1] = v.results[0].clone(),
            2 => {
                v.results[0].observation.peers.pop();
            }
            3 => v.results[0].observation.peers[0] = v.results[0].observation.security_id.clone(),
            4 => v.results[0].observation.complete_observations = 19,
            5 => v.null.input_hash = "f".repeat(64),
            6 => v.null.family_hash = "f".repeat(64),
            7 => v.null.seed += 1,
            8 => v.null.pair_products -= 1,
            9 => v.null.completed -= 1,
            10 => v.results[0].max_statistic_tail = Some("0".into()),
            11 => v.results[0].passed = false,
            12 => v.null.reason = Some("cancelled".into()),
            _ => {
                v.null.maxima[0] = "2".into();
                v.null.maxima_hash = content_hash(&v.null.maxima).unwrap();
            }
        }
        assert!(
            verify_statistics(&p, &r, &w, &v, &rules).is_err(),
            "mutation {change}"
        );
    }
    let mut changed = w.clone();
    changed.series.get_mut("000001.SZ").unwrap().residuals[0] = Some("0.01".into());
    assert!(verify_statistics(&p, &r, &changed, &response, &rules).is_err());
}

#[test]
fn partial_controls_and_immature_or_missing_windows_preserve_unknown() {
    let (p, r, w) = fixture();
    let rules = MemberRules::baseline();
    for stop in [MemberStop::Cancelled, MemberStop::TimeBudget] {
        let prepared = prepare_responses(&p, &r, &w, &rules).unwrap();
        let response = evaluate_response(&prepared, &rules, || Some(stop)).unwrap();
        verify_statistics(&p, &r, &w, &response, &rules).unwrap();
        assert!(
            response
                .results
                .iter()
                .all(|v| !v.passed && v.max_statistic_tail.is_none())
        );
        let mut forged = response.clone();
        forged.results[0].max_statistic_tail = Some("0.001".into());
        assert!(verify_statistics(&p, &r, &w, &forged, &rules).is_err());
    }
    for waiting in [true, false] {
        let mut window = w.clone();
        if waiting {
            window.status = WindowStatus::WaitingWindow;
            window.dates.pop();
            for s in window.series.values_mut() {
                s.residuals.pop();
            }
        } else {
            window.series.get_mut("000002.SZ").unwrap().residuals[0] = None;
        }
        let prepared = prepare_responses(&p, &r, &window, &rules).unwrap();
        let response = evaluate_response(&prepared, &rules, || None).unwrap();
        verify_statistics(&p, &r, &window, &response, &rules).unwrap();
        assert_eq!(response.null.status, "unavailable");
        assert_eq!(response.null.eligible_count, 0);
        assert!(verify_statistics(&p, &r, &w, &response, &rules).is_err());
    }
}

#[test]
fn cancellation_after_all_draws_does_not_become_a_complete_control() {
    let (p, r, w) = fixture();
    let rules = MemberRules::baseline();
    let prepared = prepare_responses(&p, &r, &w, &rules).unwrap();
    // The registered fixture calls stop once before, once during resampling and once
    // during testing per draw, then once at the completion boundary.
    let mut calls = 0;
    let response = evaluate_response(&prepared, &rules, || {
        calls += 1;
        (calls == 3 * usize::from(rules.null_replicates) + 1).then_some(MemberStop::Cancelled)
    })
    .unwrap();
    assert_eq!(response.null.completed, 999);
    assert_eq!(response.null.status, "incomplete");
    verify_statistics(&p, &r, &w, &response, &rules).unwrap();
    assert!(
        response
            .results
            .iter()
            .all(|v| !v.passed && v.max_statistic_tail.is_none())
    );
}

#[test]
fn bootstrap_label_is_retained_even_for_completed_passed_tests() {
    let (p, mut r, w) = fixture();
    r.response_kind = ReferenceKind::Bootstrap;
    let rules = MemberRules::baseline();
    let prepared = prepare_responses(&p, &r, &w, &rules).unwrap();
    let response = evaluate_response(&prepared, &rules, || None).unwrap();
    verify_statistics(&p, &r, &w, &response, &rules).unwrap();
    assert!(response.results[0].passed);
    assert!(
        response
            .results
            .iter()
            .all(|v| v.observation.reference_kind == ReferenceKind::Bootstrap)
    );
    let mut promoted = response;
    promoted.results[0].observation.reference_kind = ReferenceKind::PriorValidated;
    assert!(verify_statistics(&p, &r, &w, &promoted, &rules).is_err());
}
