//! Real domain fixtures, synthetic market facts; no database or source-authority shortcut.
use super::*;
use crate::{
    application::{
        error::AppError,
        validation_cohorts::tests::{common, detector, no_event},
        validation_row::tests::Fixture,
    },
    domain::{
        comparison_statistics::tests::label, error::DomainError,
        validation_ranking::ValidationRankingStatus as Status,
    },
};
use ValidationComponent as C;
use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering},
};

fn cross_page() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let mut cases = common().cases.clone();
        for index in 0..80 {
            let mut c = cases[51].clone();
            label(&mut c, if index % 2 == 0 { "1" } else { "3" });
            cases.push(c);
        }
        for (i, c) in cases.iter_mut().enumerate() {
            c.isolation.interval.sample_id = format!("{i:064x}");
        }
        Fixture::from_cases(cases, ResearchTrack::Common, true)
    })
}
fn state(rows: &[ValidationEvaluationRow], track: ResearchTrack, pair: Pair) -> RankingState {
    RankingState::new(
        "synthetic-source",
        common().bound_row(0).policy().clone(),
        track,
        pair,
        rows.len(),
        &ValidationRules::baseline(),
    )
    .unwrap()
}
fn collect(f: &Fixture, track: ResearchTrack, pair: Pair) -> RankingState {
    let rows = f.bound_rows();
    let mut state = state(&rows, track, pair);
    state.policy = rows[0].policy().clone();
    for (i, rows) in rows.chunks(128).enumerate() {
        state
            .accept(rows, &format!("synthetic-page-{i}"), 0, &|| Ok(()))
            .unwrap();
    }
    state
}
fn cancelled() -> AppError {
    DomainError::new("cancelled", "synthetic", "cancelled").into()
}
fn ap(result: &ValidationRankingResult) -> &str {
    result
        .average_precision()
        .unwrap()
        .value
        .as_deref()
        .unwrap()
}

#[test]
fn complete_ranking_merges_cross_page_ties_and_keeps_five_original_denominators() {
    let state = collect(
        cross_page(),
        ResearchTrack::Common,
        (C::B1, C::B0Historical),
    );
    assert_eq!(state.accepted, 132);
    assert_eq!(state.chunks.len(), 2);
    let (result, _) = state.finish(0, &|| Ok(())).unwrap();
    assert_eq!(result.len(), 5);
    for (p, n) in [
        (Purpose::TrainDiagnostic, 34),
        (Purpose::TuneDiagnostic, 9),
        (Purpose::CalibrationFit, 1),
        (Purpose::TestEvaluation, 87),
        (Purpose::OutsideRegisteredIntervals, 1),
    ] {
        assert_eq!(result[&p].counts.registered, n);
    }
    let test = &result[&Purpose::TestEvaluation];
    assert_eq!(test.counts.candidate.eligible_events, 81);
    assert_eq!(test.counts.baseline.eligible_events, 82);
    assert_eq!(test.counts.common_paired_events, 81);
    assert_eq!(test.baseline_original.curve().len(), 1);
    assert_eq!(test.baseline_original.curve()[0].tied_positive, 40);
    assert_eq!(test.baseline_original.curve()[0].tied_negative, 42);
    assert_eq!(ap(&test.baseline_original), "0.487804878049");
    let ValidationPairedRanking::Common {
        candidate,
        baseline,
    } = &test.paired
    else {
        panic!("Common required");
    };
    assert_eq!(candidate.eligible_samples(), 81);
    assert_eq!(baseline.eligible_samples(), 81);
    assert_eq!(ap(baseline), "0.493827160494");
    // All B0 scores are 2 below trigger 2.5; legal non-triggered observations stay in ranking.
    assert_eq!(test.counts.baseline.eligible_nontriggered_responses, 82);
    assert_eq!(test.counts.baseline.eligible_triggered_responses, 0);
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&state.finish(0, &|| Ok(())).unwrap().0).unwrap()
    );
}

#[test]
fn unknown_missing_unsupported_and_detector_remain_separate_from_paired_scores() {
    let s = collect(common(), ResearchTrack::Common, (C::B1, C::B0Historical));
    let (r, _) = s.finish(0, &|| Ok(())).unwrap();
    let test = &r[&Purpose::TestEvaluation];
    assert_eq!(test.counts.registered, 7);
    assert_eq!(test.counts.candidate.missing_predictions, 4);
    assert_eq!(test.candidate_original.eligible_samples(), 1);
    assert_eq!(test.baseline_original.eligible_samples(), 2);
    assert_eq!(test.counts.baseline.unknown_labels, 2);
    let ValidationPairedRanking::Common {
        candidate,
        baseline,
    } = &test.paired
    else {
        panic!()
    };
    assert_eq!(candidate.eligible_samples(), 1);
    assert_eq!(baseline.eligible_samples(), 1);
    let s = collect(
        detector(),
        ResearchTrack::Detector,
        (C::B1, C::B0Historical),
    );
    let (r, _) = s.finish(0, &|| Ok(())).unwrap();
    let test = &r[&Purpose::TestEvaluation];
    assert_eq!(test.baseline_original.eligible_samples(), 3);
    assert_eq!(test.candidate_original.eligible_samples(), 1);
    assert_eq!(test.counts.common_paired_events, 0);
    assert!(matches!(
        test.paired,
        ValidationPairedRanking::DetectorNotApplicable
    ));
    use crate::domain::{
        comparison_cohorts::tests::case, research_capabilities::ResearchFeatureFamily,
    };
    let unsupported = Fixture::from_cases(
        vec![case(&[
            ResearchFeatureFamily::HistoricalConcept,
            ResearchFeatureFamily::States,
        ])],
        ResearchTrack::Common,
        true,
    );
    let s = collect(&unsupported, ResearchTrack::Common, (C::B3, C::B6));
    let (r, _) = s.finish(0, &|| Ok(())).unwrap();
    let train = &r[&Purpose::TrainDiagnostic];
    assert_eq!(train.counts.registered, 1);
    assert_eq!(train.counts.candidate.missing_predictions, 1);
    assert_eq!(train.counts.baseline.missing_predictions, 1);
    assert_eq!(train.candidate_original.status(), Status::NoEligibleSamples);
    assert_eq!(train.baseline_original.status(), Status::NoEligibleSamples);
}

#[test]
fn undefined_event_and_empty_source_keep_distinct_statuses_and_complete_counts() {
    let s = collect(no_event(), ResearchTrack::Common, (C::B1, C::B0Historical));
    let (r, _) = s.finish(0, &|| Ok(())).unwrap();
    assert_eq!(
        r[&Purpose::TestEvaluation]
            .counts
            .baseline
            .eligible_responses,
        2
    );
    assert_eq!(
        r[&Purpose::TestEvaluation].counts.baseline.eligible_events,
        0
    );
    assert!(
        r.values()
            .all(|p| p.candidate_original.status() == Status::NotApplicable
                && p.baseline_original.status() == Status::NotApplicable)
    );
    let empty = state(&[], ResearchTrack::Common, (C::B1, C::B0Historical));
    let (r, _) = empty.finish(0, &|| Ok(())).unwrap();
    assert_eq!(r.len(), 5);
    assert!(
        r.values().all(|p| p.counts.registered == 0
            && p.baseline_original.status() == Status::NoEligibleSamples)
    );
}

#[test]
fn missing_duplicate_reordered_and_policy_mismatch_pages_cannot_complete() {
    let rows = cross_page().bound_rows();
    let mut s = state(&rows, ResearchTrack::Common, (C::B1, C::B0Historical));
    assert!(s.finish(0, &|| Ok(())).is_err());
    for input in [&rows[128..], &rows[..127], &rows[1..129]] {
        assert!(s.accept(input, "bad", 0, &|| Ok(())).is_err());
        assert_eq!(s.accepted, 0);
    }
    s.accept(&rows[..128], "first", 0, &|| Ok(())).unwrap();
    let chain = s.chain.clone();
    assert!(s.finish(0, &|| Ok(())).is_err());
    assert!(s.accept(&rows[..128], "duplicate", 0, &|| Ok(())).is_err());
    assert_eq!(s.chain, chain);
    s.accept(&rows[128..], "last", 0, &|| Ok(())).unwrap();
    assert!(s.accept(&rows[128..], "duplicate", 0, &|| Ok(())).is_err());
    assert_eq!(s.accepted, 132);
    let rows = common().bound_rows();
    let mut s = state(&rows, ResearchTrack::Detector, (C::B1, C::B0Historical));
    assert!(s.accept(&rows, "wrong-track", 0, &|| Ok(())).is_err());
    let mut s = state(&rows, ResearchTrack::Common, (C::B1, C::B0Historical));
    assert!(
        s.accept(&no_event().bound_rows(), "wrong-policy", 0, &|| Ok(()))
            .is_err()
    );
    assert_eq!(s.accepted, 0);
}

#[test]
fn different_actual_model_on_later_page_is_rejected_without_losing_original_prefix() {
    let rows = cross_page().bound_rows();
    let mut cases = cross_page().cases.clone();
    label(&mut cases[0], "3");
    let other = Fixture::from_cases(cases, ResearchTrack::Common, true).bound_rows();
    let mut s = state(&rows, ResearchTrack::Common, (C::B1, C::B0Historical));
    s.accept(&rows[..128], "first", 0, &|| Ok(())).unwrap();
    assert_eq!(
        s.accept(&other[128..], "other-model", 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(s.accepted, 128);
    s.accept(&rows[128..], "last", 0, &|| Ok(())).unwrap();
    assert_eq!(
        s.finish(0, &|| Ok(())).unwrap().0[&Purpose::TestEvaluation]
            .baseline_original
            .eligible_samples(),
        82
    );
}

#[test]
fn page_and_final_cancellation_are_atomic_and_shared_capacity_is_not_reset() {
    let rows = cross_page().bound_rows();
    let mut s = state(&rows, ResearchTrack::Common, (C::B1, C::B0Historical));
    let calls = AtomicUsize::new(0);
    s.accept(&rows[..128], "first", 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let final_call = calls.load(Ordering::SeqCst) - 1;
    let mut retry = state(&rows, ResearchTrack::Common, (C::B1, C::B0Historical));
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        retry
            .accept(&rows[..128], "first", 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == final_call {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
        "cancelled"
    );
    assert_eq!(retry.accepted, 0);
    assert_eq!(retry.chunks.len(), 0);
    assert!(retry.counts.values().all(|c| c.registered == 0));
    for reserved in [usize::MAX, s.rules.maximum_frozen_bytes - s.retained + 1] {
        assert_eq!(
            s.accept(&rows[128..], "last", reserved, &|| Ok(()))
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(s.accepted, 128);
    }
    s.accept(&rows[128..], "last", 0, &|| Ok(())).unwrap();
    calls.store(0, Ordering::SeqCst);
    let before = s
        .finish(0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let final_call = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        s.finish(0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == final_call {
                Err(cancelled())
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "cancelled"
    );
    assert_eq!(
        s.finish(s.rules.maximum_frozen_bytes - s.retained, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let after = s.finish(0, &|| Ok(())).unwrap();
    assert_eq!(
        serde_json::to_vec(&before.0).unwrap(),
        serde_json::to_vec(&after.0).unwrap()
    );
}

#[test]
fn b0_controls_are_distinct_and_source_cardinality_is_bounded() {
    let s = collect(
        common(),
        ResearchTrack::Common,
        (C::B0Random, C::B0Historical),
    );
    let (r, _) = s.finish(0, &|| Ok(())).unwrap();
    assert_eq!(r[&Purpose::TestEvaluation].counts.common_paired_events, 2);
    assert_ne!(
        r[&Purpose::TestEvaluation]
            .candidate_original
            .content_hash(),
        r[&Purpose::TestEvaluation].baseline_original.content_hash()
    );
    let policy = common().bound_row(0).policy().clone();
    let rules = ValidationRules::baseline();
    assert!(
        RankingState::new(
            "source",
            policy.clone(),
            ResearchTrack::Common,
            (C::B1, C::B1),
            0,
            &rules
        )
        .is_err()
    );
    assert!(
        RankingState::new(
            "source",
            policy.clone(),
            ResearchTrack::Common,
            (C::B1, C::B0Historical),
            rules.maximum_samples + 1,
            &rules
        )
        .is_err()
    );
    assert!(
        RankingState::new(
            "source",
            policy,
            ResearchTrack::Common,
            (C::B1, C::B0Historical),
            rules.maximum_samples,
            &rules
        )
        .is_ok()
    );
}

#[test]
fn original_binary_policy_with_noncanonical_threshold_is_not_rewritten() {
    use crate::domain::{comparison_cohorts::tests::case, comparison_linear::tests::binary};
    let mut cases = vec![case(&[])];
    binary(&mut cases, Some(false), "0.50");
    let f = Fixture::from_cases(cases, ResearchTrack::Common, false);
    let s = collect(&f, ResearchTrack::Common, (C::B0Historical, C::B0Random));
    assert_ne!(s.policy.target(), &s.policy.target().normalized().unwrap());
    let before = serde_json::to_vec(&s.policy).unwrap();
    let (r, _) = s.finish(0, &|| Ok(())).unwrap();
    assert!(r.values().all(|p| p.baseline_original.direction()
        == Some(crate::domain::validation_ranking::ValidationRankingDirection::HigherPositive)));
    assert_eq!(serde_json::to_vec(&s.policy).unwrap(), before);
}
