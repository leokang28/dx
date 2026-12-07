//! Reuse actual original computations; explicit hand counts are independent of the new selectors.
use super::*;
use crate::{
    application::validation_row::tests::{Fixture, fixture as original_fixture},
    domain::{
        comparison_cohorts::{
            ComparisonCohortExclusion,
            tests::{Case, case},
        },
        comparison_linear::tests::binary,
        comparison_statistics::tests::{label, stage},
        comparison_trigger::ComparisonOutcomeEventState,
        comparison_tuning::tests::dataset,
        research_capabilities::ResearchFeatureFamily,
    },
};
use ValidationComponent as C;
use ValidationEvaluationPurpose as P;
use std::sync::{
    OnceLock,
    atomic::{AtomicUsize, Ordering},
};

fn ordered(mut cases: Vec<Case>) -> Vec<Case> {
    for (index, c) in cases.iter_mut().enumerate() {
        c.isolation.interval.sample_id = format!("{index:064x}");
    }
    cases
}
fn cases() -> Vec<Case> {
    let mut cases = original_fixture().cases.clone();
    let template = cases[40].clone();
    for variant in 0..5 {
        let mut c = template.clone();
        stage(
            &mut c,
            if variant < 2 {
                ResearchStage::Train
            } else {
                ResearchStage::Test
            },
        );
        match variant {
            0 => c.missing("price_momentum_5"),
            1 => c.isolate(false),
            2 => {
                c.unknown();
                c.missing("price_momentum_5");
            }
            3 => {
                let l = c.label.as_mut().unwrap();
                l.temporal_eligible = false;
                l.content_hash = l.fingerprint().unwrap();
                c.isolate(true);
            }
            4 => {}
            _ => unreachable!(),
        }
        cases.push(c);
    }
    ordered(cases)
}
pub(crate) fn common() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| Fixture::from_cases(cases(), ResearchTrack::Common, true))
}
pub(crate) fn detector() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| Fixture::from_cases(cases(), ResearchTrack::Detector, true))
}
pub(crate) fn no_event() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| Fixture::from_cases(cases(), ResearchTrack::Common, false))
}
fn batch(
    rows: &[ValidationEvaluationRow],
    track: ResearchTrack,
    pair: (C, C),
) -> ValidationPairBatch {
    summarize_validation_pair_batch(rows, track, pair, &ValidationRules::baseline(), 0, &|| {
        Ok(())
    })
    .unwrap()
}

#[test]
fn original_stage_use_survives_missing_prediction_input_and_never_grants_test_use() {
    for (index, purpose) in [
        (0, P::TrainDiagnostic),
        (32, P::TuneDiagnostic),
        (41, P::CalibrationFit),
        (51, P::TestEvaluation),
        (46, P::OutsideRegisteredIntervals),
    ] {
        let row = common().bound_row(index);
        for component in C::ALL {
            let view = ValidationComponentObservation::new(&row, component);
            assert_eq!(view.purpose(), purpose);
            assert_eq!(view.in_sample(), purpose == P::TrainDiagnostic);
            if purpose != P::TestEvaluation {
                assert!(!view.test_response_eligible());
            }
            assert!(std::ptr::eq(view.original(), &row));
        }
    }
    for index in [47, 48] {
        let row = common().bound_row(index);
        let view = ValidationComponentObservation::new(&row, C::B1);
        assert!(!view.component().model().cohort().in_sample);
        assert!(view.in_sample());
        assert_eq!(view.purpose(), P::TrainDiagnostic);
        assert!(!view.prediction_available() && !view.test_response_eligible());
    }
}

#[test]
fn common_pairs_preserve_both_raw_sides_and_all_four_prediction_gap_states() {
    for (index, pair, gap, usable) in [
        (
            51,
            (C::B1, C::B0Historical),
            ValidationPairPredictionGap::NeitherMissing,
            true,
        ),
        (
            42,
            (C::B1, C::B0Historical),
            ValidationPairPredictionGap::CandidateMissing,
            false,
        ),
        (
            42,
            (C::B0Historical, C::B1),
            ValidationPairPredictionGap::BaselineMissing,
            false,
        ),
        (
            44,
            (C::B1, C::B0Historical),
            ValidationPairPredictionGap::BothMissing,
            false,
        ),
    ] {
        let row = common().bound_row(index);
        let encoded = serde_json::to_vec(&row).unwrap();
        let view = ValidationPairObservation::new(&row, pair.0, pair.1).unwrap();
        assert_eq!(view.prediction_gap(), gap);
        assert_eq!(view.common_response_eligible(), usable);
        assert_eq!(view.common_test_response_eligible(), usable);
        assert!(std::ptr::eq(
            view.candidate().original(),
            view.baseline().original()
        ));
        assert_eq!(
            view.candidate().component().score(),
            row.component(pair.0).score()
        );
        assert_eq!(
            view.baseline().component().score(),
            row.component(pair.1).score()
        );
        assert_eq!(serde_json::to_vec(&row).unwrap(), encoded);
        if index == 42 {
            assert!(row.component(C::B1).score().error.is_some());
        }
    }
    let row = common().bound_row(51);
    assert!(ValidationPairObservation::new(&row, C::B1, C::B1).is_err());
    assert!(ValidationPairObservation::new(&row, C::B0Historical, C::B0Random).is_ok());
}

#[test]
fn detector_keeps_valid_nontriggers_and_individual_population_without_common_increment() {
    let row = detector().bound_row(51);
    let pair = ValidationPairObservation::new(&row, C::B1, C::B0Historical).unwrap();
    assert!(pair.candidate().response_eligible() && pair.baseline().response_eligible());
    assert_eq!(
        pair.baseline().component().score().state,
        ComparisonTriggerState::NotTriggered
    );
    assert_eq!(pair.scope(), ValidationEvaluationScope::DetectorConditional);
    assert!(
        !pair.common_response_eligible()
            && !pair.common_event_eligible()
            && !pair.common_test_response_eligible()
    );
    let row = detector().bound_row(44);
    // Price history is shared by B1-B6; B0 has no feature columns in Detector.
    let pair = ValidationPairObservation::new(&row, C::B1, C::B0Historical).unwrap();
    assert!(
        !pair
            .candidate()
            .component()
            .model()
            .cohort()
            .prediction_input_eligible
    );
    assert!(
        pair.baseline()
            .component()
            .model()
            .cohort()
            .prediction_input_eligible
    );
    assert!(pair.baseline().prediction_available());
    assert_eq!(
        pair.prediction_gap(),
        ValidationPairPredictionGap::CandidateMissing
    );
    assert!(!pair.common_response_eligible());
    let result = batch(
        &detector().bound_rows(),
        ResearchTrack::Detector,
        (C::B1, C::B0Historical),
    );
    assert!(
        result
            .purposes()
            .values()
            .all(|p| p.common_paired_responses == 0 && p.common_paired_events == 0)
    );
    assert!(
        result.purposes()[&P::TestEvaluation]
            .baseline
            .eligible_nontriggered_responses
            > 0
    );
}

#[test]
fn unknown_zero_missing_and_isolated_labels_keep_independent_original_meanings() {
    let zero = common().bound_row(41);
    let view = ValidationComponentObservation::new(&zero, C::B1);
    assert_eq!(
        view.response(),
        Some(&ResearchLabelValue::Continuous { value: "0".into() })
    );
    assert!(view.response_eligible());
    for (index, known, predicted) in [(43, false, true), (42, true, false), (49, false, false)] {
        let row = common().bound_row(index);
        let view = ValidationComponentObservation::new(&row, C::B1);
        assert_eq!(view.response().is_some(), known);
        assert_eq!(view.prediction_available(), predicted);
        assert!(!view.response_eligible());
    }
    let isolated = common().bound_row(50);
    let view = ValidationComponentObservation::new(&isolated, C::B1);
    assert!(view.response().is_some() && view.prediction_available());
    assert!(!view.label_eligible() && !view.response_eligible() && !view.event_eligible());
    assert!(
        view.component()
            .model()
            .cohort()
            .label_exclusions
            .contains(&ComparisonCohortExclusion::OriginalIsolationExcluded)
    );
}

#[test]
fn continuous_response_eligibility_does_not_depend_on_defining_a_binary_event() {
    let row = no_event().bound_row(51);
    let pair = ValidationPairObservation::new(&row, C::B1, C::B0Historical).unwrap();
    assert!(pair.common_response_eligible() && pair.common_test_response_eligible());
    assert!(!pair.common_event_eligible());
    assert_eq!(
        pair.candidate().component().model().outcome().state,
        ComparisonOutcomeEventState::NotApplicable
    );
    let counted = batch(
        std::slice::from_ref(&row),
        ResearchTrack::Common,
        (C::B1, C::B0Historical),
    );
    let test = &counted.purposes()[&P::TestEvaluation];
    assert_eq!(
        (test.common_paired_responses, test.common_paired_events),
        (1, 0)
    );
    assert_eq!(
        (
            test.candidate.eligible_responses,
            test.candidate.eligible_events
        ),
        (1, 0)
    );
    assert_eq!(test.candidate.eligible_nontriggered_responses, 1);
}

#[test]
fn binary_false_is_a_known_response_and_both_b0_controls_remain_distinct() {
    let mut cases = dataset(8);
    binary(&mut cases, None, "0.5");
    let f = Fixture::from_cases(ordered(cases), ResearchTrack::Detector, false);
    let row = f.bound_row(32);
    let pair = ValidationPairObservation::new(&row, C::B0Historical, C::B0Random).unwrap();
    assert_eq!(
        pair.candidate().response(),
        Some(&ResearchLabelValue::Binary {
            measurement: "0".into(),
            positive: false
        })
    );
    assert!(pair.candidate().response_eligible() && pair.candidate().event_eligible());
    assert_ne!(
        pair.candidate().component().score().kind,
        pair.baseline().component().score().kind
    );
    assert_eq!(pair.purpose(), P::TuneDiagnostic);
    assert!(!pair.common_test_response_eligible());
    let result = batch(
        std::slice::from_ref(&row),
        ResearchTrack::Detector,
        (C::B0Historical, C::B0Random),
    );
    let counts = &result.purposes()[&P::TuneDiagnostic];
    assert_eq!(counts.candidate.known_labels, 1);
    assert_eq!(counts.candidate.unknown_labels, 0);
    assert_eq!(counts.candidate.eligible_events, 1);
}

#[test]
fn unsupported_models_keep_original_reasons_and_complete_denominators() {
    let f = Fixture::from_cases(
        ordered(vec![case(&[
            ResearchFeatureFamily::HistoricalConcept,
            ResearchFeatureFamily::States,
        ])]),
        ResearchTrack::Common,
        true,
    );
    let row = f.bound_row(0);
    for component in [C::B3, C::B6] {
        let view = ValidationComponentObservation::new(&row, component);
        assert!(!view.prediction_available() && !view.response_eligible());
        assert!(
            view.component()
                .model()
                .cohort()
                .prediction_exclusions
                .contains(&ComparisonCohortExclusion::ModelUnsupported)
        );
        assert!(view.in_sample());
    }
    assert_eq!(row.model_rows().len(), 7);
    let result = batch(
        std::slice::from_ref(&row),
        ResearchTrack::Common,
        (C::B6, C::B3),
    );
    let counts = &result.purposes()[&P::TrainDiagnostic];
    assert_eq!(
        (
            counts.registered,
            counts.candidate.registered,
            counts.baseline.registered,
            counts.both_missing
        ),
        (1, 1, 1, 1)
    );
    assert_eq!(counts.common_paired_responses, 0);
}

#[test]
fn batch_has_hand_counted_five_purposes_and_independent_two_sided_denominators() {
    let rows = common().bound_rows();
    let result = batch(&rows, ResearchTrack::Common, (C::B1, C::B0Historical));
    assert_eq!(result.registered(), 52);
    for (purpose, n) in [
        (P::TrainDiagnostic, 34),
        (P::TuneDiagnostic, 9),
        (P::CalibrationFit, 1),
        (P::TestEvaluation, 7),
        (P::OutsideRegisteredIntervals, 1),
    ] {
        let c = &result.purposes()[&purpose];
        assert_eq!(
            (c.registered, c.candidate.registered, c.baseline.registered),
            (n, n, n)
        );
        assert_eq!(
            c.both_predictions + c.candidate_missing + c.baseline_missing + c.both_missing,
            n
        );
    }
    let test = &result.purposes()[&P::TestEvaluation];
    assert_eq!(
        (
            test.both_predictions,
            test.candidate_missing,
            test.baseline_missing,
            test.both_missing
        ),
        (3, 1, 0, 3)
    );
    assert_eq!(
        (
            test.both_prediction_inputs,
            test.both_eligible_labels,
            test.common_paired_responses,
            test.common_paired_events
        ),
        (4, 2, 1, 1)
    );
    assert_eq!(
        (
            test.candidate.population,
            test.candidate.known_labels,
            test.candidate.unknown_labels
        ),
        (6, 5, 2)
    );
    assert_eq!(
        (
            test.candidate.population_known_labels,
            test.candidate.population_unknown_labels
        ),
        (4, 2)
    );
    assert_eq!(
        (
            test.candidate.predictions,
            test.candidate.missing_predictions,
            test.candidate.eligible_labels_without_prediction
        ),
        (3, 4, 1)
    );
    assert_eq!(
        (
            test.baseline.predictions,
            test.baseline.missing_predictions,
            test.baseline.eligible_labels_without_prediction
        ),
        (4, 3, 0)
    );
    assert_eq!(
        (
            test.candidate.eligible_responses,
            test.baseline.eligible_responses
        ),
        (1, 2)
    );
    assert_eq!(
        (
            test.candidate.eligible_nontriggered_responses,
            test.baseline.eligible_nontriggered_responses
        ),
        (1, 2)
    );
    let swapped = batch(&rows, ResearchTrack::Common, (C::B0Historical, C::B1));
    for purpose in P::ALL {
        assert_eq!(
            result.purposes()[&purpose].candidate,
            swapped.purposes()[&purpose].baseline
        );
        assert_eq!(
            result.purposes()[&purpose].baseline,
            swapped.purposes()[&purpose].candidate
        );
        assert_eq!(
            result.purposes()[&purpose].candidate_missing,
            swapped.purposes()[&purpose].baseline_missing
        );
    }
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&batch(
            &rows,
            ResearchTrack::Common,
            (C::B1, C::B0Historical)
        ))
        .unwrap()
    );
}

#[test]
fn batch_rejects_duplicate_gapped_reordered_wrong_track_policy_or_model_identity() {
    let f = common();
    for rows in [
        vec![f.bound_row(0), f.bound_row(0)],
        vec![f.bound_row(0), f.bound_row(2)],
        vec![f.bound_row(1), f.bound_row(0)],
        vec![f.bound_row(0), no_event().bound_row(1)],
        vec![f.bound_row(0), detector().bound_row(1)],
    ] {
        assert!(
            summarize_validation_pair_batch(
                &rows,
                ResearchTrack::Common,
                (C::B1, C::B0Historical),
                &ValidationRules::baseline(),
                0,
                &|| Ok(())
            )
            .is_err()
        );
    }
    let mut changed = cases();
    label(&mut changed[0], "5");
    let other = Fixture::from_cases(changed, ResearchTrack::Common, true);
    let rows = vec![f.bound_row(0), other.bound_row(1)];
    assert_ne!(
        model_set_hash(&rows[0]).unwrap(),
        model_set_hash(&rows[1]).unwrap()
    );
    assert!(
        summarize_validation_pair_batch(
            &rows,
            ResearchTrack::Common,
            (C::B1, C::B0Historical),
            &ValidationRules::baseline(),
            0,
            &|| Ok(())
        )
        .is_err()
    );
    let rows = vec![f.bound_row(0), f.bound_row(1)];
    assert!(
        summarize_validation_pair_batch(
            &rows,
            ResearchTrack::Detector,
            (C::B1, C::B0Historical),
            &ValidationRules::baseline(),
            0,
            &|| Ok(())
        )
        .is_err()
    );
    assert!(
        summarize_validation_pair_batch(
            &[],
            ResearchTrack::Common,
            (C::B1, C::B1),
            &ValidationRules::baseline(),
            0,
            &|| Ok(())
        )
        .is_err()
    );
}

#[test]
fn empty_maximum_oversized_cancelled_and_shared_budget_batches_have_explicit_outcomes() {
    let rules = ValidationRules::baseline();
    let empty = batch(&[], ResearchTrack::Common, (C::B1, C::B0Historical));
    assert_eq!(empty.registered(), 0);
    assert_eq!(empty.purposes().len(), 5);
    assert!(
        empty
            .purposes()
            .values()
            .all(|p| p == &ValidationPairCounts::default())
    );
    let one = case(&[
        ResearchFeatureFamily::HistoricalConcept,
        ResearchFeatureFamily::States,
    ]);
    let f = Fixture::from_cases(ordered(vec![one; 128]), ResearchTrack::Common, true);
    let rows = f.bound_rows();
    let full = batch(&rows, ResearchTrack::Common, (C::B0Historical, C::B0Random));
    assert_eq!(full.registered(), 128);
    assert_eq!(full.purposes()[&P::TrainDiagnostic].registered, 128);
    let too_many: Vec<_> = (0..129).map(|_| f.bound_row(0)).collect();
    assert_eq!(
        summarize_validation_pair_batch(
            &too_many,
            ResearchTrack::Common,
            (C::B0Historical, C::B0Random),
            &rules,
            0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    for reserved in [usize::MAX, rules.maximum_frozen_bytes] {
        assert!(
            summarize_validation_pair_batch(
                &rows,
                ResearchTrack::Common,
                (C::B0Historical, C::B0Random),
                &rules,
                reserved,
                &|| Ok(())
            )
            .is_err()
        );
    }
    let calls = AtomicUsize::new(0);
    assert_eq!(
        summarize_validation_pair_batch(
            &rows,
            ResearchTrack::Common,
            (C::B0Historical, C::B0Random),
            &rules,
            0,
            &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == 4 {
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
        full.content_hash(),
        batch(&rows, ResearchTrack::Common, (C::B0Historical, C::B0Random)).content_hash()
    );
    let mut changed = rules;
    changed.batch_size = 129;
    assert!(
        summarize_validation_pair_batch(
            &[],
            ResearchTrack::Common,
            (C::B1, C::B0Historical),
            &changed,
            0,
            &|| Ok(())
        )
        .is_err()
    );
}
