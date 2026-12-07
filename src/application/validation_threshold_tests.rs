use super::*;
use crate::{
    application::{
        error::AppError,
        validation_row::tests::{Fixture, fixture},
    },
    domain::{
        comparison_rules::{ComparisonRules, ComparisonThreshold},
        comparison_trigger::{ComparisonTriggerPrediction, ComparisonTriggerUnknown},
        comparison_tuning::tests::dataset,
        research_request::{ResearchComparison, ResearchTrack},
    },
};
use rust_decimal::Decimal;
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicUsize, Ordering},
};

fn rule(row: &ValidationEvaluationRow) -> ValidationThresholdRule {
    ValidationThresholdRule::new(
        row.policy(),
        &ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: "0".into(),
        },
        &ComparisonRules::baseline(),
    )
    .unwrap()
}

#[test]
fn full_original_rows_all_eight_components_and_five_purposes_survive_projection() {
    let rows = fixture().bound_rows();
    let before = serde_json::to_vec(&rows).unwrap();
    let (output, visits) =
        project_rows(&rows, &rule(&rows[0]), 11, before.len(), &|| Ok(())).unwrap();
    assert_eq!(output.len(), 47);
    assert!(visits > 11);
    let mut changed = 0;
    let mut unknown = 0;
    let mut failures = 0;
    let mut purposes = BTreeSet::new();
    for (actual, original) in output.iter().zip(&rows) {
        assert!(std::ptr::eq(actual.original(), original));
        purposes.insert(original.original().isolation.stage);
        for c in ValidationComponent::ALL {
            let new = actual.component(c);
            let old = original.component(c);
            assert!(std::ptr::eq(new.original().model(), old.model()));
            assert!(std::ptr::eq(new.original().score(), old.score()));
            let expected = match old.score().score.as_deref() {
                Some(s) if s.parse::<Decimal>().unwrap() >= Decimal::ZERO => {
                    ComparisonTriggerState::Triggered
                }
                Some(_) => ComparisonTriggerState::NotTriggered,
                None => {
                    unknown += 1;
                    ComparisonTriggerState::Unknown
                }
            };
            assert_eq!(new.state(), expected);
            changed += usize::from(new.state() != old.score().state);
            failures += usize::from(old.score().error.is_some());
        }
    }
    assert_eq!(purposes.len(), 5);
    assert!(changed > 0 && unknown > 0 && failures > 0);
    assert_eq!(serde_json::to_vec(&rows).unwrap(), before);
}

#[test]
fn unselected_models_do_not_borrow_any_available_candidate_score() {
    let f = Fixture::from_cases(dataset(0), ResearchTrack::Common, true);
    let rows = f.bound_rows();
    let (output, _) = project_rows(&rows, &rule(&rows[0]), 0, 0, &|| Ok(())).unwrap();
    let mut witnessed = 0;
    for row in output {
        for c in ValidationComponent::ALL {
            let item = row.component(c);
            let old = item.original();
            if old.score().unknown_reason == Some(ComparisonTriggerUnknown::ModelNotSelected) {
                assert_eq!(item.state(), ComparisonTriggerState::Unknown);
                let ComparisonTriggerPrediction::Linear {
                    prediction,
                    selected_penalty,
                    ..
                } = old.model().prediction()
                else {
                    panic!("linear selection")
                };
                assert!(selected_penalty.is_none());
                witnessed += usize::from(prediction.scores.iter().any(|s| s.value.is_some()));
            }
        }
    }
    assert!(witnessed > 0);
}

#[test]
fn detector_without_event_keeps_original_scope_and_not_applicable_outcomes() {
    let f = Fixture::from_cases(dataset(2), ResearchTrack::Detector, false);
    let rows = f.bound_rows();
    let before = serde_json::to_vec(&rows).unwrap();
    let (output, _) = project_rows(&rows, &rule(&rows[0]), 0, before.len(), &|| Ok(())).unwrap();
    for row in output {
        for c in ValidationComponent::ALL {
            let component = row.component(c);
            assert_eq!(
                component.original().model().track(),
                ResearchTrack::Detector
            );
            assert_eq!(
                component.original().model().outcome().state,
                crate::domain::comparison_trigger::ComparisonOutcomeEventState::NotApplicable
            );
        }
    }
    assert_eq!(serde_json::to_vec(&rows).unwrap(), before);
}

#[test]
fn shared_byte_visit_limits_order_and_each_cancellation_keep_all_original_rows() {
    let mut rows: Vec<_> = (0..3).map(|i| fixture().bound_row(i)).collect();
    let r = rule(&rows[0]);
    let before = serde_json::to_vec(&rows).unwrap();
    let calls = AtomicUsize::new(0);
    let (_, visits) = project_rows(&rows, &r, 0, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let limit = ValidationRules::baseline().maximum_visits;
    assert!(project_rows(&rows, &r, limit - visits, 0, &|| Ok(())).is_ok());
    assert_eq!(
        project_rows(&rows, &r, limit - visits + 1, 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert!(project_rows(&rows, &r, usize::MAX, 0, &|| Ok(())).is_err());
    let boundary = ValidationRules::baseline().maximum_frozen_bytes - rows.len() * 128 - SCRATCH;
    assert!(project_rows(&rows, &r, 0, boundary, &|| Ok(())).is_ok());
    assert_eq!(
        project_rows(&rows, &r, 0, boundary + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert!(project_rows(&rows, &r, 0, usize::MAX, &|| Ok(())).is_err());
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            project_rows(&rows, &r, 0, 0, &|| {
                if at.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    assert_eq!(serde_json::to_vec(&rows).unwrap(), before);
    rows.swap(1, 2);
    assert!(project_rows(&rows, &r, 0, 0, &|| Ok(())).is_err());
    assert!(project_rows(&[], &r, 0, 0, &|| Ok(())).is_err());
    let oversized: Vec<_> = (0..129).map(|_| fixture().bound_row(0)).collect();
    assert!(project_rows(&oversized, &r, 0, 0, &|| Ok(())).is_err());
    let different =
        rule(&Fixture::from_cases(dataset(1), ResearchTrack::Common, false).bound_row(0));
    assert!(project_rows(&rows[..1], &different, 0, 0, &|| Ok(())).is_err());
}

// Reuse the real projection in sibling scalar tests; this does not grant page/source authority.
pub(crate) fn project_for_test<'a>(
    rows: &'a [ValidationEvaluationRow],
    rule: &ValidationThresholdRule,
) -> Vec<ValidationThresholdRow<'a>> {
    project_rows(rows, rule, 0, 0, &|| Ok(())).unwrap().0
}
