//! Actual complete context consumer, reusing the already-created successful/failed source fixtures.
use dx::{
    application::{
        error::{AppError, Result},
        validation_planning_inventory::ValidationPlanningOutcome,
        validation_release_context::*,
        validation_release_requirements::ValidationReleaseRequirements,
    },
    domain::{
        error::DomainError,
        policy::content_hash,
        validation_calibration_support::ValidationCalibrationSupportStatus,
        validation_conclusions::{
            ValidationConclusionEvidence as Evidence, ValidationConclusionGateKind as Kind,
            ValidationConclusionReason, ValidationConclusionStatus,
            ValidationContextCondition as State, ValidationEngineeringRule,
            assess_validation_conclusions,
        },
        validation_rules::ValidationRules,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_complete(r: &ValidationReleaseRequirements<'_>, reserved: usize) {
    let before = content_hash(r).unwrap();
    let calls = AtomicUsize::new(0);
    let make = |prefix, held, check: &(dyn Fn() -> Result<()> + Sync)| {
        prepare_validation_release_context(r, prefix, held, check)
    };
    let context = make(r.reference_visits(), reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    assert!(std::ptr::eq(context.original(), r));
    let project_calls = AtomicUsize::new(0);
    let projection = context
        .conclusion_gates(context.reference_visits(), reserved, &|| {
            project_calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert!(std::ptr::eq(projection.context(), &context));
    assert_eq!(projection.gates().len(), context.gates().len());
    let conclusions = assess_validation_conclusions(
        &r.original().matrix().request().release,
        ValidationEngineeringRule::Complete,
        projection.gates(),
        projection.reference_visits(),
        reserved + projection.retained_bytes(),
        &|| Ok::<(), AppError>(()),
    )
    .unwrap();
    assert!(conclusions.physical_evidence_required());
    assert_eq!(
        conclusions.incremental().status,
        ValidationConclusionStatus::Blocked
    );
    // The context must not pretend that physical counts or parameter changes are numeric Test results.
    for kind in [
        Kind::EvaluationQuantity,
        Kind::EvaluationComputation,
        Kind::ProbabilityQuantity,
        Kind::ProbabilityComputation,
        Kind::TestReliability,
        Kind::Inference,
        Kind::FirstUse,
    ] {
        assert!(!projection.gates().iter().any(|g| g.kind == kind));
    }
    let find = |kind, key: &str| {
        let positions = projection
            .gates()
            .iter()
            .enumerate()
            .filter(|(_, g)| g.kind == kind && g.scope_id == key)
            .collect::<Vec<_>>();
        assert_eq!(positions.len(), 1);
        positions[0]
    };
    for s in r.sources() {
        let i = s.source_index;
        let original = &r.original().matrix().sources().original().sources()[i];
        let (_, source_gate) = find(Kind::SourceEligibility, &format!("source-{i}"));
        assert_eq!(source_gate.required, s.release_required);
        let source_gaps = &r.original().matrix().sources().sources()[i].gaps;
        match &source_gate.evidence {
            Evidence::Context { state, reasons, .. }
            | Evidence::Unavailable { state, reasons, .. } => {
                assert_eq!(*state == State::Met, source_gaps.is_empty());
                assert_eq!(reasons.len(), source_gaps.len());
            }
            _ => panic!("source capability evidence lost"),
        }
        let (_, rolling) = find(Kind::RollingIsolation, &format!("source-{i}"));
        assert!(rolling.required);
        let Evidence::Context { state, reasons, .. } = &rolling.evidence else {
            panic!("rolling audit lost")
        };
        let gaps = &r.original().matrix().rolling_sources()[i].gaps;
        assert_eq!(*state == State::Met, gaps.is_empty());
        assert_eq!(reasons.len(), gaps.len());
        for (position, component) in s.components.iter().enumerate() {
            let key = format!("source-{i}-component-{position}");
            let (mi, model) = find(Kind::ModelReadiness, &key);
            let (ci, calibration) = find(Kind::CalibrationSupport, &key);
            assert_eq!(model.required, component.model_required);
            assert_eq!(calibration.required, component.calibration_required);
            match original.outcome {
                ValidationPlanningOutcome::Failed(failure) => {
                    let expected = if failure.job().state == "cancelled" {
                        State::Cancelled
                    } else {
                        State::Failed
                    };
                    for (index, gate) in [(mi, model), (ci, calibration)] {
                        let Evidence::Unavailable {
                            state,
                            original_hash,
                            reasons,
                        } = &gate.evidence
                        else {
                            panic!("failed source lost")
                        };
                        assert_eq!(*state, expected);
                        assert_eq!(*original_hash, failure.content_hash());
                        assert!(
                            !reasons.is_empty()
                                && !conclusions.assessments()[index].reasons.is_empty()
                        );
                    }
                    if calibration.required {
                        assert!(
                            conclusions
                                .calibration()
                                .blocking_gate_indices
                                .contains(&ci)
                        );
                    }
                }
                ValidationPlanningOutcome::Published(_) => {
                    let actual = r
                        .original()
                        .calibrations()
                        .iter()
                        .find(|c| c.source_index == i && c.component == component.component)
                        .unwrap();
                    let Evidence::CapturedCalibration { original } = &calibration.evidence else {
                        panic!("actual calibration lost")
                    };
                    assert!(std::ptr::eq(*original, actual.original.rule()));
                    assert_eq!(
                        original.numeric_fit_hash(),
                        actual.original.numeric_fit_hash()
                    );
                    assert!(std::ptr::eq(
                        original.assessment(),
                        actual.original.assessment()
                    ));
                    assert_eq!(
                        conclusions.assessments()[ci].reasons.is_empty(),
                        actual.original.assessment().status
                            != ValidationCalibrationSupportStatus::Insufficient
                    );
                    assert!(conclusions.assessments()[ci].reasons.iter().all(
                        |reason| *reason == ValidationConclusionReason::CalibrationUnsupported
                    ));
                    let gaps = r.original().matrix().sources().sources()[i]
                        .models
                        .as_ref()
                        .unwrap()
                        .iter()
                        .flat_map(|m| &m.components)
                        .find(|m| m.component == component.component)
                        .unwrap();
                    let Evidence::Context { state, reasons, .. } = &model.evidence else {
                        panic!("actual model lost")
                    };
                    assert_eq!(*state == State::Met, gaps.model_ready);
                    assert_eq!(reasons.len(), gaps.gaps.len());
                }
            }
        }
    }
    for (i, scope) in r.original().matrix().scopes().iter().enumerate() {
        let (_, gate) = find(Kind::RequiredScenarios, &format!("scope-{i}"));
        assert_eq!(gate.required, r.scopes()[i].required);
        for (position, bucket) in scope.buckets.iter().enumerate() {
            let (_, gate) = find(
                Kind::RequiredStrata,
                &format!("scope-{i}-stratum-{position}"),
            );
            assert_eq!(
                gate.required,
                r.scopes()[i].required && bucket.required.is_some()
            );
            let Evidence::Context { state, reasons, .. } = &gate.evidence else {
                panic!("stratum lost")
            };
            assert_eq!(*state == State::Met, bucket.gaps.is_empty());
            assert_eq!(reasons.len(), bucket.gaps.len());
        }
        if scope.original.no_alternative_selected {
            for (position, component) in r.scopes()[i].components.iter().enumerate() {
                for (kind, required) in [
                    (Kind::ModelReadiness, component.model_required),
                    (Kind::CalibrationSupport, component.calibration_required),
                ] {
                    let (index, gate) = find(kind, &format!("scope-{i}-component-{position}"));
                    assert_eq!(gate.required, required);
                    assert!(matches!(
                        gate.evidence,
                        Evidence::Unavailable {
                            state: State::Unselected,
                            ..
                        }
                    ));
                    assert!(!conclusions.assessments()[index].reasons.is_empty());
                    if kind == Kind::CalibrationSupport && required {
                        assert!(
                            conclusions
                                .calibration()
                                .blocking_gate_indices
                                .contains(&index)
                        );
                    }
                }
            }
            for (position, _) in r
                .original()
                .matrix()
                .request()
                .release
                .required_strata
                .iter()
                .enumerate()
            {
                find(
                    Kind::RequiredStrata,
                    &format!("scope-{i}-missing-stratum-{position}"),
                );
            }
        }
    }
    for i in 0..r.original().matrix().scenarios().len() {
        let (_, gate) = find(Kind::RequiredScenarios, &format!("scenario-{i}"));
        assert_eq!(gate.required, r.scopes()[i + 1].required);
        let Evidence::Context { reasons, .. } = &gate.evidence else {
            panic!("scenario lost")
        };
        assert_eq!(
            reasons.len(),
            r.original().matrix().scenarios()[i].original.reasons.len()
        );
    }
    let (index, graph) = find(Kind::SourceEligibility, "complete-dependencies");
    assert!(graph.required);
    let Evidence::Context { state, .. } = graph.evidence else {
        panic!("complete graph lost")
    };
    assert_eq!(
        state == State::Met,
        r.original()
            .matrix()
            .strata()
            .dependency_graph_hash()
            .is_some()
    );
    if state != State::Met {
        assert!(
            conclusions
                .incremental()
                .blocking_gate_indices
                .contains(&index)
        );
    }
    let (_, pair) = find(Kind::CommonPair, "protocol-track");
    let Evidence::Context { state, .. } = pair.evidence else {
        panic!("track lost")
    };
    assert_eq!(
        state == State::Met,
        r.original().matrix().common_pair_applicable()
    );
    assert_eq!(
        projection
            .gates()
            .iter()
            .filter(|g| g.kind == Kind::SensitivityCoverage)
            .count(),
        3
    );
    drop(conclusions);
    drop(projection);
    let again = make(
        context.reference_visits(),
        reserved + context.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&context).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    drop(again);
    for (projection, count) in [
        (false, calls.load(Ordering::SeqCst)),
        (true, project_calls.load(Ordering::SeqCst)),
    ] {
        for at in [0, count / 2, count - 1] {
            let checks = AtomicUsize::new(0);
            let check = || {
                if checks.fetch_add(1, Ordering::SeqCst) >= at {
                    Err(DomainError::new("cancelled", "actual_context", "cancelled").into())
                } else {
                    Ok(())
                }
            };
            let error = if projection {
                context
                    .conclusion_gates(context.reference_visits(), reserved, &check)
                    .unwrap_err()
            } else {
                make(r.reference_visits(), reserved, &check).unwrap_err()
            };
            assert_eq!(error.code(), "cancelled");
        }
    }
    assert!(make(r.reference_visits() - 1, reserved, &|| Ok(())).is_err());
    assert!(
        context
            .conclusion_gates(context.reference_visits() - 1, reserved, &|| Ok(()))
            .is_err()
    );
    for (visits, held) in [
        (context.reference_visits(), usize::MAX),
        (ValidationRules::baseline().maximum_visits, reserved),
    ] {
        assert_eq!(
            make(visits, held, &|| Ok(())).unwrap_err().code(),
            "capacity_exceeded"
        );
        assert_eq!(
            context
                .conclusion_gates(visits, held, &|| Ok(()))
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    assert_eq!(content_hash(r).unwrap(), before);
}
