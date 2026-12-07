//! Reuse sealed synthetic original computations; do not fabricate source/publication authority.
use super::*;
use crate::application::validation_cohorts::tests::{common, detector, no_event};
use ValidationAgreement as A;
use ValidationComponent as C;
use ValidationEvaluationPurpose as P;
use std::sync::atomic::{AtomicUsize, Ordering};

fn batch(rows: &[ValidationEvaluationRow], track: ResearchTrack) -> AgreementBatch<'_> {
    build_batch(
        rows,
        track,
        (C::B1, C::B0Historical),
        &ValidationRules::baseline(),
        0,
        &|| Ok(()),
    )
    .unwrap()
}

#[test]
fn eight_components_keep_original_scores_failures_models_and_directional_identity() {
    let original = common().bound_row(51);
    let before = serde_json::to_vec(&original).unwrap();
    for candidate in C::ALL {
        for baseline in C::ALL {
            if candidate == baseline {
                assert!(
                    ValidationAgreementRow::from_original(&original, (candidate, baseline))
                        .is_err()
                );
                continue;
            }
            let row =
                ValidationAgreementRow::from_original(&original, (candidate, baseline)).unwrap();
            assert!(std::ptr::eq(row.original(), original.original()));
            for (side, component) in [(&row.candidate, candidate), (&row.baseline, baseline)] {
                let old = original.component(component);
                assert_eq!(side.component, component);
                assert_eq!(side.original_model_row_hash, old.model().content_hash());
                assert_eq!(&side.cohort, old.model().cohort());
                assert_eq!(&side.decision, old.score());
            }
        }
    }
    let controls =
        ValidationAgreementRow::from_original(&original, (C::B0Historical, C::B0Random)).unwrap();
    assert_ne!(
        controls.candidate.decision.kind,
        controls.baseline.decision.kind
    );
    assert_eq!(
        controls.candidate.original_model_row_hash,
        controls.baseline.original_model_row_hash
    );
    assert_eq!(serde_json::to_vec(&original).unwrap(), before);
}

#[test]
fn single_and_double_prediction_gaps_never_become_agreement() {
    for (index, pair, gap) in [
        (
            42,
            (C::B1, C::B0Historical),
            ValidationPairPredictionGap::CandidateMissing,
        ),
        (
            42,
            (C::B0Historical, C::B1),
            ValidationPairPredictionGap::BaselineMissing,
        ),
        (
            44,
            (C::B1, C::B0Historical),
            ValidationPairPredictionGap::BothMissing,
        ),
    ] {
        let original = common().bound_row(index);
        let row = ValidationAgreementRow::from_original(&original, pair).unwrap();
        assert_eq!(row.agreement, A::NotComparable);
        assert_eq!(row.prediction_gap, gap);
        assert!(!row.common_response_eligible && !row.common_event_eligible);
        if index == 42 {
            let failed = if pair.0 == C::B1 {
                &row.candidate
            } else {
                &row.baseline
            };
            assert!(failed.decision.error.is_some());
            assert!(failed.decision.unknown_reason.is_some());
        }
    }
}

#[test]
fn prediction_diagnostics_survive_unknown_label_isolation_and_undefined_event() {
    let base = common().bound_row(51);
    let expected = ValidationAgreementRow::from_original(&base, (C::B1, C::B0Historical)).unwrap();
    for index in [43, 50] {
        let original = common().bound_row(index);
        let row =
            ValidationAgreementRow::from_original(&original, (C::B1, C::B0Historical)).unwrap();
        assert_eq!(row.agreement, expected.agreement);
        assert_ne!(row.agreement, A::NotComparable);
        assert_eq!(
            row.prediction_gap,
            ValidationPairPredictionGap::NeitherMissing
        );
        assert!(!row.common_response_eligible && !row.common_event_eligible);
    }
    let original = no_event().bound_row(51);
    let row = ValidationAgreementRow::from_original(&original, (C::B1, C::B0Historical)).unwrap();
    assert_eq!(row.agreement, expected.agreement);
    assert!(row.common_response_eligible && !row.common_event_eligible);
}

#[test]
fn original_purposes_population_and_detector_conditional_scope_are_preserved() {
    for (index, purpose) in [
        (0, P::TrainDiagnostic),
        (32, P::TuneDiagnostic),
        (41, P::CalibrationFit),
        (51, P::TestEvaluation),
        (46, P::OutsideRegisteredIntervals),
    ] {
        for (fixture, scope) in [
            (common(), ValidationEvaluationScope::CommonCohort),
            (detector(), ValidationEvaluationScope::DetectorConditional),
        ] {
            let original = fixture.bound_row(index);
            let row =
                ValidationAgreementRow::from_original(&original, (C::B1, C::B0Historical)).unwrap();
            assert_eq!(row.purpose(), purpose);
            assert_eq!(row.scope(), scope);
            assert_eq!(
                row.original().population_member,
                original.original().population_member
            );
            if scope == ValidationEvaluationScope::DetectorConditional {
                assert!(!row.common_response_eligible && !row.common_event_eligible);
            }
        }
    }
}

#[test]
fn complete_batch_counts_every_original_row_once_with_all_purposes_and_unknowns() {
    for (fixture, track) in [
        (common(), ResearchTrack::Common),
        (detector(), ResearchTrack::Detector),
    ] {
        let rows = fixture.bound_rows();
        let before = content_hash(&rows).unwrap();
        let result = batch(&rows, track);
        assert_eq!(result.rows.len(), 52);
        assert_eq!(result.cohorts.registered(), 52);
        assert_eq!(result.purposes.len(), 5);
        assert_eq!(
            result
                .purposes
                .values()
                .flat_map(|c| c.values())
                .sum::<usize>(),
            52
        );
        for purpose in P::ALL {
            let counts = &result.purposes[&purpose];
            assert_eq!(counts.len(), 5);
            assert_eq!(
                counts.values().sum::<usize>(),
                result.cohorts.purposes()[&purpose].candidate.registered
            );
        }
        assert!(result.purposes[&P::TestEvaluation][&A::NotComparable] > 0);
        assert_eq!(
            serde_json::to_vec(&result).unwrap(),
            serde_json::to_vec(&batch(&rows, track)).unwrap()
        );
        assert_eq!(content_hash(&rows).unwrap(), before);
    }
    let empty = batch(&[], ResearchTrack::Common);
    assert!(empty.rows.is_empty());
    assert!(
        empty
            .purposes
            .values()
            .flat_map(|c| c.values())
            .all(|v| *v == 0)
    );
}

#[test]
fn original_batch_validation_is_not_bypassed_by_new_diagnostics() {
    let rules = ValidationRules::baseline();
    let pair = (C::B1, C::B0Historical);
    for rows in [
        vec![common().bound_row(1), common().bound_row(0)],
        vec![common().bound_row(0), common().bound_row(0)],
        vec![common().bound_row(0), no_event().bound_row(1)],
    ] {
        assert_eq!(
            build_batch(&rows, ResearchTrack::Common, pair, &rules, 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    let rows = [common().bound_row(0)];
    assert!(build_batch(&rows, ResearchTrack::Detector, pair, &rules, 0, &|| Ok(())).is_err());
    assert!(
        build_batch(
            &rows,
            ResearchTrack::Common,
            (C::B1, C::B1),
            &rules,
            0,
            &|| Ok(())
        )
        .is_err()
    );
    let oversized: Vec<_> = (0..129).map(|_| common().bound_row(0)).collect();
    assert_eq!(
        build_batch(&oversized, ResearchTrack::Common, pair, &rules, 0, &|| Ok(
            ()
        ))
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
}

#[test]
fn shared_output_budget_and_final_cancellation_return_no_partial_batch() {
    let rows = [common().bound_row(0), common().bound_row(1)];
    let before = content_hash(&rows).unwrap();
    let rules = ValidationRules::baseline();
    let pair = (C::B1, C::B0Historical);
    let old_only =
        rules.maximum_frozen_bytes - size(&rows, rules.maximum_frozen_bytes).unwrap() - 65536;
    summarize_validation_pair_batch(
        &rows,
        ResearchTrack::Common,
        pair,
        &rules,
        old_only,
        &|| Ok(()),
    )
    .unwrap();
    for reserve in [old_only, rules.maximum_frozen_bytes, usize::MAX] {
        assert_eq!(
            build_batch(&rows, ResearchTrack::Common, pair, &rules, reserve, &|| Ok(
                ()
            ))
            .unwrap_err()
            .code(),
            "capacity_exceeded"
        );
    }
    let calls = AtomicUsize::new(0);
    build_batch(&rows, ResearchTrack::Common, pair, &rules, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let final_call = calls.load(Ordering::SeqCst) - 1;
    for cancelled_at in [0, final_call - 1, final_call] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            build_batch(&rows, ResearchTrack::Common, pair, &rules, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == cancelled_at {
                    Err(super::super::error::AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    assert_eq!(content_hash(&rows).unwrap(), before);
}
