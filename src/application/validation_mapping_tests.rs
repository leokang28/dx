//! Actual synthetic computations for projection; physical provenance stays in the existing PG tests.
use super::*;
use crate::{
    application::{
        error::AppError,
        validation_calibration::tests::{fixture, original_fit},
        validation_cohorts::tests::{common, detector, no_event},
        validation_row::tests::Fixture,
    },
    domain::{
        comparison_detection::tests::Data,
        comparison_scaling::tests::value,
        comparison_statistics::tests::label,
        comparison_trigger::ComparisonTriggerState,
        error::DomainError,
        research_request::ResearchTrack,
        validation_pav::{ValidationPavFit, fit_validation_pav},
    },
};
use ValidationComponent as C;
use ValidationEvaluationPurpose as P;
use std::sync::atomic::{AtomicUsize, Ordering};

fn project<'a>(
    rows: &'a [ValidationEvaluationRow],
    component: C,
    fit: &ValidationPavFit,
) -> MappedRows<'a> {
    let rules = ValidationRules::baseline();
    let mapping = ValidationPavMap::new(fit, &rules, 0, &|| Ok::<(), AppError>(())).unwrap();
    map_rows(rows, component, &mapping, &rules, 0, &|| Ok(())).unwrap()
}
fn cancelled() -> AppError {
    DomainError::new("cancelled", "synthetic-validation", "cancelled").into()
}

pub(crate) fn original_projection<'a>(
    rows: &'a [ValidationEvaluationRow],
    component: C,
    fit: &ValidationPavFit,
) -> Vec<ValidationCalibratedRow<'a>> {
    project(rows, component, fit).rows
}

#[test]
fn complete_original_rows_keep_all_components_purposes_model_roots_and_missing_decisions() {
    let rows = fixture().bound_rows();
    let before = content_hash(&rows).unwrap();
    for component in C::ALL {
        let fit = original_fit(fixture(), ResearchTrack::Common, component);
        let mut count = 0;
        for chunk in rows.chunks(128) {
            let mapped = project(chunk, component, &fit);
            for (original, result) in chunk.iter().zip(&mapped.rows) {
                assert!(std::ptr::eq(result.original(), original));
                assert_eq!(result.component(), component);
                assert_eq!(result.original_row_hash, original.content_hash());
                let selected = original.component(component);
                assert_eq!(
                    result.original_model_row_hash,
                    selected.model().content_hash()
                );
                assert_eq!(result.decision(), selected.score());
                assert_eq!(result.mapped().is_some(), selected.score().score.is_some());
                assert_eq!(result.fit_status(), fit.status());
                if let Some(numeric) = result.mapped() {
                    assert_eq!(
                        numeric.original_score,
                        selected.score().score.as_ref().unwrap().as_str()
                    );
                }
                count += 1;
            }
        }
        assert_eq!(count, 132);
    }
    let fit = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    let result = project(&rows[..128], C::B0Historical, &fit);
    for (index, purpose) in [
        (0, P::TrainDiagnostic),
        (32, P::TuneDiagnostic),
        (41, P::CalibrationFit),
        (51, P::TestEvaluation),
        (46, P::OutsideRegisteredIntervals),
    ] {
        assert_eq!(result.rows[index].purpose(), purpose);
        assert_eq!(
            result.rows[index].scope(),
            ValidationEvaluationScope::CommonCohort
        );
    }
    // 40 positive / 81 eligible original Calibration observations, quantized once.
    assert_eq!(result.rows[51].probability(), Some("0.493827160494"));
    assert_eq!(content_hash(&rows).unwrap(), before);
}

#[test]
fn unknown_labels_and_non_triggers_do_not_filter_available_scores_or_erase_missing_causes() {
    let rows = fixture().bound_rows();
    let fit = original_fit(fixture(), ResearchTrack::Common, C::B0Historical);
    let result = project(&rows[..52], C::B0Historical, &fit);
    for index in [41, 43, 50, 51] {
        assert_eq!(
            result.rows[index].decision().state,
            ComparisonTriggerState::NotTriggered
        );
        assert_eq!(result.rows[index].probability(), Some("0.493827160494"));
    }
    for index in [43, 50] {
        assert!(
            !ValidationComponentObservation::new(&rows[index], C::B0Historical).event_eligible()
        );
    }
    let fit = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let result = project(&rows[..52], C::B1, &fit);
    assert_eq!(fit.status(), ValidationPavStatus::Fitted);
    assert!(result.rows[42].decision().error.is_some());
    for index in [42, 44, 49] {
        assert!(result.rows[index].decision().unknown_reason.is_some());
        assert!(result.rows[index].mapped().is_none());
        assert!(result.rows[index].probability().is_none());
        assert_eq!(result.rows[index].fit_status(), ValidationPavStatus::Fitted);
    }
}

#[test]
fn unavailable_calibration_and_missing_prediction_are_independent_without_defaults() {
    let rules = ValidationRules::baseline();
    for f in [common(), no_event()] {
        let rows = f.bound_rows();
        let fit = original_fit(f, ResearchTrack::Common, C::B1);
        let empty =
            fit_validation_pav::<AppError>(rows[0].policy(), &[], &rules, 0, &|| Ok(())).unwrap();
        for fit in [&fit, &empty] {
            assert_ne!(fit.status(), ValidationPavStatus::Fitted);
            let result = project(&rows, C::B1, fit);
            for row in &result.rows {
                assert!(row.probability().is_none());
                assert_eq!(row.fit_status(), fit.status());
                assert_eq!(row.mapped().is_some(), row.decision().score.is_some());
            }
            assert!(result.rows[42].decision().error.is_some());
            assert!(result.rows[42].mapped().is_none());
            assert!(result.rows[51].mapped().is_some());
        }
    }
}

#[test]
fn detector_projection_keeps_original_conditional_scope_and_complete_order() {
    let rows = detector().bound_rows();
    let fit = original_fit(detector(), ResearchTrack::Detector, C::B0Historical);
    let result = project(&rows, C::B0Historical, &fit);
    assert_eq!(result.rows.len(), rows.len());
    for (original, row) in rows.iter().zip(result.rows) {
        assert!(std::ptr::eq(original, row.original()));
        assert_eq!(row.scope(), ValidationEvaluationScope::DetectorConditional);
        assert_eq!(row.decision(), original.component(C::B0Historical).score());
    }
}

#[test]
fn changed_test_labels_and_scores_use_the_same_frozen_fit_and_keep_other_predictions() {
    let fit = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let before_fit = content_hash(&fit).unwrap();
    let policy = fit.original_policy().clone();
    let frozen = Data::with_policy(
        fixture().cases.clone(),
        ResearchTrack::Common,
        policy.clone(),
    );
    let original_rows = fixture().bound_rows();
    let before = project(&original_rows[..52], C::B1, &fit);
    let mut cases = fixture().cases.clone();
    label(&mut cases[51], "999");
    value(&mut cases[51], 0, "999");
    let predictions = frozen.render_cases(&cases, &policy);
    let changed = Fixture::from_predictions(cases, ResearchTrack::Common, policy, predictions);
    let changed_rows = changed.bound_rows();
    let after = project(&changed_rows[..52], C::B1, &fit);
    assert_ne!(
        before.rows[51].decision().score,
        after.rows[51].decision().score
    );
    assert_eq!(
        before.rows[51].mapped().unwrap().mapping_hash,
        after.rows[51].mapped().unwrap().mapping_hash
    );
    for index in 0..51 {
        assert_eq!(before.rows[index].mapped(), after.rows[index].mapped());
    }
    assert_eq!(content_hash(&fit).unwrap(), before_fit);
}

#[test]
fn wrong_original_target_policy_and_oversized_pages_are_rejected() {
    let rows = common().bound_rows();
    let fit = original_fit(no_event(), ResearchTrack::Common, C::B1);
    let rules = ValidationRules::baseline();
    let mapping = ValidationPavMap::new(&fit, &rules, 0, &|| Ok::<(), AppError>(())).unwrap();
    assert!(map_rows(&rows, C::B1, &mapping, &rules, 0, &|| Ok(())).is_err());
    let rows = fixture().bound_rows();
    let fit = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let mapping = ValidationPavMap::new(&fit, &rules, 0, &|| Ok::<(), AppError>(())).unwrap();
    assert!(map_rows(&rows, C::B1, &mapping, &rules, 0, &|| Ok(())).is_err());
}

#[test]
fn all_small_page_cancellation_points_and_exact_joint_capacity_leave_originals_unchanged() {
    let rows = vec![fixture().bound_row(42), fixture().bound_row(51)];
    let fit = original_fit(fixture(), ResearchTrack::Common, C::B1);
    let before = content_hash(&(&rows, &fit)).unwrap();
    let rules = ValidationRules::baseline();
    let mapping = ValidationPavMap::new(&fit, &rules, 0, &|| Ok::<(), AppError>(())).unwrap();
    let calls = AtomicUsize::new(0);
    let expected = map_rows(&rows, C::B1, &mapping, &rules, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    for fail_at in 0..calls.load(Ordering::SeqCst) {
        let call = AtomicUsize::new(0);
        assert_eq!(
            map_rows(&rows, C::B1, &mapping, &rules, 0, &|| {
                if call.fetch_add(1, Ordering::SeqCst) == fail_at {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "cancelled"
        );
    }
    let mut low = 0;
    let mut high = rules.maximum_frozen_bytes;
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        if map_rows(&rows, C::B1, &mapping, &rules, mid, &|| Ok(())).is_ok() {
            low = mid;
        } else {
            high = mid;
        }
    }
    assert!(low > 0);
    assert!(map_rows(&rows, C::B1, &mapping, &rules, low + 1, &|| Ok(())).is_err());
    assert_eq!(
        serde_json::to_vec(&map_rows(&rows, C::B1, &mapping, &rules, low, &|| Ok(())).unwrap())
            .unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
    assert_eq!(content_hash(&(&rows, &fit)).unwrap(), before);
}
