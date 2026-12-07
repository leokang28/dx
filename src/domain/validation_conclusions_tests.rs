//! Composition over real rule outputs. No database or self-declared physical qualification.
use super::*;
use crate::domain::{
    validation_calibration_support::tests::fit,
    validation_holdout::{
        ValidationHoldoutAction, assess_validation_holdout_rules, tests::fixture,
    },
    validation_release_inference::tests::with_conclusion_fixture,
    validation_reliability::{ValidationReliabilityAccumulator, ValidationReliabilityMetrics},
};
use ValidationConclusionEvidence as Ev;
use ValidationConclusionGateKind as K;
use ValidationConclusionStatus::{Blocked, ConditionsMet, NotApplicable};
use ValidationContextCondition as S;
use std::sync::atomic::{AtomicUsize, Ordering};

const ROOT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
fn ok() -> Result<()> {
    Ok(())
}
fn error() -> DomainError {
    DomainError::new(
        "original_failure",
        "original_scope",
        "complete original failure",
    )
}
fn quantity(
    c: &ValidationReleaseConditions,
    samples: usize,
) -> ValidationEvaluationQuantityAssessment {
    let event = !matches!(c.event, ValidationEventDefinition::NotApplicable {});
    assess_validation_evaluation_quantities(
        &super::super::validation_release_quantities::ValidationEvaluationQuantityFacts {
            population: 100,
            unknown_labels: 10,
            missing_predictions: 10,
            eligible_samples: samples,
            combined_groups: 20.min(samples),
            largest_group_samples: (samples != 0).then_some(samples.div_ceil(20)),
            positive_samples: event.then_some(samples / 2),
            negative_samples: event.then_some(samples - samples / 2),
        },
        c,
        &ValidationRules::baseline(),
        0,
        0,
        &ok,
    )
    .unwrap()
}
fn reliability(event: bool, bad: bool) -> ValidationReliabilityMetrics {
    let mut acc =
        ValidationReliabilityAccumulator::new(event, &ValidationRules::baseline()).unwrap();
    for i in 0..80 {
        acc.observe(
            i,
            event.then_some(if bad {
                "1"
            } else if i % 2 == 0 {
                "0"
            } else {
                "1"
            }),
            event.then_some(i % 2 != 0),
            event,
            &ok,
        )
        .unwrap();
    }
    acc.finish().unwrap()
}
fn context(kind: K, state: S, reasons: &[DomainError]) -> ValidationConclusionGate<'_> {
    ValidationConclusionGate {
        kind,
        scope_id: "original-main",
        required: true,
        evidence: Ev::Context {
            state,
            original_hash: ROOT,
            reasons,
        },
    }
}
fn with_gates(
    event: bool,
    extra_required: bool,
    run: impl FnOnce(&ValidationReleaseConditions, Vec<ValidationConclusionGate<'_>>),
) {
    with_conclusion_fixture(event, extra_required, |c, inference| {
        let q = quantity(c, 80);
        let fit = fit(if event { 80 } else { 0 }, 40, event);
        let support = assess_calibration_support(
            &fit,
            if event { 20 } else { 0 },
            &c.calibration,
            &ValidationRules::baseline(),
        )
        .unwrap();
        let metrics = reliability(event, false);
        let ece = assess_validation_ece_gate(&metrics, c, &ValidationRules::baseline(), 0, 0, &ok)
            .unwrap();
        let first = assess_validation_holdout_rules(
            &fixture(),
            ValidationHoldoutAction::FirstEvaluation,
            0,
            0,
            &ok,
        )
        .unwrap();
        let mut gates: Vec<_> = K::ALL
            .into_iter()
            .filter(|k| k.context())
            .map(|k| context(k, S::Met, &[]))
            .collect();
        for (kind, evidence) in [
            (K::EvaluationQuantity, Ev::Quantities { original: &q }),
            (K::ProbabilityQuantity, Ev::Quantities { original: &q }),
            (
                K::CalibrationSupport,
                Ev::Calibration {
                    fit: &fit,
                    original: &support,
                },
            ),
            (K::TestReliability, Ev::Reliability { original: &ece }),
            (
                K::Inference,
                Ev::Inference {
                    original: inference,
                },
            ),
            (K::FirstUse, Ev::FirstUse { original: &first }),
        ] {
            gates.push(ValidationConclusionGate {
                kind,
                scope_id: "original-main",
                required: true,
                evidence,
            });
        }
        run(c, gates);
    });
}
fn prior(gates: &[ValidationConclusionGate<'_>]) -> usize {
    gates
        .iter()
        .map(|g| evidence::visits(&g.evidence))
        .max()
        .unwrap_or(0)
}
fn assess<'a>(
    c: &ValidationReleaseConditions,
    gates: &'a [ValidationConclusionGate<'a>],
) -> ValidationConclusions<'a> {
    assess_validation_conclusions(
        c,
        ValidationEngineeringRule::Complete,
        gates,
        prior(gates),
        0,
        &ok,
    )
    .unwrap()
}
fn states(p: &ValidationConclusions<'_>) -> [ValidationConclusionStatus; 4] {
    [
        p.evaluation().status,
        p.calibration().status,
        p.incremental().status,
        p.probability().status,
    ]
}
fn replace<'a>(
    gates: &mut [ValidationConclusionGate<'a>],
    kind: K,
    value: ValidationConclusionEvidence<'a>,
) {
    gates.iter_mut().find(|g| g.kind == kind).unwrap().evidence = value;
}

#[test]
fn complete_math_conditions_keep_extra_negative_results_without_granting_physical_release() {
    with_gates(true, false, |c, gates| {
        let result = assess(c, &gates);
        assert!(result.engineering_complete());
        assert_eq!(states(&result), [ConditionsMet; 4]);
        assert!(result.physical_evidence_required());
        assert_eq!(result.gates().len(), 15);
        let infer = result
            .assessments()
            .iter()
            .find(|a| gates[a.gate_index].kind == K::Inference)
            .unwrap();
        assert_eq!(
            infer.reasons,
            [
                ValidationConclusionReason::Inference {
                    hypothesis_index: 1,
                    required: false,
                    gap: ValidationInferenceGap::OriginalPairedResultUnavailable
                },
                ValidationConclusionReason::Inference {
                    hypothesis_index: 1,
                    required: false,
                    gap: ValidationInferenceGap::HolmNotComputable
                },
            ]
        );
        let json = serde_json::to_value(&result).unwrap();
        assert!(json.to_string().contains("historical source unavailable"));
        assert!(!json.to_string().contains("\"published\""));
        assert_eq!(result.content_hash(), assess(c, &gates).content_hash());
        let mut equivalent = c.clone();
        equivalent.maximum_unknown_label_ratio = "0.1".into();
        equivalent.maximum_calibration_error = "0.050000".into();
        assert_eq!(
            result.content_hash(),
            assess(&equivalent, &gates).content_hash()
        );
    });
}

#[test]
fn each_context_failure_keeps_its_original_state_and_blocks_only_dependent_conclusions() {
    with_gates(true, false, |c, gates| {
        let errors = [
            error(),
            DomainError::new("second_failure", "other_scope", "independent second reason"),
        ];
        let mut gates = gates;
        for (kind, expected) in [
            (
                K::EvaluationComputation,
                [Blocked, ConditionsMet, Blocked, Blocked],
            ),
            (
                K::ProbabilityComputation,
                [ConditionsMet, ConditionsMet, ConditionsMet, Blocked],
            ),
            (
                K::SourceEligibility,
                [ConditionsMet, ConditionsMet, Blocked, Blocked],
            ),
            (
                K::ModelReadiness,
                [ConditionsMet, ConditionsMet, Blocked, Blocked],
            ),
            (
                K::CommonPair,
                [ConditionsMet, ConditionsMet, Blocked, Blocked],
            ),
            (
                K::RollingIsolation,
                [ConditionsMet, ConditionsMet, Blocked, Blocked],
            ),
            (
                K::RequiredScenarios,
                [ConditionsMet, ConditionsMet, Blocked, Blocked],
            ),
            (
                K::RequiredStrata,
                [ConditionsMet, ConditionsMet, Blocked, Blocked],
            ),
            (
                K::SensitivityCoverage,
                [ConditionsMet, ConditionsMet, Blocked, Blocked],
            ),
        ] {
            for state in [
                S::Unknown,
                S::Insufficient,
                S::Failed,
                S::Cancelled,
                S::Unsupported,
                S::NotMet,
                S::Unselected,
                S::Exploratory,
                S::DetectorConditional,
            ] {
                replace(
                    &mut gates,
                    kind,
                    Ev::Context {
                        state,
                        original_hash: ROOT,
                        reasons: &errors,
                    },
                );
                let result = assess(c, &gates);
                assert!(result.engineering_complete());
                assert_eq!(states(&result), expected, "{kind:?}/{state:?}");
                let index = gates.iter().position(|g| g.kind == kind).unwrap();
                assert_eq!(
                    result.assessments()[index].reasons,
                    [ValidationConclusionReason::Context { state }]
                );
                assert!(
                    serde_json::to_string(&result)
                        .unwrap()
                        .contains("independent second reason")
                );
            }
            replace(
                &mut gates,
                kind,
                Ev::Context {
                    state: S::Met,
                    original_hash: ROOT,
                    reasons: &[],
                },
            );
        }
    });
}

#[test]
fn every_missing_required_kind_and_empty_inventory_block_without_vacuous_success() {
    with_gates(true, false, |c, mut gates| {
        for kind in K::ALL {
            let i = gates.iter().position(|g| g.kind == kind).unwrap();
            gates[i].required = false;
            let result = assess(c, &gates);
            assert_eq!(result.probability().status, Blocked, "{kind:?}");
            assert_eq!(result.probability().missing_required_kinds, [kind]);
            assert_eq!(result.gates().len(), 15);
            gates[i].required = true;
        }
        let result = assess(c, &[]);
        assert!(result.engineering_complete());
        assert_eq!(states(&result), [Blocked; 4]);
        assert_eq!(result.probability().missing_required_kinds, K::ALL);
    });
}

#[test]
fn no_event_is_not_applicable_even_when_engineering_fails_and_continuous_inference_is_supported() {
    with_gates(false, false, |c, mut gates| {
        gates.retain(|g| {
            !matches!(
                g.kind,
                K::CalibrationSupport
                    | K::ProbabilityQuantity
                    | K::ProbabilityComputation
                    | K::TestReliability
            )
        });
        assert_eq!(
            states(&assess(c, &gates)),
            [ConditionsMet, NotApplicable, ConditionsMet, NotApplicable]
        );
        let original = error();
        for engineering in [
            ValidationEngineeringRule::Incomplete {
                original: &original,
            },
            ValidationEngineeringRule::Failed {
                original: &original,
            },
            ValidationEngineeringRule::Cancelled {
                original: &original,
            },
        ] {
            let result =
                assess_validation_conclusions(c, engineering, &gates, prior(&gates), 0, &ok)
                    .unwrap();
            assert!(!result.engineering_complete());
            assert_eq!(
                states(&result),
                [Blocked, NotApplicable, Blocked, NotApplicable]
            );
            assert!(result.evaluation().engineering_blocked);
            assert!(!result.calibration().engineering_blocked);
            assert!(
                serde_json::to_string(&result)
                    .unwrap()
                    .contains("complete original failure")
            );
        }
    });
}

#[test]
fn simultaneous_quantity_calibration_reliability_exposure_and_source_gaps_all_survive() {
    with_gates(true, true, |c, gates| {
        let q = quantity(c, 10);
        let fit = fit(80, 80, true);
        let support =
            assess_calibration_support(&fit, 20, &c.calibration, &ValidationRules::baseline())
                .unwrap();
        let metrics = reliability(true, true);
        let ece = assess_validation_ece_gate(&metrics, c, &ValidationRules::baseline(), 0, 0, &ok)
            .unwrap();
        let mut first_facts = fixture();
        first_facts.history = None;
        let first = assess_validation_holdout_rules(
            &first_facts,
            ValidationHoldoutAction::FirstEvaluation,
            0,
            0,
            &ok,
        )
        .unwrap();
        let errors = [error()];
        let mut gates = gates;
        replace(
            &mut gates,
            K::EvaluationQuantity,
            Ev::Quantities { original: &q },
        );
        replace(
            &mut gates,
            K::CalibrationSupport,
            Ev::Calibration {
                fit: &fit,
                original: &support,
            },
        );
        replace(
            &mut gates,
            K::TestReliability,
            Ev::Reliability { original: &ece },
        );
        replace(&mut gates, K::FirstUse, Ev::FirstUse { original: &first });
        replace(
            &mut gates,
            K::SourceEligibility,
            Ev::Context {
                state: S::Failed,
                original_hash: ROOT,
                reasons: &errors,
            },
        );
        let result = assess(c, &gates);
        assert!(result.engineering_complete());
        assert_eq!(states(&result), [Blocked; 4]);
        let blockers: BTreeSet<_> = result
            .probability()
            .blocking_gate_indices
            .iter()
            .map(|&i| gates[i].kind)
            .collect();
        assert_eq!(
            blockers,
            [
                K::EvaluationQuantity,
                K::CalibrationSupport,
                K::TestReliability,
                K::FirstUse,
                K::SourceEligibility,
                K::Inference
            ]
            .into()
        );
        let q_index = gates
            .iter()
            .position(|g| g.kind == K::EvaluationQuantity)
            .unwrap();
        assert_eq!(result.assessments()[q_index].reasons.len(), 4); // samples, groups and both classes
        let json = serde_json::to_string(&result).unwrap();
        for original in [
            "positive_only",
            "holdout_exposure_unknown",
            "complete original failure",
            "historical source unavailable",
        ] {
            assert!(json.contains(original), "{original}");
        }
    });
}

#[test]
fn required_extra_hypothesis_and_additional_required_scope_cannot_be_hidden_by_other_successes() {
    with_gates(true, true, |c, gates| {
        let result = assess(c, &gates);
        assert_eq!(
            states(&result),
            [ConditionsMet, ConditionsMet, Blocked, Blocked]
        );
        assert_eq!(result.incremental().blocking_gate_indices.len(), 1);
    });
    with_gates(true, false, |c, gates| {
        let errors = [error()];
        let mut gates = gates;
        let mut extra = context(K::RequiredScenarios, S::Unselected, &errors);
        extra.scope_id = "additional-original-scenario";
        extra.required = false;
        gates.push(extra);
        let optional = assess(c, &gates);
        assert_eq!(states(&optional), [ConditionsMet; 4]);
        assert_eq!(
            optional.assessments().last().unwrap().reasons,
            [ValidationConclusionReason::Context {
                state: S::Unselected
            }]
        );
        let old_hash = optional.content_hash().to_owned();
        drop(optional);
        gates.last_mut().unwrap().required = true;
        let required = assess(c, &gates);
        assert_eq!(
            states(&required),
            [ConditionsMet, ConditionsMet, Blocked, Blocked]
        );
        assert_ne!(old_hash, required.content_hash());
    });
}

#[test]
fn wrong_evidence_duplicates_and_self_reported_numeric_success_are_rejected() {
    let c = crate::application::validation_release_binding::tests::fixture().0;
    let errors = [error()];
    for evidence in [
        Ev::Context {
            state: S::Met,
            original_hash: ROOT,
            reasons: &[],
        },
        Ev::Unavailable {
            state: S::Met,
            original_hash: ROOT,
            reasons: &[],
        },
    ] {
        let gates = [ValidationConclusionGate {
            kind: K::EvaluationQuantity,
            scope_id: "main",
            required: true,
            evidence,
        }];
        assert!(
            assess_validation_conclusions(
                &c,
                ValidationEngineeringRule::Complete,
                &gates,
                0,
                0,
                &ok
            )
            .is_err()
        );
    }
    for (state, hash, reasons) in [
        (S::Unknown, ROOT, &[][..]),
        (S::Met, ROOT, &errors[..]),
        (S::Unknown, "bad-hash", &errors[..]),
    ] {
        let gates = [ValidationConclusionGate {
            kind: K::SourceEligibility,
            scope_id: "main",
            required: true,
            evidence: Ev::Context {
                state,
                original_hash: hash,
                reasons,
            },
        }];
        assert!(
            assess_validation_conclusions(
                &c,
                ValidationEngineeringRule::Complete,
                &gates,
                0,
                0,
                &ok
            )
            .is_err()
        );
    }
    let gates = [
        context(K::SourceEligibility, S::Met, &[]),
        context(K::SourceEligibility, S::Met, &[]),
    ];
    assert_eq!(
        assess_validation_conclusions(&c, ValidationEngineeringRule::Complete, &gates, 0, 0, &ok)
            .unwrap_err()
            .field,
        "validation_conclusion_duplicate_gate"
    );
    let unavailable = [ValidationConclusionGate {
        kind: K::EvaluationQuantity,
        scope_id: "main",
        required: true,
        evidence: Ev::Unavailable {
            state: S::Failed,
            original_hash: ROOT,
            reasons: &errors,
        },
    }];
    assert_eq!(assess(&c, &unavailable).evaluation().status, Blocked);
}

#[test]
fn original_quantity_calibration_ece_and_inference_cannot_move_to_different_conditions() {
    with_gates(true, false, |c, gates| {
        for (kind, expected) in [
            (
                K::EvaluationQuantity,
                "validation_conclusion_quantity_conditions",
            ),
            (
                K::CalibrationSupport,
                "validation_conclusion_calibration_conditions",
            ),
            (
                K::TestReliability,
                "validation_conclusion_reliability_conditions",
            ),
            (K::Inference, "validation_conclusion_inference_conditions"),
        ] {
            let mut changed = c.clone();
            match kind {
                K::EvaluationQuantity => changed.maximum_unknown_label_ratio = "0.2".into(),
                K::CalibrationSupport => changed.calibration.minimum_samples = 81,
                K::TestReliability => changed.maximum_calibration_error = "0.04".into(),
                _ => changed.maximum_single_group_share = "0.3".into(),
            }
            let i = gates.iter().position(|g| g.kind == kind).unwrap();
            let slice = &gates[i..i + 1];
            let error = assess_validation_conclusions(
                &changed,
                ValidationEngineeringRule::Complete,
                slice,
                prior(slice),
                0,
                &ok,
            )
            .unwrap_err();
            assert_eq!(error.field, expected);
        }
    });
}

#[test]
fn original_calibration_event_threshold_cannot_move_to_another_declared_event() {
    with_gates(true, false, |c, gates| {
        let i = gates
            .iter()
            .position(|g| g.kind == K::CalibrationSupport)
            .unwrap();
        let slice = &gates[i..i + 1];
        let mut changed = c.clone();
        if let ValidationEventDefinition::ContinuousEvent { threshold } = &mut changed.event {
            threshold.threshold = "3".into();
        } else {
            panic!("continuous event fixture required");
        }
        let error = assess_validation_conclusions(
            &changed,
            ValidationEngineeringRule::Complete,
            slice,
            prior(slice),
            0,
            &ok,
        )
        .unwrap_err();
        assert_eq!(error.field, "validation_conclusion_calibration_event");
    });
}

#[test]
fn captured_calibration_preserves_all_conclusions_and_each_original_gate_reason() {
    for event in [false, true] {
        with_gates(event, true, |c, gates| {
            let before = assess(c, &gates);
            let expected = serde_json::to_value((states(&before), before.assessments())).unwrap();
            let Ev::Calibration { fit, original } = &gates
                .iter()
                .find(|g| g.kind == K::CalibrationSupport)
                .unwrap()
                .evidence
            else {
                panic!("original fit required");
            };
            let captured = ValidationCalibrationRule::capture(
                fit,
                original,
                before.reference_visits(),
                before.retained_bytes(),
                &ok,
            )
            .unwrap();
            drop(before);
            let gates = gates
                .into_iter()
                .map(|gate| {
                    if gate.kind == K::CalibrationSupport {
                        ValidationConclusionGate {
                            evidence: Ev::CapturedCalibration {
                                original: &captured,
                            },
                            ..gate
                        }
                    } else {
                        gate
                    }
                })
                .collect::<Vec<_>>();
            let result = assess(c, &gates);
            assert_eq!(
                serde_json::to_value((states(&result), result.assessments())).unwrap(),
                expected
            );
            assert!(result.physical_evidence_required());
            assert_eq!(result.content_hash(), assess(c, &gates).content_hash());
        });
    }
}

#[test]
fn captured_calibration_rejects_other_event_support_gate_kind_or_reset_visits() {
    with_gates(true, false, |c, gates| {
        let Ev::Calibration { fit, original } = &gates
            .iter()
            .find(|g| g.kind == K::CalibrationSupport)
            .unwrap()
            .evidence
        else {
            panic!("original fit required");
        };
        let captured =
            ValidationCalibrationRule::capture(fit, original, prior(&gates), 0, &ok).unwrap();
        let make = |kind| ValidationConclusionGate {
            kind,
            scope_id: "original-calibration",
            required: true,
            evidence: Ev::CapturedCalibration {
                original: &captured,
            },
        };
        let valid = [make(K::CalibrationSupport)];
        for index in 0..5 {
            let mut changed = c.clone();
            match index {
                0 => changed.calibration.minimum_samples += 1,
                1 => changed.calibration.minimum_groups += 1,
                2 => changed.calibration.minimum_positive_samples += 1,
                3 => changed.calibration.minimum_negative_samples += 1,
                4 => {
                    if let ValidationEventDefinition::ContinuousEvent { threshold } =
                        &mut changed.event
                    {
                        threshold.threshold = "3".into();
                    }
                }
                _ => unreachable!(),
            }
            assert!(
                assess_validation_conclusions(
                    &changed,
                    ValidationEngineeringRule::Complete,
                    &valid,
                    captured.reference_visits(),
                    0,
                    &ok
                )
                .is_err()
            );
        }
        let wrong = [make(K::EvaluationQuantity)];
        assert!(
            assess_validation_conclusions(
                c,
                ValidationEngineeringRule::Complete,
                &wrong,
                captured.reference_visits(),
                0,
                &ok
            )
            .is_err()
        );
        assert!(
            assess_validation_conclusions(
                c,
                ValidationEngineeringRule::Complete,
                &valid,
                captured.reference_visits() - 1,
                0,
                &ok
            )
            .is_err()
        );
    });
}

#[test]
fn probability_primary_loss_requires_calibration_even_when_an_event_continuous_loss_does_not() {
    let mut c = crate::application::validation_release_binding::tests::fixture().0;
    let errors = [error()];
    let gates = [ValidationConclusionGate {
        kind: K::CalibrationSupport,
        scope_id: "main",
        required: true,
        evidence: Ev::Unavailable {
            state: S::Insufficient,
            original_hash: ROOT,
            reasons: &errors,
        },
    }];
    assert_eq!(assess(&c, &gates).incremental().blocking_gate_indices, [0]);
    c.primary_loss = ValidationPrimaryLoss::MeanSquaredError;
    c.event = ValidationEventDefinition::ContinuousEvent {
        threshold: crate::domain::comparison_rules::ComparisonThreshold {
            comparison: crate::domain::research_request::ResearchComparison::Ge,
            threshold: "2".into(),
        },
    };
    assert!(
        assess(&c, &gates)
            .incremental()
            .blocking_gate_indices
            .is_empty()
    );
    assert_eq!(assess(&c, &gates).probability().blocking_gate_indices, [0]);
}

#[test]
fn cumulative_capacity_cancellation_and_input_immutability_cover_composition_and_original_rechecks()
{
    with_gates(true, false, |c, gates| {
        let before = serde_json::to_vec(&gates).unwrap();
        let result = assess(c, &gates);
        let total = result.reference_visits() - prior(&gates);
        for limit in [1, 5, total / 2, total] {
            let calls = AtomicUsize::new(0);
            let error = assess_validation_conclusions(
                c,
                ValidationEngineeringRule::Complete,
                &gates,
                prior(&gates),
                0,
                &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) >= limit {
                        Err(DomainError::new("cancelled", "original_run", "cancelled"))
                    } else {
                        Ok(())
                    }
                },
            )
            .unwrap_err();
            assert_eq!(error.code, "cancelled");
        }
        assert_eq!(
            assess_validation_conclusions(
                c,
                ValidationEngineeringRule::Complete,
                &gates,
                prior(&gates) - 1,
                0,
                &ok
            )
            .unwrap_err()
            .field,
            "validation_conclusion_reset_visits"
        );
        assert_eq!(
            assess_validation_conclusions(
                c,
                ValidationEngineeringRule::Complete,
                &gates,
                ValidationRules::baseline().maximum_visits,
                0,
                &ok
            )
            .unwrap_err()
            .code,
            "capacity_exceeded"
        );
        let max = ValidationRules::baseline().maximum_frozen_bytes;
        let mut low = 0;
        let mut high = max;
        while high - low > 1 {
            let mid = low + (high - low) / 2;
            match assess_validation_conclusions(
                c,
                ValidationEngineeringRule::Complete,
                &gates,
                prior(&gates),
                mid,
                &ok,
            ) {
                Ok(value) => {
                    assert_eq!(value.content_hash(), result.content_hash());
                    low = mid;
                }
                Err(error) => {
                    assert_eq!(error.code, "capacity_exceeded");
                    high = mid;
                }
            }
        }
        assert!(low > 0);
        assert_eq!(serde_json::to_vec(&gates).unwrap(), before);
        assert_eq!(result.content_hash(), assess(c, &gates).content_hash());
    });
}
