//! Original computed rows and frozen mappings. Physical source authority is tested through PG.
use super::*;
use crate::{
    application::{
        error::AppError,
        validation_calibration::tests::{fixture, original_fit},
        validation_cohorts::tests::{common, detector, no_event},
        validation_mapping::tests::original_projection,
    },
    domain::{
        error::DomainError,
        policy::content_hash,
        validation_pav::{ValidationPavFit, ValidationPavObservation, fit_validation_pav},
        validation_probability::{ValidationProbabilityLoss, ValidationProbabilityStatus},
    },
};
use ValidationComponent as C;
use std::sync::atomic::{AtomicUsize, Ordering};

fn state(rows: &[ValidationEvaluationRow], track: ResearchTrack, pair: Pair) -> ProbabilityState {
    ProbabilityState::new(
        "synthetic-source",
        rows[0].policy().clone(),
        track,
        pair,
        rows.len(),
        &ValidationRules::baseline(),
        &|| Ok(()),
    )
    .unwrap()
}
pub(in crate::application) fn collect(
    rows: &[ValidationEvaluationRow],
    track: ResearchTrack,
    pair: Pair,
    fits: [&ValidationPavFit; 2],
) -> (ProbabilityState, Vec<ValidationProbabilityEvaluationRow>) {
    let mut s = state(rows, track, pair);
    let mut output = vec![];
    for (ordinal, page) in rows.chunks(128).enumerate() {
        let a = original_projection(page, pair.0, fits[0]);
        let b = original_projection(page, pair.1, fits[1]);
        let (next, mut batch) = s
            .prepare(
                page,
                [&a, &b],
                &content_hash(&(ordinal, page)).unwrap(),
                0,
                &|| Ok(()),
            )
            .unwrap();
        s = next;
        output.append(&mut batch);
    }
    (s, output)
}
fn cancelled() -> AppError {
    DomainError::new("cancelled", "synthetic-validation", "cancelled").into()
}

#[test]
fn complete_two_pages_keep_all_purposes_and_separate_full_ledger_from_numeric_denominators() {
    let rows = fixture().bound_rows();
    let a = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let b = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    let (s, output) = collect(
        &rows,
        ResearchTrack::Common,
        (C::B1, C::B0Historical),
        [&a, &b],
    );
    assert_eq!((s.pages, s.accepted, output.len()), (2, 132, 132));
    let result = s.finish(0, &|| Ok(())).unwrap();
    for (p, n) in [
        (Purpose::TrainDiagnostic, 34),
        (Purpose::TuneDiagnostic, 9),
        (Purpose::CalibrationFit, 81),
        (Purpose::TestEvaluation, 7),
        (Purpose::OutsideRegisteredIntervals, 1),
    ] {
        assert_eq!(result[&p].counts.registered, n);
    }
    let test = &result[&Purpose::TestEvaluation];
    assert_eq!(
        (
            test.counts.candidate.known_labels,
            test.counts.candidate.unknown_labels
        ),
        (5, 2)
    );
    assert_eq!(
        (
            test.counts.candidate.eligible_events,
            test.counts.baseline.eligible_events
        ),
        (1, 2)
    );
    assert_eq!(
        (
            test.candidate_original.counts.registered_samples,
            test.baseline_original.counts.registered_samples
        ),
        (1, 2)
    );
    for (index, row) in output.iter().enumerate() {
        assert_eq!(row.ordinal, index);
        assert_eq!(row.original_row_hash, rows[index].content_hash());
    }
    for p in result.values() {
        let ValidationPairedProbabilityMetrics::Common {
            coverage,
            candidate,
            baseline,
        } = &p.paired
        else {
            panic!("Common required")
        };
        assert_eq!(
            candidate.counts.eligible_samples,
            coverage.both_probabilities
        );
        assert_eq!(
            candidate.counts.eligible_samples,
            baseline.counts.eligible_samples
        );
    }
    let (again, _) = collect(
        &rows,
        ResearchTrack::Common,
        (C::B1, C::B0Historical),
        [&a, &b],
    );
    assert_eq!(s.fingerprint().unwrap(), again.fingerprint().unwrap());
}

#[test]
fn frozen_q12_probability_is_scored_without_reinterpreting_the_raw_model_score() {
    let rows = fixture().bound_rows();
    let fit = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    let other = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let (_, out) = collect(
        &rows,
        ResearchTrack::Common,
        (C::B0Historical, C::B1),
        [&fit, &other],
    );
    let numeric = out[41].candidate.evaluation.as_ref().unwrap();
    assert_eq!(
        rows[41].component(C::B0Historical).score().score.as_deref(),
        Some("2")
    );
    assert_eq!(numeric.probability.as_deref(), Some("0.493827160494"));
    assert_eq!(numeric.positive, Some(false));
    // Independent exact square of the published Q12 probability, rounded once to Q12.
    assert_eq!(
        numeric.brier,
        Some(ValidationProbabilityLoss::Finite {
            value: "0.243865264442".into()
        })
    );
    assert!(matches!(
        numeric.log_loss,
        Some(ValidationProbabilityLoss::Finite { .. })
    ));
}

#[test]
fn unknown_and_known_excluded_labels_preserve_raw_facts_without_becoming_scored_or_unknown() {
    let rows = fixture().bound_rows();
    let a = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let b = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    let (_, out) = collect(
        &rows,
        ResearchTrack::Common,
        (C::B1, C::B0Historical),
        [&a, &b],
    );
    for index in [42, 43, 44, 45, 46, 49, 50] {
        assert!(!out[index].candidate.original_event_eligible);
        assert!(out[index].candidate.evaluation.is_none());
        assert_eq!(
            &out[index].candidate.original_cohort,
            rows[index].component(C::B1).model().cohort()
        );
        assert_eq!(
            &out[index].candidate.original_event,
            rows[index].component(C::B1).model().outcome()
        );
    }
    assert_eq!(
        out[43].candidate.original_event.state,
        ComparisonOutcomeEventState::Unknown
    );
    assert!(matches!(
        out[50].candidate.original_event.state,
        ComparisonOutcomeEventState::Positive | ComparisonOutcomeEventState::Negative
    ));
    assert!(
        !out[50]
            .candidate
            .original_cohort
            .label_exclusions
            .is_empty()
    );
    assert!(out[51].baseline.evaluation.is_some()); // Legal non-trigger still evaluates.
}

#[test]
fn each_common_probability_gap_keeps_original_events_but_never_compares_different_subsets() {
    let rows = fixture().bound_rows();
    let a = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let b = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    // Numeric-only unavailable map branches. Public collector additionally enforces actual model/source binding.
    let empty = fit_validation_pav::<AppError>(
        rows[0].policy(),
        &[],
        &ValidationRules::baseline(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    for (a_ok, b_ok) in [(true, true), (false, true), (true, false), (false, false)] {
        let (s, _) = collect(
            &rows,
            ResearchTrack::Common,
            (C::B1, C::B0Historical),
            [
                if a_ok { &a } else { &empty },
                if b_ok { &b } else { &empty },
            ],
        );
        let result = s.finish(0, &|| Ok(())).unwrap();
        let cal = &result[&Purpose::CalibrationFit];
        let ValidationPairedProbabilityMetrics::Common {
            coverage,
            candidate,
            baseline,
        } = &cal.paired
        else {
            panic!("Common")
        };
        assert_eq!(coverage.original_events, 81);
        assert_eq!(
            (
                coverage.both_probabilities,
                coverage.candidate_missing,
                coverage.baseline_missing,
                coverage.both_missing
            ),
            match (a_ok, b_ok) {
                (true, true) => (81, 0, 0, 0),
                (false, true) => (0, 81, 0, 0),
                (true, false) => (0, 0, 81, 0),
                (false, false) => (0, 0, 0, 81),
            }
        );
        assert_eq!(
            candidate.counts.eligible_samples,
            baseline.counts.eligible_samples
        );
        assert_eq!(cal.candidate_original.counts.registered_samples, 81);
        assert_eq!(
            cal.candidate_original.counts.missing_probabilities,
            if a_ok { 0 } else { 81 }
        );
        assert_eq!(
            cal.baseline_original.counts.missing_probabilities,
            if b_ok { 0 } else { 81 }
        );
    }
}

#[test]
fn no_event_and_detector_keep_distinct_applicability_and_original_conditional_populations() {
    for (f, track, event) in [
        (no_event(), ResearchTrack::Common, false),
        (detector(), ResearchTrack::Detector, true),
    ] {
        let rows = f.bound_rows();
        let a = original_fit(f, track, C::B1);
        let b = original_fit(f, track, C::B0Historical);
        let (s, out) = collect(&rows, track, (C::B1, C::B0Historical), [&a, &b]);
        let result = s.finish(0, &|| Ok(())).unwrap();
        let reliability = s.test_reliability(&result).unwrap();
        assert_eq!(reliability.candidate.counts.registered, 7);
        assert_eq!(reliability.baseline.counts.registered, 7);
        assert_eq!(
            reliability.candidate.counts.eligible_samples,
            result[&Purpose::TestEvaluation]
                .candidate_original
                .counts
                .eligible_samples
        );
        assert_eq!(
            reliability.baseline.counts.eligible_samples,
            result[&Purpose::TestEvaluation]
                .baseline_original
                .counts
                .eligible_samples
        );
        assert_eq!(
            result.values().map(|p| p.counts.registered).sum::<usize>(),
            52
        );
        if !event {
            assert_eq!(
                reliability.candidate.status,
                crate::domain::validation_reliability::ValidationReliabilityStatus::NotApplicable
            );
            assert_eq!(reliability.candidate.counts.not_applicable, 7);
            assert_eq!(reliability.candidate.counts.unknown_events, 0);
            assert!(reliability.candidate.ece.is_none());
            assert!(
                out.iter()
                    .all(|r| r.candidate.evaluation.is_none() && r.baseline.evaluation.is_none())
            );
            assert!(
                result.values().all(|p| p.candidate_original.brier.status
                    == ValidationProbabilityStatus::NotApplicable)
            );
        } else {
            assert!(result.values().all(|p| matches!(
                p.paired,
                ValidationPairedProbabilityMetrics::DetectorNotApplicable
            )));
            assert!(
                !out[44].candidate.original_event_eligible
                    && out[44].baseline.original_event_eligible
            );
            assert!(out[44].baseline.evaluation.is_some());
            assert!(out.iter().all(|r| !r.common_scored));
        }
    }
}

#[test]
fn test_reliability_uses_original_frozen_probabilities_full_support_and_no_fitting_rows() {
    let rows = fixture().bound_rows();
    let a = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let b = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    let (s, out) = collect(
        &rows,
        ResearchTrack::Common,
        (C::B1, C::B0Historical),
        [&a, &b],
    );
    let purposes = s.finish(0, &|| Ok(())).unwrap();
    let r = s.test_reliability(&purposes).unwrap();
    assert_eq!(
        r.excluded_purposes,
        BTreeMap::from([
            (Purpose::TrainDiagnostic, 34),
            (Purpose::TuneDiagnostic, 9),
            (Purpose::CalibrationFit, 81),
            (Purpose::OutsideRegisteredIntervals, 1),
        ])
    );
    for (side, probabilities, eligible, excluded) in
        [(&r.candidate, 3, 1, 4), (&r.baseline, 4, 2, 3)]
    {
        let c = &side.counts;
        assert_eq!((c.registered, c.known_events, c.unknown_events), (7, 5, 2));
        assert_eq!(
            (
                c.probabilities,
                c.missing_probabilities,
                c.eligible_events,
                c.eligible_samples,
                c.excluded_known_events
            ),
            (
                probabilities,
                7 - probabilities,
                eligible,
                eligible,
                excluded
            )
        );
        assert_eq!(
            side.bins.iter().map(|b| b.probabilities).sum::<usize>(),
            probabilities
        );
        assert_eq!(side.bins.iter().map(|b| b.unknown_events).sum::<usize>(), 1);
        assert_eq!(
            side.bins
                .iter()
                .map(|b| b.excluded_known_events)
                .sum::<usize>(),
            1
        );
    }
    // Original template index40 has label1 < event threshold2, so both Test clones are negative.
    for i in [42, 51] {
        let evaluated = out[i].baseline.evaluation.as_ref().unwrap();
        assert_eq!(evaluated.probability.as_deref(), Some("0.493827160494"));
        assert_eq!(evaluated.positive, Some(false));
    }
    assert_eq!(
        r.baseline.bins[4].eligible_probability_sum,
        "0.987654320988"
    );
    assert_eq!(r.baseline.bins[4].event_rate.as_deref(), Some("0"));
    assert_eq!(r.baseline.ece.as_deref(), Some("0.493827160494"));
    assert_eq!(
        r.baseline.counts.eligible_samples,
        purposes[&Purpose::TestEvaluation]
            .baseline_original
            .counts
            .eligible_samples
    );
    // Complete-scan denominator checks cannot silently accept removed or altered Test support.
    let mut wrong = purposes;
    wrong
        .get_mut(&Purpose::TestEvaluation)
        .unwrap()
        .baseline_original
        .counts
        .eligible_samples += 1;
    assert!(s.test_reliability(&wrong).is_err());

    // A late cancellation after this page's Test rows must not commit either ten-bin state.
    let initial = state(&rows, ResearchTrack::Common, (C::B1, C::B0Historical));
    let before = initial.fingerprint().unwrap();
    let page = &rows[..128];
    let ma = original_projection(page, C::B1, &a);
    let mb = original_projection(page, C::B0Historical, &b);
    let calls = AtomicUsize::new(0);
    let (accepted, _) = initial
        .prepare(page, [&ma, &mb], "synthetic-test-page", 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let final_call = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        initial
            .prepare(page, [&ma, &mb], "synthetic-test-page", 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == final_call {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            })
            .err()
            .unwrap()
            .code(),
        "cancelled"
    );
    assert_eq!(initial.fingerprint().unwrap(), before);
    let (retry, _) = initial
        .prepare(page, [&ma, &mb], "synthetic-test-page", 0, &|| Ok(()))
        .unwrap();
    assert_eq!(
        retry.fingerprint().unwrap(),
        accepted.fingerprint().unwrap()
    );
}

#[test]
fn contradictory_zero_probability_keeps_infinite_loss_and_complete_eligible_denominator() {
    let rows = common().bound_rows();
    let ids = [format!("{:064x}", 0), format!("{:064x}", 1)];
    let observations = [
        ValidationPavObservation {
            ordinal: 0,
            sample_id: &ids[0],
            score: "0",
            positive: false,
        },
        ValidationPavObservation {
            ordinal: 1,
            sample_id: &ids[1],
            score: "100",
            positive: true,
        },
    ];
    let fit = fit_validation_pav::<AppError>(
        rows[0].policy(),
        &observations,
        &ValidationRules::baseline(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    let (s, out) = collect(
        &rows,
        ResearchTrack::Common,
        (C::B0Historical, C::B0Random),
        [&fit, &fit],
    );
    let positives = out
        .iter()
        .filter(|r| {
            r.candidate
                .evaluation
                .as_ref()
                .is_some_and(|v| v.positive == Some(true))
        })
        .count();
    assert!(positives > 0);
    for r in out.iter().filter_map(|r| r.candidate.evaluation.as_ref()) {
        assert_eq!(r.probability.as_deref(), Some("0"));
        if r.positive == Some(true) {
            assert_eq!(
                r.log_loss,
                Some(ValidationProbabilityLoss::PositiveInfinity)
            );
        }
    }
    let result = s.finish(0, &|| Ok(())).unwrap();
    assert_eq!(
        result
            .values()
            .map(|p| p.candidate_original.log_loss.infinite_samples)
            .sum::<usize>(),
        positives
    );
    assert!(
        result.values().any(|p| p.candidate_original.log_loss.status
            == ValidationProbabilityStatus::PositiveInfinity)
    );
}

#[test]
fn wrong_component_row_model_policy_track_or_prefix_never_commits_the_page() {
    let rows = fixture().bound_rows();
    let a = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let b = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    let s = state(&rows, ResearchTrack::Common, (C::B1, C::B0Historical));
    let before = s.fingerprint().unwrap();
    let page = &rows[..128];
    let ma = original_projection(page, C::B1, &a);
    let mb = original_projection(page, C::B0Historical, &b);
    assert!(s.prepare(page, [&mb, &ma], "page", 0, &|| Ok(())).is_err());
    assert!(
        s.prepare(&rows[1..129], [&ma, &mb], "page", 0, &|| Ok(()))
            .is_err()
    );
    assert!(
        s.prepare(&rows[..127], [&ma, &mb], "page", 0, &|| Ok(()))
            .is_err()
    );
    let mut wrong = s.clone();
    wrong.track = ResearchTrack::Detector;
    assert!(
        wrong
            .prepare(page, [&ma, &mb], "page", 0, &|| Ok(()))
            .is_err()
    );
    wrong = s.clone();
    wrong.model_set = Some("wrong-model".into());
    assert!(
        wrong
            .prepare(page, [&ma, &mb], "page", 0, &|| Ok(()))
            .is_err()
    );
    wrong = s.clone();
    wrong.policy = no_event().bound_row(0).policy().clone();
    assert!(
        wrong
            .prepare(page, [&ma, &mb], "page", 0, &|| Ok(()))
            .is_err()
    );
    assert!(s.finish(0, &|| Ok(())).is_err());
    assert_eq!(s.fingerprint().unwrap(), before);
}

#[test]
fn page_cancellation_and_joint_budget_leave_full_prefix_unchanged_and_retry_identical() {
    let rows = fixture().bound_rows();
    let a = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let b = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    let initial = state(&rows, ResearchTrack::Common, (C::B1, C::B0Historical));
    let ma = original_projection(&rows[..128], C::B1, &a);
    let mb = original_projection(&rows[..128], C::B0Historical, &b);
    let (s, _) = initial
        .prepare(&rows[..128], [&ma, &mb], "first", 0, &|| Ok(()))
        .unwrap();
    let page = &rows[128..];
    let ma = original_projection(page, C::B1, &a);
    let mb = original_projection(page, C::B0Historical, &b);
    let before = s.fingerprint().unwrap();
    let calls = AtomicUsize::new(0);
    let (expected, out) = s
        .prepare(page, [&ma, &mb], "last", 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    // Cancel at entry, within logarithm evaluation and at the final publication boundary.
    for fail_at in [0, 2, 32, last / 2, last] {
        let call = AtomicUsize::new(0);
        assert_eq!(
            s.prepare(
                page,
                [&ma, &mb],
                "last",
                0,
                &|| if call.fetch_add(1, Ordering::SeqCst) == fail_at {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            )
            .err()
            .unwrap()
            .code(),
            "cancelled"
        );
        assert_eq!(s.fingerprint().unwrap(), before);
    }
    let mut lo = 0;
    let mut hi = s.rules.maximum_frozen_bytes;
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if s.prepare(page, [&ma, &mb], "last", mid, &|| Ok(())).is_ok() {
            lo = mid
        } else {
            hi = mid
        }
    }
    assert!(
        s.prepare(page, [&ma, &mb], "last", lo + 1, &|| Ok(()))
            .is_err()
    );
    let (retry, retry_out) = s.prepare(page, [&ma, &mb], "last", lo, &|| Ok(())).unwrap();
    assert_eq!(
        retry.fingerprint().unwrap(),
        expected.fingerprint().unwrap()
    );
    assert_eq!(
        serde_json::to_vec(&retry_out).unwrap(),
        serde_json::to_vec(&out).unwrap()
    );
    assert!(retry.finish(usize::MAX, &|| Ok(())).is_err());
    assert_eq!(
        retry.finish(0, &|| Err(cancelled())).unwrap_err().code(),
        "cancelled"
    );
    assert_eq!(s.fingerprint().unwrap(), before);
}
