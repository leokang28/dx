//! Reuse the original computed fixtures; physical publication is verified by the preparation adapter.
use super::*;
use crate::{
    application::{
        error::AppError,
        validation_calibration::tests::{fixture, original_fit},
        validation_cohorts::tests::{common, detector, no_event},
        validation_mapping::tests::original_projection,
        validation_probability::tests::collect as paired,
    },
    domain::{
        error::DomainError,
        validation_pav::{ValidationPavFit, ValidationPavObservation, fit_validation_pav},
        validation_probability::{ValidationProbabilityLoss, ValidationProbabilityStatus},
    },
};
use ValidationComponent as C;
use std::sync::atomic::{AtomicUsize, Ordering};

fn state(rows: &[ValidationEvaluationRow], track: ResearchTrack, component: C) -> ComponentState {
    ComponentState::new(
        "synthetic-source",
        rows[0].policy().clone(),
        track,
        component,
        rows.len(),
        &ValidationRules::baseline(),
        &|| Ok(()),
    )
    .unwrap()
}
fn collect(
    rows: &[ValidationEvaluationRow],
    track: ResearchTrack,
    component: C,
    fit: &ValidationPavFit,
) -> (ComponentState, Vec<ValidationComponentProbabilityRow>) {
    let mut s = state(rows, track, component);
    let mut output = Vec::new();
    for (ordinal, page) in rows.chunks(128).enumerate() {
        let mapped = original_projection(page, component, fit);
        let (next, mut batch) = s
            .prepare(
                page,
                &mapped,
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
fn json(v: &impl Serialize) -> serde_json::Value {
    serde_json::to_value(v).unwrap()
}

#[test]
fn all_eight_components_keep_five_purposes_original_scalar_rows_and_independent_test() {
    let rows = fixture().bound_rows();
    let control = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let other = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    for component in C::ALL {
        let fit = original_fit(fixture(), ResearchTrack::Common, component);
        let original = json(&fit);
        let (s, output) = collect(&rows, ResearchTrack::Common, component, &fit);
        assert_eq!((s.pages, s.accepted, output.len()), (2, 132, 132));
        let (result, reliability) = s.finish(0, &|| Ok(())).unwrap();
        for (p, n) in [
            (Purpose::TrainDiagnostic, 34),
            (Purpose::TuneDiagnostic, 9),
            (Purpose::CalibrationFit, 81),
            (Purpose::TestEvaluation, 7),
            (Purpose::OutsideRegisteredIntervals, 1),
        ] {
            assert_eq!(result[&p].counts.registered, n, "{component:?}/{p:?}");
        }
        assert_eq!(reliability.metrics.counts.registered, 7);
        assert_eq!(reliability.metrics.bins.len(), 10);
        assert_eq!(reliability.excluded_purposes.values().sum::<usize>(), 125);
        // A companion is used only as the pre-existing regression oracle, never by the new collector.
        let (companion, companion_fit) = if component == C::B1 {
            (C::B0Historical, &other)
        } else {
            (C::B1, &control)
        };
        let (old, old_rows) = paired(
            &rows,
            ResearchTrack::Common,
            (component, companion),
            [&fit, companion_fit],
        );
        let old_result = old.finish(0, &|| Ok(())).unwrap();
        for p in Purpose::ALL {
            assert_eq!(result[&p].counts, old_result[&p].counts.candidate);
            assert_eq!(result[&p].coverage, old_result[&p].candidate_coverage);
            assert_eq!(
                json(&result[&p].metrics),
                json(&old_result[&p].candidate_original)
            );
        }
        assert_eq!(
            json(&reliability.metrics),
            json(&old.test_reliability(&old_result).unwrap().candidate)
        );
        for (index, (row, old_row)) in output.iter().zip(&old_rows).enumerate() {
            assert_eq!(row.ordinal, index);
            assert_eq!(row.original_row_hash, rows[index].content_hash());
            assert_eq!(json(&row.evaluation), json(&old_row.candidate));
        }
        if component == C::B0Historical {
            let numeric = output[41].evaluation.evaluation.as_ref().unwrap();
            assert_eq!(numeric.probability.as_deref(), Some("0.493827160494"));
            assert_eq!(
                numeric.brier,
                Some(ValidationProbabilityLoss::Finite {
                    value: "0.243865264442".into()
                })
            );
        }
        assert_eq!(json(&fit), original, "frozen fit must remain unchanged");
    }
}

#[test]
fn missing_calibration_no_event_and_detector_preserve_original_denominators() {
    for (f, track) in [
        (common(), ResearchTrack::Common),
        (detector(), ResearchTrack::Detector),
        (no_event(), ResearchTrack::Common),
    ] {
        let rows = f.bound_rows();
        // Numeric-only unavailable map. Physical source authority is outside this state test.
        let empty = fit_validation_pav::<AppError>(
            rows[0].policy(),
            &[],
            &ValidationRules::baseline(),
            0,
            &|| Ok(()),
        )
        .unwrap();
        let (s, output) = collect(&rows, track, C::B0Historical, &empty);
        let (result, reliability) = s.finish(0, &|| Ok(())).unwrap();
        assert_eq!(
            result.values().map(|p| p.counts.registered).sum::<usize>(),
            rows.len()
        );
        for p in result.values() {
            assert_eq!(p.coverage.probabilities, 0);
            assert_eq!(p.coverage.missing_probabilities, p.counts.registered);
            assert_eq!(
                p.metrics.counts.missing_probabilities,
                p.counts.eligible_events
            );
        }
        assert_eq!(
            reliability
                .metrics
                .bins
                .iter()
                .map(|b| b.eligible_samples)
                .sum::<usize>(),
            0
        );
        for (original, row) in rows.iter().zip(&output) {
            assert_eq!(
                &row.evaluation.original_event,
                original.component(C::B0Historical).model().outcome()
            );
            assert!(
                row.evaluation
                    .evaluation
                    .as_ref()
                    .is_none_or(|e| e.probability.is_none())
            );
        }
    }
}

#[test]
fn contradictory_frozen_zero_keeps_infinite_loss_without_discarding_positive_rows() {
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
    let (s, output) = collect(&rows, ResearchTrack::Common, C::B0Historical, &fit);
    let positives = output
        .iter()
        .filter_map(|r| r.evaluation.evaluation.as_ref())
        .filter(|v| v.positive == Some(true))
        .count();
    assert!(positives > 0);
    for numeric in output
        .iter()
        .filter_map(|r| r.evaluation.evaluation.as_ref())
    {
        assert_eq!(numeric.probability.as_deref(), Some("0"));
        if numeric.positive == Some(true) {
            assert_eq!(
                numeric.log_loss,
                Some(ValidationProbabilityLoss::PositiveInfinity)
            );
        }
    }
    let (result, _) = s.finish(0, &|| Ok(())).unwrap();
    assert_eq!(
        result
            .values()
            .map(|p| p.metrics.log_loss.infinite_samples)
            .sum::<usize>(),
        positives
    );
    assert!(
        result
            .values()
            .any(|p| p.metrics.log_loss.status == ValidationProbabilityStatus::PositiveInfinity)
    );
}

#[test]
fn failed_page_binding_budget_and_last_cancellation_preserve_original_prefix() {
    let rows = fixture().bound_rows();
    let fit = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    let initial = state(&rows, ResearchTrack::Common, C::B0Historical);
    let first = original_projection(&rows[..128], C::B0Historical, &fit);
    let (s, _) = initial
        .prepare(&rows[..128], &first, "first", 0, &|| Ok(()))
        .unwrap();
    let page = &rows[128..];
    let mapped = original_projection(page, C::B0Historical, &fit);
    let wrong = original_projection(page, C::B0Random, &fit);
    let before = s.fingerprint();
    assert!(s.prepare(page, &wrong, "last", 0, &|| Ok(())).is_err());
    assert!(
        s.prepare(&rows[127..131], &mapped, "last", 0, &|| Ok(()))
            .is_err()
    );
    assert!(
        s.prepare(&page[..3], &mapped[..3], "last", 0, &|| Ok(()))
            .is_err()
    );
    let mut bad = s.clone();
    bad.track = ResearchTrack::Detector;
    assert!(bad.prepare(page, &mapped, "last", 0, &|| Ok(())).is_err());
    bad = s.clone();
    bad.model_set = Some("wrong-model".into());
    assert!(bad.prepare(page, &mapped, "last", 0, &|| Ok(())).is_err());
    bad = s.clone();
    bad.policy = no_event().bound_row(0).policy().clone();
    assert!(bad.prepare(page, &mapped, "last", 0, &|| Ok(())).is_err());
    assert!(s.finish(0, &|| Ok(())).is_err());
    let calls = AtomicUsize::new(0);
    let (expected, output) = s
        .prepare(page, &mapped, "last", 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    for fail_at in [0, last / 2, last] {
        let call = AtomicUsize::new(0);
        let error = s
            .prepare(page, &mapped, "last", 0, &|| {
                if call.fetch_add(1, Ordering::SeqCst) == fail_at {
                    Err(DomainError::new("cancelled", "single-probability", "cancelled").into())
                } else {
                    Ok(())
                }
            })
            .err()
            .unwrap();
        assert_eq!(error.code(), "cancelled");
        assert_eq!(s.fingerprint(), before);
    }
    let mut low = 0;
    let mut high = s.rules.maximum_frozen_bytes;
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        if s.prepare(page, &mapped, "last", mid, &|| Ok(())).is_ok() {
            low = mid
        } else {
            high = mid
        }
    }
    let (retry, retried) = s.prepare(page, &mapped, "last", low, &|| Ok(())).unwrap();
    assert!(
        s.prepare(page, &mapped, "last", low + 1, &|| Ok(()))
            .is_err()
    );
    assert_eq!(s.fingerprint(), before);
    assert_eq!(retry.fingerprint(), expected.fingerprint());
    assert_eq!(json(&retried), json(&output));
    let (_, reliability) = retry.finish(0, &|| Ok(())).unwrap();
    assert_eq!(reliability.metrics.counts.registered, 7);
}

#[test]
fn true_empty_population_keeps_all_purposes_and_ten_empty_test_bins() {
    let policy = common().bound_row(0).policy().clone();
    let s = ComponentState::new(
        "empty-source",
        policy,
        ResearchTrack::Common,
        C::B3,
        0,
        &ValidationRules::baseline(),
        &|| Ok(()),
    )
    .unwrap();
    let (result, reliability) = s.finish(0, &|| Ok(())).unwrap();
    assert_eq!(result.len(), 5);
    assert!(
        result
            .values()
            .all(|p| p.counts.registered == 0 && p.metrics.counts.eligible_samples == 0)
    );
    assert_eq!(reliability.metrics.bins.len(), 10);
    assert_eq!(reliability.metrics.counts.registered, 0);
    assert!(
        s.prepare(&[], &[], "fake-empty-page", 0, &|| Ok(()))
            .is_err()
    );
}
