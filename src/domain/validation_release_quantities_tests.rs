//! Numeric rules only: independent rational references and original accumulator diagnostics.
use super::*;
use crate::domain::validation_reliability::ValidationReliabilityAccumulator;
use ValidationQuantityGateStatus::{Met, NotApplicable, NotMet, Undefined};
use std::sync::atomic::{AtomicUsize, Ordering};

fn conditions() -> ValidationReleaseConditions {
    crate::application::validation_release_binding::tests::fixture().0
}
fn facts() -> ValidationEvaluationQuantityFacts {
    ValidationEvaluationQuantityFacts {
        population: 100,
        unknown_labels: 10,
        missing_predictions: 10,
        eligible_samples: 80,
        combined_groups: 20,
        largest_group_samples: Some(16),
        positive_samples: Some(40),
        negative_samples: Some(40),
    }
}
fn assess(
    f: &ValidationEvaluationQuantityFacts,
    c: &ValidationReleaseConditions,
) -> ValidationEvaluationQuantityAssessment {
    assess_validation_evaluation_quantities(f, c, &ValidationRules::baseline(), 0, 0, &|| {
        Ok::<(), DomainError>(())
    })
    .unwrap()
}
fn states(v: &ValidationEvaluationQuantityAssessment) -> Vec<ValidationQuantityGateStatus> {
    v.checks()
        .iter()
        .map(ValidationQuantityCheck::status)
        .collect()
}
fn reliability(
    rows: &[(Option<&str>, Option<bool>, bool)],
    event: bool,
) -> ValidationReliabilityMetrics {
    let mut acc =
        ValidationReliabilityAccumulator::new(event, &ValidationRules::baseline()).unwrap();
    for (i, &(p, positive, eligible)) in rows.iter().enumerate() {
        acc.observe(i, p, positive, eligible, &|| Ok::<(), DomainError>(()))
            .unwrap();
    }
    acc.finish().unwrap()
}
fn ece<'a>(
    m: &'a ValidationReliabilityMetrics,
    c: &ValidationReleaseConditions,
) -> ValidationEceGate<'a> {
    assess_validation_ece_gate(m, c, &ValidationRules::baseline(), 0, 0, &|| {
        Ok::<(), DomainError>(())
    })
    .unwrap()
}

#[test]
fn original_denominators_and_each_independent_quantity_minimum_have_inclusive_boundaries() {
    let c = conditions();
    let f = facts();
    let result = assess(&f, &c);
    assert!(result.conditions_met());
    assert_eq!(states(&result), [Met; 7]);
    assert_eq!(result.original(), &f);
    for (mutated, dimension) in [
        (
            ValidationEvaluationQuantityFacts {
                eligible_samples: 63,
                largest_group_samples: Some(12),
                positive_samples: Some(31),
                negative_samples: Some(32),
                ..f
            },
            0,
        ),
        (
            ValidationEvaluationQuantityFacts {
                combined_groups: 19,
                ..f
            },
            1,
        ),
        (
            ValidationEvaluationQuantityFacts {
                positive_samples: Some(15),
                negative_samples: Some(65),
                ..f
            },
            2,
        ),
        (
            ValidationEvaluationQuantityFacts {
                positive_samples: Some(65),
                negative_samples: Some(15),
                ..f
            },
            3,
        ),
        (
            ValidationEvaluationQuantityFacts {
                unknown_labels: 11,
                ..f
            },
            4,
        ),
        (
            ValidationEvaluationQuantityFacts {
                missing_predictions: 11,
                ..f
            },
            5,
        ),
        (
            ValidationEvaluationQuantityFacts {
                largest_group_samples: Some(17),
                ..f
            },
            6,
        ),
    ] {
        let actual = assess(&mutated, &c);
        let mut expected = vec![Met; 7];
        expected[dimension] = NotMet;
        assert_eq!(states(&actual), expected);
        assert!(!actual.conditions_met());
        assert_eq!(actual.original(), &mutated);
    }
    let mut exact = f;
    exact.eligible_samples = 64;
    exact.largest_group_samples = Some(12);
    for p in [16, 48] {
        exact.positive_samples = Some(p);
        exact.negative_samples = Some(64 - p);
        assert!(assess(&exact, &c).conditions_met());
    }
}

#[test]
fn stricter_contract_accumulates_every_failure_and_never_falls_back_to_defaults() {
    let mut c = conditions();
    c.evaluation.minimum_samples = 81;
    c.evaluation.minimum_groups = 21;
    c.evaluation.minimum_positive_samples = 41;
    c.evaluation.minimum_negative_samples = 41;
    c.maximum_unknown_label_ratio = "0.0999999999999999999999999999".into();
    c.maximum_missing_prediction_ratio = c.maximum_unknown_label_ratio.clone();
    c.maximum_single_group_share = "0.1999999999999999999999999999".into();
    let result = assess(&facts(), &c);
    assert_eq!(states(&result), [NotMet; 7]);
    assert!(!result.conditions_met());
    let json = serde_json::to_value(&result).unwrap();
    assert_eq!(json["checks"][4]["numerator"], 10);
    assert_eq!(json["checks"][4]["denominator"], 100);
    assert_eq!(json["checks"][6]["numerator"], 16);
    assert_eq!(json["checks"][6]["denominator"], 80);
    assert_eq!(json["checks"][6]["maximum"], c.maximum_single_group_share);
    c.evaluation.minimum_groups = 82;
    assert_eq!(states(&assess(&facts(), &c)), [NotMet; 7]);
}

#[test]
fn overlapping_gaps_empty_population_and_undefined_events_keep_distinct_meanings() {
    let mut c = conditions();
    let overlapping = ValidationEvaluationQuantityFacts {
        unknown_labels: 90,
        missing_predictions: 90,
        eligible_samples: 10,
        combined_groups: 1,
        largest_group_samples: Some(10),
        positive_samples: Some(5),
        negative_samples: Some(5),
        ..facts()
    };
    assert_eq!(states(&assess(&overlapping, &c)), [NotMet; 7]);
    let empty = ValidationEvaluationQuantityFacts {
        population: 0,
        unknown_labels: 0,
        missing_predictions: 0,
        eligible_samples: 0,
        combined_groups: 0,
        largest_group_samples: None,
        positive_samples: Some(0),
        negative_samples: Some(0),
    };
    assert_eq!(
        states(&assess(&empty, &c)),
        [
            NotMet, NotMet, NotMet, NotMet, Undefined, Undefined, Undefined
        ]
    );
    c.event = ValidationEventDefinition::NotApplicable {};
    c.primary_loss = crate::domain::validation_hypotheses::ValidationPrimaryLoss::MeanAbsoluteError;
    let no_event = ValidationEvaluationQuantityFacts {
        positive_samples: None,
        negative_samples: None,
        ..empty
    };
    let result = assess(&no_event, &c);
    assert_eq!(
        states(&result),
        [
            NotMet,
            NotMet,
            NotApplicable,
            NotApplicable,
            Undefined,
            Undefined,
            Undefined
        ]
    );
    assert!(!result.conditions_met());
    let supported = ValidationEvaluationQuantityFacts {
        positive_samples: None,
        negative_samples: None,
        ..facts()
    };
    assert!(assess(&supported, &c).conditions_met()); // Quantity rule only; probability remains inapplicable.
    let no_eligible = ValidationEvaluationQuantityFacts {
        population: 100,
        ..no_event
    };
    assert_eq!(
        states(&assess(&no_eligible, &c)),
        [
            NotMet,
            NotMet,
            NotApplicable,
            NotApplicable,
            Met,
            Met,
            Undefined
        ]
    );
}

#[test]
fn contradictory_counts_and_invalid_contracts_are_errors_not_shortfalls() {
    let c = conditions();
    let f = facts();
    let rules = ValidationRules::baseline();
    for bad in [
        ValidationEvaluationQuantityFacts {
            population: usize::MAX,
            ..f
        },
        ValidationEvaluationQuantityFacts {
            unknown_labels: 101,
            ..f
        },
        ValidationEvaluationQuantityFacts {
            missing_predictions: 101,
            ..f
        },
        ValidationEvaluationQuantityFacts {
            unknown_labels: 21,
            ..f
        },
        ValidationEvaluationQuantityFacts {
            missing_predictions: 21,
            ..f
        },
        ValidationEvaluationQuantityFacts {
            combined_groups: 0,
            ..f
        },
        ValidationEvaluationQuantityFacts {
            combined_groups: 81,
            ..f
        },
        ValidationEvaluationQuantityFacts {
            largest_group_samples: None,
            ..f
        },
        ValidationEvaluationQuantityFacts {
            largest_group_samples: Some(0),
            ..f
        },
        ValidationEvaluationQuantityFacts {
            largest_group_samples: Some(3),
            ..f
        },
        ValidationEvaluationQuantityFacts {
            largest_group_samples: Some(62),
            ..f
        },
        ValidationEvaluationQuantityFacts {
            positive_samples: None,
            ..f
        },
        ValidationEvaluationQuantityFacts {
            positive_samples: Some(usize::MAX),
            ..f
        },
        ValidationEvaluationQuantityFacts {
            positive_samples: Some(41),
            ..f
        },
    ] {
        assert_eq!(
            assess_validation_evaluation_quantities(&bad, &c, &rules, 0, 0, &|| Ok::<
                (),
                DomainError,
            >(()))
            .unwrap_err()
            .code,
            "context_conflict"
        );
    }
    for kind in 0..4 {
        let mut c = c.clone();
        match kind {
            0 => c.maximum_unknown_label_ratio = "1.0000000000000000000000000001".into(),
            1 => c.maximum_single_group_share = "0".into(),
            2 => c.evaluation.minimum_samples = 63,
            _ => c.evaluation.minimum_positive_samples = usize::MAX,
        }
        assert!(
            assess_validation_evaluation_quantities(
                &f,
                &c,
                &rules,
                0,
                0,
                &|| Ok::<(), DomainError>(())
            )
            .is_err()
        );
    }
    let mut wrong = rules.clone();
    wrong.maximum_total_samples += 1;
    assert!(
        assess_validation_evaluation_quantities(
            &f,
            &c,
            &wrong,
            0,
            0,
            &|| Ok::<(), DomainError>(())
        )
        .is_err()
    );
}

#[test]
fn independent_fraction_vectors_verify_exact_28_place_count_and_ece_comparisons() {
    let reference: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_release_quantities_reference.json"
    ))
    .unwrap();
    let mut disagreements = 0;
    for row in reference["cases"].as_array().unwrap() {
        let numerator: u128 = row["numerator"].as_str().unwrap().parse().unwrap();
        let denominator = row["samples"].as_u64().unwrap() as usize;
        let limit = maximum(row["threshold"].as_str().unwrap()).unwrap();
        let state = if row["kind"] == "count" {
            count_ratio(numerator as usize, denominator, limit).unwrap()
        } else {
            ece_ratio(numerator, denominator, limit).unwrap()
        };
        assert_eq!(state == Met, row["at_most"].as_bool().unwrap(), "{row}");
        disagreements += usize::from(row["at_most"] != row["display_q12_at_most"]);
    }
    assert_eq!(disagreements, 14);
    assert_eq!(count_ratio(0, 0, Decimal::ZERO).unwrap(), Undefined);
    assert_eq!(count_ratio(0, 0, Decimal::ONE).unwrap(), Undefined);
    assert_eq!(ece_ratio(0, 0, Decimal::ONE).unwrap(), Undefined);
}

#[test]
fn real_reliability_uses_original_deviation_before_display_rounding_in_both_directions() {
    let rows = [
        (Some("0.1"), Some(false), true),
        (Some("0.000000000001"), Some(false), true),
        (Some("0"), Some(false), true),
    ];
    let m = reliability(&rows, true);
    assert_eq!(m.ece.as_deref(), Some("0.033333333334"));
    assert_eq!(m.absolute_deviation_sum, "0.100000000001");
    let before = serde_json::to_vec(&m).unwrap();
    let mut c = conditions();
    c.maximum_calibration_error = "0.0333333333336666666666666667".into();
    let result = ece(&m, &c);
    assert_eq!(result.status(), Met);
    assert_eq!(result.exact_ratio(), ("100000000001", "3000000000000"));
    assert!(std::ptr::eq(result.original(), &m));
    c.maximum_calibration_error = "0.0333333333336666666666666666".into();
    assert_eq!(ece(&m, &c).status(), NotMet);
    let tiny = reliability(
        &[
            (Some("0.000000000001"), Some(false), true),
            (Some("0"), Some(false), true),
            (Some("0"), Some(false), true),
        ],
        true,
    );
    assert_eq!(tiny.ece.as_deref(), Some("0"));
    c.maximum_calibration_error = "0".into();
    assert_eq!(ece(&tiny, &c).status(), NotMet);
    let zero = reliability(&[(Some("0"), Some(false), true)], true);
    assert_eq!(ece(&zero, &c).status(), Met);
    c.maximum_calibration_error = "1".into();
    let one = reliability(&[(Some("0"), Some(true), true)], true);
    assert_eq!(ece(&one, &c).status(), Met);
    assert_eq!(serde_json::to_vec(&m).unwrap(), before);
}

#[test]
fn ece_preserves_empty_missing_unknown_excluded_and_inapplicable_original_states() {
    let c = conditions();
    for rows in [
        vec![],
        vec![(None, Some(true), true)],
        vec![(Some("0.5"), None, false)],
        vec![(Some("0.5"), Some(true), false)],
    ] {
        let m = reliability(&rows, true);
        let result = ece(&m, &c);
        assert_eq!(result.status(), Undefined);
        assert_eq!(result.exact_ratio(), ("0", "0"));
        assert!(std::ptr::eq(result.original(), &m));
    }
    let mut c = c;
    c.event = ValidationEventDefinition::NotApplicable {};
    c.primary_loss = crate::domain::validation_hypotheses::ValidationPrimaryLoss::MeanAbsoluteError;
    let m = reliability(&[(None, None, false)], false);
    assert_eq!(ece(&m, &c).status(), NotApplicable);
}

#[test]
fn inconsistent_reliability_totals_and_original_states_are_rejected() {
    let c = conditions();
    let rules = ValidationRules::baseline();
    for kind in 0..12 {
        let mut m = reliability(&[(Some("0.25"), Some(false), true)], true);
        match kind {
            0 => m.version = "wrong",
            1 => m.event_defined = false,
            2 => m.counts.registered = usize::MAX,
            3 => m.counts.eligible_samples = 2,
            4 => m.status = ValidationReliabilityStatus::NoSamples,
            5 => m.absolute_deviation_sum = "-0.1".into(),
            6 => m.absolute_deviation_sum = "1.1".into(),
            7 => m.absolute_deviation_sum = "0.2500000000001".into(),
            8 => m.absolute_deviation_sum = "0.2".into(),
            9 => m.bins[2].positive = 2,
            10 => m.counts.unknown_events = 1,
            _ => m.ece = None,
        }
        assert!(
            assess_validation_ece_gate(&m, &c, &rules, 0, 0, &|| Ok::<(), DomainError>(()))
                .is_err(),
            "mutation {kind}"
        );
    }
}

#[test]
fn shared_space_cumulative_visits_and_every_cancellation_boundary_preserve_originals() {
    let c = conditions();
    let f = facts();
    let rules = ValidationRules::baseline();
    let m = reliability(&[(Some("0.2"), Some(false), true)], true);
    let before = serde_json::to_vec(&(&c, f, &m)).unwrap();
    for kind in 0..2 {
        let run = |prefix, reserved, check: Check<'_, DomainError>| {
            if kind == 0 {
                assess_validation_evaluation_quantities(&f, &c, &rules, prefix, reserved, check)
                    .map(|v| {
                        (
                            serde_json::to_vec(&v).unwrap(),
                            v.reference_visits(),
                            v.retained_bytes(),
                        )
                    })
            } else {
                assess_validation_ece_gate(&m, &c, &rules, prefix, reserved, check).map(|v| {
                    (
                        serde_json::to_vec(&v).unwrap(),
                        v.reference_visits(),
                        v.retained_bytes(),
                    )
                })
            }
        };
        let calls = AtomicUsize::new(0);
        let (encoded, visits, retained) = run(100, 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
        let checks = calls.load(Ordering::SeqCst);
        assert_eq!(run(visits, retained, &|| Ok(())).unwrap().0, encoded);
        for stop in [0, checks / 2, checks - 1] {
            calls.store(0, Ordering::SeqCst);
            assert_eq!(
                run(100, retained, &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(DomainError::new("cancelled", "synthetic", "requested"))
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code,
                "cancelled"
            );
        }
        let used = visits - 100;
        assert_eq!(
            run(rules.maximum_visits - used, retained, &|| Ok(()))
                .unwrap()
                .1,
            rules.maximum_visits
        );
        assert_eq!(
            run(rules.maximum_visits - used + 1, retained, &|| Ok(()))
                .unwrap_err()
                .code,
            "capacity_exceeded"
        );
        assert_eq!(
            run(100, usize::MAX, &|| Ok(())).unwrap_err().code,
            "capacity_exceeded"
        );
        let (mut low, mut high) = (retained, rules.maximum_frozen_bytes);
        while low + 1 < high {
            let mid = low + (high - low) / 2;
            match run(100, mid, &|| Ok(())) {
                Ok(value) => {
                    assert_eq!(value.0, encoded);
                    low = mid;
                }
                Err(e) => {
                    assert_eq!(e.code, "capacity_exceeded");
                    high = mid;
                }
            }
        }
        assert!(run(100, low, &|| Ok(())).is_ok());
        assert_eq!(
            run(100, high, &|| Ok(())).unwrap_err().code,
            "capacity_exceeded"
        );
    }
    assert_eq!(serde_json::to_vec(&(&c, f, &m)).unwrap(), before);
}
