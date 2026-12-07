use super::*;
use crate::{
    application::validation_cohorts::tests::{common, detector, no_event},
    domain::{
        error::DomainError,
        research_request::{ResearchComparison, ResearchResponse},
        validation_continuous::ValidationContinuousStatus,
    },
};
use ValidationComponent as C;
use ValidationEvaluationPurpose as P;
use std::sync::atomic::{AtomicUsize, Ordering};

fn run(rows: &[ValidationEvaluationRow], track: ResearchTrack) -> ValidationContinuousBatch {
    calculate_validation_continuous_batch(
        rows,
        rows[0].policy().target(),
        track,
        (C::B1, C::B0Historical),
        &ValidationRules::baseline(),
        0,
        &|| Ok(()),
    )
    .unwrap()
}

#[test]
fn common_metrics_keep_hand_counted_populations_purposes_and_actual_b0_errors() {
    let rows = common().bound_rows();
    let before = serde_json::to_vec(&rows).unwrap();
    let result = run(&rows, ResearchTrack::Common);
    assert_eq!(result.cohorts().registered(), 52);
    for purpose in P::ALL {
        let counts = &result.cohorts().purposes()[&purpose];
        let metrics = &result.purposes()[&purpose];
        assert_eq!(
            metrics.candidate_original.eligible_samples(),
            counts.candidate.eligible_responses
        );
        assert_eq!(
            metrics.baseline_original.eligible_samples(),
            counts.baseline.eligible_responses
        );
        let ValidationPairedContinuousMetrics::Common {
            candidate,
            baseline,
        } = &metrics.paired
        else {
            panic!()
        };
        assert_eq!(candidate.eligible_samples(), counts.common_paired_responses);
        assert_eq!(baseline.eligible_samples(), counts.common_paired_responses);
    }
    let test = &result.purposes()[&P::TestEvaluation];
    assert_eq!(
        (
            test.candidate_original.eligible_samples(),
            test.baseline_original.eligible_samples()
        ),
        (1, 2)
    );
    let ValidationPairedContinuousMetrics::Common {
        candidate,
        baseline,
    } = &test.paired
    else {
        panic!()
    };
    assert_eq!(
        (candidate.eligible_samples(), baseline.eligible_samples()),
        (1, 1)
    );
    // Original Train has 16 labels at1 and16 at3, so B0 predicts2. Test labels are1.
    assert_eq!(
        rows[51].component(C::B0Historical).score().score.as_deref(),
        Some("2")
    );
    for metric in [
        test.baseline_original.absolute_error(),
        test.baseline_original.squared_error(),
        test.baseline_original.bias(),
    ] {
        assert_eq!(metric.mean.as_deref(), Some("1"));
        assert_eq!(metric.status, ValidationContinuousStatus::Scored);
    }
    let calibration = &result.purposes()[&P::CalibrationFit].baseline_original;
    assert_eq!(calibration.absolute_error().mean.as_deref(), Some("2"));
    assert_eq!(calibration.squared_error().mean.as_deref(), Some("4"));
    assert_eq!(
        result.purposes()[&P::TrainDiagnostic]
            .baseline_original
            .bias()
            .mean
            .as_deref(),
        Some("0")
    );
    assert_eq!(
        result.purposes()[&P::TuneDiagnostic]
            .baseline_original
            .bias()
            .mean
            .as_deref(),
        Some("0.111111111111")
    );
    assert_eq!(
        result.purposes()[&P::OutsideRegisteredIntervals]
            .baseline_original
            .bias()
            .status,
        ValidationContinuousStatus::NoEligibleSamples
    );
    assert_eq!(serde_json::to_vec(&rows).unwrap(), before);
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&run(&rows, ResearchTrack::Common)).unwrap()
    );
}

#[test]
fn detector_has_no_common_pair_and_continuous_no_event_keeps_legal_nontriggers() {
    let rows = vec![detector().bound_row(44)];
    let result = run(&rows, ResearchTrack::Detector);
    assert!(result.purposes().values().all(|p| matches!(
        p.paired,
        ValidationPairedContinuousMetrics::DetectorNotApplicable
    )));
    let test = &result.purposes()[&P::TestEvaluation];
    assert_eq!(
        (
            test.candidate_original.eligible_samples(),
            test.baseline_original.eligible_samples()
        ),
        (0, 1)
    );
    assert_eq!(
        test.candidate_original.absolute_error().status,
        ValidationContinuousStatus::NoEligibleSamples
    );
    assert_eq!(
        test.baseline_original.absolute_error().status,
        ValidationContinuousStatus::Scored
    );
    let rows = vec![no_event().bound_row(51)];
    let result = run(&rows, ResearchTrack::Common);
    let counts = &result.cohorts().purposes()[&P::TestEvaluation];
    assert_eq!(
        (counts.common_paired_responses, counts.common_paired_events),
        (1, 0)
    );
    assert_eq!(counts.baseline.eligible_nontriggered_responses, 1);
    assert_eq!(
        result.purposes()[&P::TestEvaluation]
            .baseline_original
            .absolute_error()
            .mean
            .as_deref(),
        Some("1")
    );
}

#[test]
fn empty_binary_wrong_target_shared_budget_and_late_cancel_are_explicit() {
    let rows = common().bound_rows();
    let target = rows[0].policy().target();
    let rules = ValidationRules::baseline();
    let empty = calculate_validation_continuous_batch(
        &[],
        target,
        ResearchTrack::Common,
        (C::B1, C::B0Historical),
        &rules,
        0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(empty.cohorts().registered(), 0);
    assert_eq!(empty.purposes().len(), 5);
    assert!(
        empty
            .purposes()
            .values()
            .all(|p| p.candidate_original.absolute_error().status
                == ValidationContinuousStatus::NoEligibleSamples)
    );
    let mut binary = target.clone();
    binary.response = ResearchResponse::Binary {
        comparison: ResearchComparison::Ge,
        threshold: "0.5".into(),
    };
    let binary_empty = calculate_validation_continuous_batch(
        &[],
        &binary,
        ResearchTrack::Common,
        (C::B1, C::B0Historical),
        &rules,
        0,
        &|| Ok(()),
    )
    .unwrap();
    assert!(
        binary_empty
            .purposes()
            .values()
            .all(|p| p.candidate_original.absolute_error().status
                == ValidationContinuousStatus::NotApplicable)
    );
    let mut wrong = target.clone();
    wrong.horizon = if wrong.horizon == 1 { 3 } else { 1 };
    assert!(
        calculate_validation_continuous_batch(
            &rows,
            &wrong,
            ResearchTrack::Common,
            (C::B1, C::B0Historical),
            &rules,
            0,
            &|| Ok(())
        )
        .is_err()
    );
    for reserved in [usize::MAX, rules.maximum_frozen_bytes - 128 * 1024 + 1] {
        assert_eq!(
            calculate_validation_continuous_batch(
                &rows,
                target,
                ResearchTrack::Common,
                (C::B1, C::B0Historical),
                &rules,
                reserved,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "capacity_exceeded"
        );
    }
    let count = AtomicUsize::new(0);
    let result = calculate_validation_continuous_batch(
        &rows,
        target,
        ResearchTrack::Common,
        (C::B1, C::B0Historical),
        &rules,
        0,
        &|| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
    )
    .unwrap();
    let final_check = count.load(Ordering::SeqCst) - 1;
    count.store(0, Ordering::SeqCst);
    assert_eq!(
        calculate_validation_continuous_batch(
            &rows,
            target,
            ResearchTrack::Common,
            (C::B1, C::B0Historical),
            &rules,
            0,
            &|| {
                if count.fetch_add(1, Ordering::SeqCst) == final_check {
                    Err(DomainError::new("cancelled", "synthetic-validation", "cancelled").into())
                } else {
                    Ok(())
                }
            }
        )
        .unwrap_err()
        .code(),
        "cancelled"
    );
    assert_eq!(
        result.content_hash(),
        run(&rows, ResearchTrack::Common).content_hash()
    );
}

#[test]
fn equivalent_original_binary_threshold_keeps_raw_policy_and_normalized_metric_target() {
    use crate::{
        application::validation_row::tests::Fixture,
        domain::{comparison_cohorts::tests::case, comparison_linear::tests::binary},
    };
    let mut cases = vec![case(&[])];
    binary(&mut cases, Some(false), "0.50");
    let f = Fixture::from_cases(cases, ResearchTrack::Common, false);
    let rows = vec![f.bound_row(0)];
    let raw = rows[0].policy().target();
    let canonical = raw.normalized().unwrap();
    assert_ne!(raw, &canonical);
    let before = serde_json::to_vec(&rows).unwrap();
    let run = |target| {
        calculate_validation_continuous_batch(
            &rows,
            target,
            ResearchTrack::Common,
            (C::B0Historical, C::B0Random),
            &ValidationRules::baseline(),
            0,
            &|| Ok(()),
        )
        .unwrap()
    };
    let original = run(raw);
    let normalized = run(&canonical);
    assert_eq!(original.content_hash(), normalized.content_hash());
    for p in original.purposes().values() {
        assert_eq!(p.candidate_original.target(), &canonical);
        assert_eq!(
            p.candidate_original.absolute_error().status,
            ValidationContinuousStatus::NotApplicable
        );
    }
    assert_eq!(serde_json::to_vec(&rows).unwrap(), before);
}
