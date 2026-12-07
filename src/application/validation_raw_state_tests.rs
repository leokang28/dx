use super::*;
use crate::{
    application::{
        error::AppError,
        validation_cohorts::tests::{common, detector, no_event},
        validation_row::tests::Fixture,
    },
    domain::{
        comparison_statistics::tests::label,
        validation_continuous::ValidationContinuousStatus as Continuous,
        validation_ranking::ValidationRankingStatus as Ranking,
    },
};
use ValidationComponent as C;
use rust_decimal::{Decimal, RoundingStrategy};
use std::{
    str::FromStr,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
};

fn cross() -> &'static Fixture {
    static F: OnceLock<Fixture> = OnceLock::new();
    F.get_or_init(|| {
        let mut cases = common().cases.clone();
        for i in 0..80 {
            let mut c = cases[51].clone();
            label(&mut c, if i % 2 == 0 { "1" } else { "3" });
            cases.push(c);
        }
        for (i, c) in cases.iter_mut().enumerate() {
            c.isolation.interval.sample_id = format!("{i:064x}");
        }
        Fixture::from_cases(cases, ResearchTrack::Common, true)
    })
}
fn state(f: &Fixture, c: C, expected: usize) -> RawState {
    let row = f.bound_row(0);
    RawState::new(
        "synthetic-raw-source",
        row.policy().clone(),
        row.selection().track,
        c,
        expected,
        &ValidationRules::baseline(),
    )
    .unwrap()
}
fn collect(f: &Fixture, c: C) -> RawState {
    collect_rows(&f.bound_rows(), c)
}
fn collect_rows(rows: &[ValidationEvaluationRow], c: C) -> RawState {
    let row = &rows[0];
    let mut s = RawState::new(
        "synthetic-raw-source",
        row.policy().clone(),
        row.selection().track,
        c,
        rows.len(),
        &ValidationRules::baseline(),
    )
    .unwrap();
    for (i, page) in rows.chunks(128).enumerate() {
        s = s.accept(page, &format!("{i:064x}"), 0, &|| Ok(())).unwrap();
    }
    s
}

#[test]
fn complete_single_component_keeps_five_denominators_and_cross_page_ties() {
    let rows = cross().bound_rows();
    let s = collect_rows(&rows, C::B0Historical);
    assert_eq!(s.accepted, 132);
    assert_eq!(s.chunks.len(), 2);
    let (p, _) = s.finish_purposes(0, &|| Ok(())).unwrap();
    assert_eq!(p.len(), 5);
    for (purpose, n) in [
        (Purpose::TrainDiagnostic, 34),
        (Purpose::TuneDiagnostic, 9),
        (Purpose::CalibrationFit, 1),
        (Purpose::TestEvaluation, 87),
        (Purpose::OutsideRegisteredIntervals, 1),
    ] {
        assert_eq!(p[&purpose].counts.registered, n);
    }
    let test = &p[&Purpose::TestEvaluation];
    assert_eq!(test.counts.eligible_events, 82);
    assert_eq!(test.counts.eligible_responses, 82);
    assert_eq!(test.ranking.curve().len(), 1);
    assert_eq!(
        (
            test.ranking.curve()[0].tied_positive,
            test.ranking.curve()[0].tied_negative
        ),
        (40, 42)
    );
    assert_eq!(
        test.ranking.average_precision().unwrap().value.as_deref(),
        Some("0.487804878049")
    );
    // Independent small-number sums over the complete original eligible Test rows, no page means.
    let mut n = 0;
    let (mut absolute, mut squared, mut bias) = (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO);
    for row in &rows {
        let obs = ValidationComponentObservation::new(row, C::B0Historical);
        if obs.purpose() != Purpose::TestEvaluation || !obs.response_eligible() {
            continue;
        }
        let crate::domain::research_labels::ResearchLabelValue::Continuous { value } =
            obs.response().unwrap()
        else {
            panic!("continuous fixture")
        };
        let error = Decimal::from_str(obs.component().score().score.as_deref().unwrap()).unwrap()
            - Decimal::from_str(value).unwrap();
        assert!(error.abs() < Decimal::from(100));
        n += 1;
        absolute += error.abs();
        squared += error * error;
        bias += error;
    }
    assert_eq!(n, 82);
    for (metric, total) in [
        (test.continuous.absolute_error(), absolute),
        (test.continuous.squared_error(), squared),
        (test.continuous.bias(), bias),
    ] {
        assert_eq!(metric.status, Continuous::Scored);
        assert_eq!(
            Decimal::from_str(metric.sum.as_deref().unwrap()).unwrap(),
            total
        );
        assert_eq!(
            Decimal::from_str(metric.mean.as_deref().unwrap()).unwrap(),
            (total / Decimal::from(n))
                .round_dp_with_strategy(12, RoundingStrategy::MidpointNearestEven)
        );
    }
}
#[test]
fn component_eligibility_and_detector_scope_do_not_invent_a_paired_filter() {
    let (b1, _) = collect(cross(), C::B1)
        .finish_purposes(0, &|| Ok(()))
        .unwrap();
    let (b0, _) = collect(cross(), C::B0Historical)
        .finish_purposes(0, &|| Ok(()))
        .unwrap();
    assert_eq!(b1[&Purpose::TestEvaluation].counts.eligible_events, 81);
    assert_eq!(b0[&Purpose::TestEvaluation].counts.eligible_events, 82);
    let rows = detector().bound_rows();
    for c in C::ALL {
        let s = collect_rows(&rows, c);
        assert_eq!(s.track, ResearchTrack::Detector);
        let (p, _) = s.finish_purposes(0, &|| Ok(())).unwrap();
        assert_eq!(
            p.values().map(|v| v.counts.registered).sum::<usize>(),
            detector().cases.len()
        );
        assert!(p.values().all(
            |v| v.continuous.eligible_samples() == v.counts.eligible_responses
                && v.ranking.eligible_samples() == v.counts.eligible_events
        ));
    }
}
#[test]
fn empty_undefined_event_and_binary_response_remain_distinct() {
    let (empty, _) = state(common(), C::B1, 0)
        .finish_purposes(0, &|| Ok(()))
        .unwrap();
    assert!(empty.values().all(|p| p.counts.registered == 0
        && p.continuous.absolute_error().status == Continuous::NoEligibleSamples
        && p.ranking.status() == Ranking::NoEligibleSamples));
    let (absent, _) = collect(no_event(), C::B0Historical)
        .finish_purposes(0, &|| Ok(()))
        .unwrap();
    assert!(
        absent
            .values()
            .all(|p| p.ranking.status() == Ranking::NotApplicable)
    );
    use crate::domain::{comparison_cohorts::tests::case, comparison_linear::tests::binary};
    let mut cases = vec![case(&[])];
    binary(&mut cases, Some(false), "0.50");
    let f = Fixture::from_cases(cases, ResearchTrack::Common, false);
    let (binary, _) = collect(&f, C::B0Historical)
        .finish_purposes(0, &|| Ok(()))
        .unwrap();
    assert!(
        binary
            .values()
            .all(|p| p.continuous.absolute_error().status == Continuous::NotApplicable)
    );
}
#[test]
fn incomplete_wrong_policy_order_track_and_shared_capacity_cannot_return_a_population() {
    let rows = cross().bound_rows();
    let partial = state(cross(), C::B1, 132)
        .accept(&rows[..128], "page", 0, &|| Ok(()))
        .unwrap();
    assert_eq!(
        partial.finish_purposes(0, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
    for fault in 0..4 {
        let mut s = state(common(), C::B1, common().cases.len());
        match fault {
            0 => s.expected += 1,
            1 => s.policy = no_event().bound_row(0).policy().clone(),
            2 => s.last_sample = Some("f".repeat(64)),
            _ => s.track = ResearchTrack::Detector,
        }
        assert_eq!(
            s.accept(&common().bound_rows(), "page", 0, &|| Ok(()))
                .err()
                .unwrap()
                .code(),
            "context_conflict"
        );
    }
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    assert_eq!(
        state(common(), C::B1, common().cases.len())
            .accept(&common().bound_rows(), "page", maximum, &|| Ok(()))
            .err()
            .unwrap()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        collect(common(), C::B1)
            .finish_purposes(maximum, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}
#[test]
fn late_cancellation_returns_no_complete_result_and_repeat_is_identical() {
    let s = collect(cross(), C::B0Historical);
    let calls = AtomicUsize::new(0);
    let (a, _) = s
        .finish_purposes(0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let end = calls.load(Ordering::SeqCst);
    assert!(end > 132);
    let seen = AtomicUsize::new(0);
    assert_eq!(
        s.finish_purposes(0, &|| {
            if seen.fetch_add(1, Ordering::SeqCst) + 1 == end {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    let (b, _) = collect(cross(), C::B0Historical)
        .finish_purposes(0, &|| Ok(()))
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&a).unwrap(),
        serde_json::to_vec(&b).unwrap()
    );
}

#[test]
fn late_squared_failure_keeps_original_eligible_denominator_and_other_metrics() {
    let mut cases = cross().cases.clone();
    let last = cases.len() - 1;
    label(&mut cases[last], "100000000000000000");
    let fixture = Fixture::from_cases(cases, ResearchTrack::Common, true);
    let (p, _) = collect(&fixture, C::B0Historical)
        .finish_purposes(0, &|| Ok(()))
        .unwrap();
    let test = &p[&Purpose::TestEvaluation];
    assert_eq!(test.counts.registered, 87);
    assert_eq!(test.counts.eligible_responses, 82);
    let squared = test.continuous.squared_error();
    assert_eq!(squared.eligible_samples, 82);
    assert_eq!(squared.status, Continuous::NumericalFailure);
    assert_eq!(squared.failed_samples, 1);
    assert_eq!(squared.computed_samples, 81);
    assert_eq!(
        squared.first_row_failure.as_ref().unwrap().ordinal,
        Some(last)
    );
    assert!(squared.mean.is_none() && squared.sum.is_none());
    assert_eq!(test.continuous.absolute_error().status, Continuous::Scored);
    assert_eq!(test.continuous.bias().status, Continuous::Scored);
    assert_eq!(test.ranking.eligible_samples(), 82);
}
