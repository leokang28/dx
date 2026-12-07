//! Synthetic independent row-expansion reference and exact failure/rounding boundaries.
use super::*;
use crate::domain::validation_bootstrap::{
    ValidationBootstrapGroup, draw_bootstrap_replicate, prepare_bootstrap_groups,
};
use ValidationAdditiveValue as V;
fn frame(counts: &[usize]) -> ValidationBootstrapGroups {
    let groups: Vec<_> = counts
        .iter()
        .enumerate()
        .map(|(i, n)| ValidationBootstrapGroup {
            group_id: format!("{:064x}", i + 1),
            selected_rows: *n,
        })
        .collect();
    prepare_bootstrap_groups(&"c".repeat(64), &groups, 0, 0, &|| Ok::<_, DomainError>(())).unwrap()
}
fn prepare(
    f: &ValidationBootstrapGroups,
    kind: ValidationAdditiveKind,
    applicable: bool,
    paired: bool,
    rows: &[ValidationAdditiveRow<'_>],
) -> ValidationPreparedAdditive {
    prepare_validation_additive(
        f,
        ValidationAdditiveSpec {
            kind,
            applicable,
            paired,
        },
        rows,
        f.reference_visits(),
        0,
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap()
}
fn point(p: &ValidationPreparedAdditive) -> ValidationWeightedAdditiveResult {
    calculate_validation_additive(p, None, p.reference_visits(), 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap()
}
fn scalar<'a>(v: &'a serde_json::Value) -> V<'a> {
    if v.is_null() {
        V::PositiveInfinity
    } else {
        V::Finite {
            value: v.as_str().unwrap(),
        }
    }
}
#[test]
fn expanded_original_rows_match_every_three_group_weight_combination_and_all_one_point() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_weighted_reference.json"
    ))
    .unwrap();
    assert_eq!(fixture["synthetic"], true);
    let f = frame(&[1, 3, 2]);
    assert_eq!(f.content_hash(), fixture["groups_hash"].as_str().unwrap());
    for (kind, key) in [
        (ValidationAdditiveKind::AbsoluteError, "absolute"),
        (ValidationAdditiveKind::SquaredError, "squared"),
        (ValidationAdditiveKind::Bias, "bias"),
        (ValidationAdditiveKind::Brier, "brier"),
        (ValidationAdditiveKind::LogLoss, "log_loss"),
    ] {
        let rows: Vec<_> = fixture["rows"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(ordinal, r)| ValidationAdditiveRow {
                ordinal,
                group_index: r["group"].as_u64().unwrap() as usize,
                candidate: scalar(&r["contributions"]["candidate"][key]),
                baseline: Some(scalar(&r["contributions"]["baseline"][key])),
            })
            .collect();
        let prepared = prepare(&f, kind, true, true, &rows);
        for vector in fixture["vectors"].as_array().unwrap() {
            let draw = vector["replicate"].as_u64().map(|r| {
                draw_bootstrap_replicate(
                    &f,
                    0,
                    r as usize,
                    prepared.reference_visits(),
                    prepared.retained_bytes(),
                    &|| Ok::<_, DomainError>(()),
                )
                .unwrap()
            });
            if let Some(draw) = &draw {
                assert_eq!(
                    serde_json::to_value(draw.weights()).unwrap(),
                    vector["weights"]
                );
            }
            let out = calculate_validation_additive(
                &prepared,
                draw.as_ref(),
                draw.as_ref()
                    .map_or(prepared.reference_visits(), |d| d.cumulative_visits()),
                0,
                &|| Ok::<_, DomainError>(()),
            )
            .unwrap();
            for (side, actual) in [
                ("candidate", &out.candidate),
                ("baseline", out.baseline.as_ref().unwrap()),
            ] {
                let expected = &vector["sides"][side]["metrics"][key];
                assert_eq!(
                    actual.eligible_rows,
                    vector["weighted_rows"].as_u64().unwrap()
                );
                assert_eq!(actual.finite_rows, expected["finite"].as_u64().unwrap());
                assert_eq!(actual.infinite_rows, expected["infinite"].as_u64().unwrap());
                assert_eq!(actual.failed_rows, 0);
                assert_eq!(
                    serde_json::to_value(actual.status).unwrap(),
                    expected["status"]
                );
                if expected["status"] == "scored" {
                    assert_eq!(actual.mean.as_deref(), expected["mean"]["q12"].as_str());
                } else {
                    assert!(actual.mean.is_none() && actual.sum.is_none());
                }
            }
            let paired = out.paired_improvement.as_ref().unwrap();
            let expected = &vector["paired_improvement"][key];
            if expected.is_null() {
                assert_eq!(paired.status, ValidationAdditiveDifferenceStatus::NonFinite);
                assert!(paired.mean.is_none());
            } else {
                assert_eq!(paired.status, ValidationAdditiveDifferenceStatus::Scored);
                assert_eq!(paired.mean.as_deref(), expected["q12"].as_str());
            }
        }
    }
}
#[test]
fn paired_improvement_divides_original_sum_difference_once_before_output_rounding() {
    let f = frame(&[2]);
    let rows = [
        ValidationAdditiveRow {
            ordinal: 0,
            group_index: 0,
            candidate: V::Finite { value: "0" },
            baseline: Some(V::Finite { value: "0" }),
        },
        ValidationAdditiveRow {
            ordinal: 1,
            group_index: 0,
            candidate: V::Finite {
                value: "0.000000000001",
            },
            baseline: Some(V::Finite {
                value: "0.000000000002",
            }),
        },
    ];
    let p = prepare(&f, ValidationAdditiveKind::AbsoluteError, true, true, &rows);
    let out = point(&p);
    assert_eq!(out.candidate.mean.as_deref(), Some("0"));
    assert_eq!(
        out.baseline.as_ref().unwrap().mean.as_deref(),
        Some("0.000000000001")
    );
    let paired = out.paired_improvement.unwrap();
    assert_eq!(paired.sum.as_deref(), Some("0.000000000001"));
    assert_eq!(paired.mean.as_deref(), Some("0")); // Difference of rounded marginal means would incorrectly be1e-12.
}
#[test]
fn finite_sum_product_and_final_mean_overflow_retain_complete_weighted_counts() {
    let maximum = Decimal::MAX.normalize().to_string();
    let f = frame(&[1, 1]);
    let rows = [
        ValidationAdditiveRow {
            ordinal: 0,
            group_index: 0,
            candidate: V::Finite { value: &maximum },
            baseline: None,
        },
        ValidationAdditiveRow {
            ordinal: 1,
            group_index: 1,
            candidate: V::Finite { value: "1" },
            baseline: None,
        },
    ];
    let p = prepare(
        &f,
        ValidationAdditiveKind::AbsoluteError,
        true,
        false,
        &rows,
    );
    let out = point(&p);
    assert_eq!(
        out.candidate.status,
        ValidationAdditiveStatus::NumericalFailure
    );
    assert_eq!(
        (
            out.candidate.eligible_rows,
            out.candidate.finite_rows,
            out.candidate.failed_rows
        ),
        (2, 2, 0)
    );
    assert!(out.candidate.aggregate_failure.is_some());
    assert!(out.candidate.mean.is_none());
    let mut seen = std::collections::BTreeSet::new();
    for ordinal in 0..32 {
        let draw = draw_bootstrap_replicate(
            &f,
            0,
            ordinal,
            p.reference_visits(),
            p.retained_bytes(),
            &|| Ok::<_, DomainError>(()),
        )
        .unwrap();
        let out =
            calculate_validation_additive(&p, Some(&draw), draw.cumulative_visits(), 0, &|| {
                Ok::<_, DomainError>(())
            })
            .unwrap();
        seen.insert(draw.weights().to_vec());
        if draw.weights() == [0, 2] {
            assert_eq!(out.candidate.status, ValidationAdditiveStatus::Scored);
            assert_eq!(out.candidate.mean.as_deref(), Some("1"));
        }
        if draw.weights() == [2, 0] {
            assert_eq!(
                out.candidate.status,
                ValidationAdditiveStatus::NumericalFailure
            );
            assert_eq!(out.candidate.finite_rows, 2);
        }
    }
    assert!(seen.contains(&vec![0, 2]) && seen.contains(&vec![2, 0]));
    let f = frame(&[2]);
    let rows = [
        ValidationAdditiveRow {
            ordinal: 0,
            group_index: 0,
            candidate: V::Finite { value: &maximum },
            baseline: None,
        },
        ValidationAdditiveRow {
            ordinal: 1,
            group_index: 0,
            candidate: V::Finite { value: "0" },
            baseline: None,
        },
    ];
    let out = point(&prepare(
        &f,
        ValidationAdditiveKind::AbsoluteError,
        true,
        false,
        &rows,
    ));
    assert_eq!(
        out.candidate.status,
        ValidationAdditiveStatus::NumericalFailure
    );
    assert_eq!(out.candidate.aggregate_failure.unwrap().group_index, None);
    assert_eq!(out.candidate.eligible_rows, 2);
}

#[test]
fn zero_weight_skips_whole_failed_group_and_selected_failure_keeps_its_denominator() {
    let f = frame(&[1, 1]);
    let failure = DomainError::new("numerical_failure", "synthetic", "original row failure");
    let rows = [
        ValidationAdditiveRow {
            ordinal: 0,
            group_index: 0,
            candidate: V::NumericalFailure { error: &failure },
            baseline: None,
        },
        ValidationAdditiveRow {
            ordinal: 1,
            group_index: 1,
            candidate: V::Finite { value: "3" },
            baseline: None,
        },
    ];
    let p = prepare(&f, ValidationAdditiveKind::SquaredError, true, false, &rows);
    let mut seen = std::collections::BTreeSet::new();
    for ordinal in 0..32 {
        let draw = draw_bootstrap_replicate(
            &f,
            0,
            ordinal,
            p.reference_visits(),
            p.retained_bytes(),
            &|| Ok::<_, DomainError>(()),
        )
        .unwrap();
        let out =
            calculate_validation_additive(&p, Some(&draw), draw.cumulative_visits(), 0, &|| {
                Ok::<_, DomainError>(())
            })
            .unwrap();
        assert_eq!(out.candidate.eligible_rows, 2);
        seen.insert(draw.weights().to_vec());
        assert_eq!(out.candidate.failed_rows, u64::from(draw.weights()[0]));
        if draw.weights()[0] == 0 {
            assert_eq!(out.candidate.status, ValidationAdditiveStatus::Scored);
            assert_eq!(out.candidate.mean.as_deref(), Some("3"));
            assert!(out.candidate.first_row_failure.is_none());
        } else {
            assert_eq!(
                out.candidate.status,
                ValidationAdditiveStatus::NumericalFailure
            );
            assert_eq!(out.candidate.first_row_failure.unwrap().ordinal, Some(0));
            assert!(out.candidate.mean.is_none());
        }
    }
    assert!(seen.contains(&vec![0, 2]) && seen.contains(&vec![2, 0]));
}
#[test]
fn group_sum_failure_and_signed_difference_overflow_leave_marginal_results_explicit() {
    let maximum = Decimal::MAX.normalize().to_string();
    let negative = (-Decimal::MAX).normalize().to_string();
    let f = frame(&[2]);
    let rows = [
        ValidationAdditiveRow {
            ordinal: 0,
            group_index: 0,
            candidate: V::Finite { value: &maximum },
            baseline: None,
        },
        ValidationAdditiveRow {
            ordinal: 1,
            group_index: 0,
            candidate: V::Finite { value: "1" },
            baseline: None,
        },
    ];
    let out = point(&prepare(
        &f,
        ValidationAdditiveKind::AbsoluteError,
        true,
        false,
        &rows,
    ));
    assert_eq!(
        out.candidate.status,
        ValidationAdditiveStatus::NumericalFailure
    );
    assert_eq!(out.candidate.aggregate_failure.unwrap().ordinal, Some(1));
    assert_eq!(out.candidate.eligible_rows, 2);
    let f = frame(&[1]);
    let rows = [ValidationAdditiveRow {
        ordinal: 0,
        group_index: 0,
        candidate: V::Finite { value: &negative },
        baseline: Some(V::Finite { value: &maximum }),
    }];
    let out = point(&prepare(
        &f,
        ValidationAdditiveKind::Bias,
        true,
        true,
        &rows,
    ));
    assert_eq!(out.candidate.status, ValidationAdditiveStatus::Scored);
    assert_eq!(
        out.baseline.unwrap().status,
        ValidationAdditiveStatus::Scored
    );
    let paired = out.paired_improvement.unwrap();
    assert_eq!(
        paired.status,
        ValidationAdditiveDifferenceStatus::NumericalFailure
    );
    assert!(paired.mean.is_none());
    assert_eq!(paired.error.unwrap().code, "numerical_failure");
}
#[test]
fn empty_not_applicable_and_valid_zero_keep_distinct_status_and_counts() {
    let f = frame(&[]);
    for applicable in [false, true] {
        let out = point(&prepare(
            &f,
            ValidationAdditiveKind::AbsoluteError,
            applicable,
            true,
            &[],
        ));
        assert_eq!(
            out.candidate.status,
            if applicable {
                ValidationAdditiveStatus::NoEligibleSamples
            } else {
                ValidationAdditiveStatus::NotApplicable
            }
        );
        assert_eq!(out.candidate.eligible_rows, 0);
        assert!(out.candidate.mean.is_none());
    }
    let f = frame(&[1]);
    let rows = [ValidationAdditiveRow {
        ordinal: 0,
        group_index: 0,
        candidate: V::NotApplicable,
        baseline: Some(V::NotApplicable),
    }];
    let out = point(&prepare(
        &f,
        ValidationAdditiveKind::AbsoluteError,
        false,
        true,
        &rows,
    ));
    assert_eq!(out.candidate.not_applicable_rows, 1);
    assert_eq!(
        out.paired_improvement.unwrap().status,
        ValidationAdditiveDifferenceStatus::NotApplicable
    );
    let rows = [ValidationAdditiveRow {
        ordinal: 0,
        group_index: 0,
        candidate: V::Finite { value: "0" },
        baseline: None,
    }];
    let out = point(&prepare(
        &f,
        ValidationAdditiveKind::AbsoluteError,
        true,
        false,
        &rows,
    ));
    assert_eq!(out.candidate.status, ValidationAdditiveStatus::Scored);
    assert_eq!(out.candidate.mean.as_deref(), Some("0"));
}
#[test]
fn malformed_values_pairing_and_incomplete_group_counts_do_not_become_numeric_failures() {
    let f = frame(&[1]);
    let cancelled = DomainError::new("cancelled", "synthetic", "cancelled");
    for value in [
        V::Finite { value: "1e2" },
        V::Finite { value: "-1" },
        V::Finite {
            value: "0.0000000000001",
        },
        V::PositiveInfinity,
        V::NotApplicable,
        V::NumericalFailure { error: &cancelled },
    ] {
        let rows = [ValidationAdditiveRow {
            ordinal: 0,
            group_index: 0,
            candidate: value,
            baseline: None,
        }];
        assert!(
            prepare_validation_additive(
                &f,
                ValidationAdditiveSpec {
                    kind: ValidationAdditiveKind::AbsoluteError,
                    applicable: true,
                    paired: false
                },
                &rows,
                f.reference_visits(),
                0,
                &|| Ok::<_, DomainError>(())
            )
            .is_err()
        );
    }
    let rows = [ValidationAdditiveRow {
        ordinal: 0,
        group_index: 0,
        candidate: V::Finite { value: "2" },
        baseline: None,
    }];
    assert!(
        prepare_validation_additive(
            &f,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::Brier,
                applicable: true,
                paired: false
            },
            &rows,
            f.reference_visits(),
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    assert!(
        prepare_validation_additive(
            &f,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::AbsoluteError,
                applicable: true,
                paired: true
            },
            &rows,
            f.reference_visits(),
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    assert!(
        prepare_validation_additive(
            &f,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::AbsoluteError,
                applicable: false,
                paired: false
            },
            &rows,
            f.reference_visits(),
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    assert!(
        prepare_validation_additive(
            &f,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::AbsoluteError,
                applicable: true,
                paired: false
            },
            &[],
            f.reference_visits(),
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    let f = frame(&[1, 1]);
    for coords in [
        [(0, 0), (1, 0)],
        [(0, 0), (1, 2)],
        [(0, 0), (0, 1)],
        [(1, 0), (0, 1)],
    ] {
        let rows = coords.map(|(ordinal, group_index)| ValidationAdditiveRow {
            ordinal,
            group_index,
            candidate: V::Finite { value: "1" },
            baseline: None,
        });
        assert!(
            prepare_validation_additive(
                &f,
                ValidationAdditiveSpec {
                    kind: ValidationAdditiveKind::AbsoluteError,
                    applicable: true,
                    paired: false
                },
                &rows,
                f.reference_visits(),
                0,
                &|| Ok::<_, DomainError>(())
            )
            .is_err()
        );
    }
}
#[test]
fn effective_counts_exceed_original_input_cap_without_expanding_copies() {
    // Private scalar arithmetic only; this synthetic summary does not grant actual complete-source authority.
    let scalar = GroupScalar {
        finite: 262143,
        infinite: 0,
        failed: 0,
        not_applicable: 0,
        finite_sum: Some("262143".into()),
        first_infinite: None,
        first_failure: None,
        aggregate_failure: None,
    };
    let mut acc = WeightedScalar::default();
    acc.add(Some(0), 262143, &scalar, 2).unwrap();
    let metric = acc.finish(true).unwrap();
    assert_eq!(metric.eligible_rows, 524286);
    assert_eq!(metric.finite_rows, 524286);
    assert_eq!(metric.sum.as_deref(), Some("524286"));
    assert_eq!(metric.mean.as_deref(), Some("1"));
}

#[test]
fn all_one_point_matches_original_continuous_and_probability_calculators() {
    use crate::domain::{
        outcome_access::OutcomeTarget,
        research_labels::ResearchLabelValue,
        research_request::{ResearchMetric, ResearchResponse, ResearchTarget},
        validation_continuous::ValidationContinuousAccumulator,
        validation_probability::ValidationProbabilityAccumulator,
    };
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_weighted_reference.json"
    ))
    .unwrap();
    let target = ResearchTarget {
        horizon: 3,
        metric: ResearchMetric::Outcome {
            target: OutcomeTarget::AnalysisPriceReturn,
        },
        response: ResearchResponse::Continuous {},
    };
    let rules = ValidationRules::baseline();
    let f = frame(&[1, 3, 2]);
    for side in ["candidate", "baseline"] {
        let mut continuous = ValidationContinuousAccumulator::new(&target, &rules).unwrap();
        let mut probability =
            ValidationProbabilityAccumulator::new(true, &rules, &|| Ok::<_, DomainError>(()))
                .unwrap();
        for (i, row) in fixture["rows"].as_array().unwrap().iter().enumerate() {
            continuous
                .observe(
                    i,
                    row[side].as_str().unwrap(),
                    &ResearchLabelValue::Continuous {
                        value: row["y"].as_str().unwrap().into(),
                    },
                )
                .unwrap();
            probability
                .observe(
                    i,
                    row[format!("{side}_p")].as_str(),
                    row["positive"].as_bool(),
                    &|| Ok::<_, DomainError>(()),
                )
                .unwrap();
        }
        let continuous = continuous.finish();
        let probability = probability.finish();
        for (kind, key, mean, total) in [
            (
                ValidationAdditiveKind::AbsoluteError,
                "absolute",
                continuous.absolute_error().mean.as_deref(),
                continuous.absolute_error().sum.as_deref(),
            ),
            (
                ValidationAdditiveKind::SquaredError,
                "squared",
                continuous.squared_error().mean.as_deref(),
                continuous.squared_error().sum.as_deref(),
            ),
            (
                ValidationAdditiveKind::Bias,
                "bias",
                continuous.bias().mean.as_deref(),
                continuous.bias().sum.as_deref(),
            ),
            (
                ValidationAdditiveKind::Brier,
                "brier",
                probability.brier.mean.as_deref(),
                probability.brier.sum.as_deref(),
            ),
            (
                ValidationAdditiveKind::LogLoss,
                "log_loss",
                probability.log_loss.mean.as_deref(),
                probability.log_loss.sum.as_deref(),
            ),
        ] {
            let rows: Vec<_> = fixture["rows"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
                .map(|(ordinal, row)| ValidationAdditiveRow {
                    ordinal,
                    group_index: row["group"].as_u64().unwrap() as usize,
                    candidate: scalar(&row["contributions"][side][key]),
                    baseline: None,
                })
                .collect();
            let out = point(&prepare(&f, kind, true, false, &rows));
            assert_eq!(out.candidate.mean.as_deref(), mean);
            assert_eq!(out.candidate.sum.as_deref(), total);
        }
    }
}
#[test]
fn shared_budget_cancellation_and_wrong_draw_preserve_complete_immutable_inputs() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let f = frame(&[1]);
    let rows = [ValidationAdditiveRow {
        ordinal: 0,
        group_index: 0,
        candidate: V::Finite { value: "1" },
        baseline: None,
    }];
    let original = content_hash(&(&f, &rows)).unwrap();
    let calls = AtomicUsize::new(0);
    let p = prepare_validation_additive(
        &f,
        ValidationAdditiveSpec {
            kind: ValidationAdditiveKind::AbsoluteError,
            applicable: true,
            paired: false,
        },
        &rows,
        f.reference_visits(),
        0,
        &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, DomainError>(())
        },
    )
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        let error = prepare_validation_additive(
            &f,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::AbsoluteError,
                applicable: true,
                paired: false,
            },
            &rows,
            f.reference_visits(),
            0,
            &|| {
                if at.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(DomainError::new("cancelled", "synthetic", "cancelled"))
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "cancelled");
    }
    let prepared_hash = content_hash(&p).unwrap();
    calls.store(0, Ordering::SeqCst);
    let ordinary = calculate_validation_additive(&p, None, p.reference_visits(), 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, DomainError>(())
    })
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        let error = calculate_validation_additive(&p, None, p.reference_visits(), 0, &|| {
            if at.fetch_add(1, Ordering::SeqCst) == stop {
                Err(DomainError::new("cancelled", "synthetic", "cancelled"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.code, "cancelled");
    }
    let charged = ordinary.reference_visits() - p.reference_visits();
    let maximum = ValidationRules::baseline().maximum_visits;
    let boundary =
        calculate_validation_additive(&p, None, maximum - charged, 0, &|| Ok::<_, DomainError>(()))
            .unwrap();
    assert_eq!(boundary.reference_visits(), maximum);
    assert_eq!(boundary.content_hash(), ordinary.content_hash());
    assert_eq!(
        calculate_validation_additive(
            &p,
            None,
            maximum - charged + 1,
            0,
            &|| Ok::<_, DomainError>(())
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    assert!(calculate_validation_additive(&p, None, 0, 0, &|| Ok::<_, DomainError>(())).is_err());
    for reserved in [ValidationRules::baseline().maximum_frozen_bytes, usize::MAX] {
        assert_eq!(
            calculate_validation_additive(&p, None, p.reference_visits(), reserved, &|| Ok::<
                _,
                DomainError,
            >(
                ()
            ))
            .unwrap_err()
            .code,
            "capacity_exceeded"
        );
        assert_eq!(
            prepare_validation_additive(
                &f,
                ValidationAdditiveSpec {
                    kind: ValidationAdditiveKind::AbsoluteError,
                    applicable: true,
                    paired: false
                },
                &rows,
                f.reference_visits(),
                reserved,
                &|| Ok::<_, DomainError>(())
            )
            .unwrap_err()
            .code,
            "capacity_exceeded"
        );
    }
    let other = frame(&[2]);
    let draw = draw_bootstrap_replicate(&other, 0, 0, p.reference_visits() + 100, 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap();
    assert!(
        calculate_validation_additive(&p, Some(&draw), draw.cumulative_visits(), 0, &|| Ok::<
            _,
            DomainError,
        >(
            ()
        ))
        .is_err()
    );
    assert_eq!(content_hash(&p).unwrap(), prepared_hash);
    assert_eq!(content_hash(&(&f, &rows)).unwrap(), original);
}

#[test]
fn original_bias_prefix_order_and_all_one_draw_preserve_original_arithmetic_failures() {
    let maximum = Decimal::MAX.normalize().to_string();
    let negative = (-Decimal::MAX).normalize().to_string();
    let f = frame(&[2, 2]);
    for (values, expected) in [
        (
            [
                maximum.as_str(),
                maximum.as_str(),
                negative.as_str(),
                negative.as_str(),
            ],
            ValidationAdditiveStatus::NumericalFailure,
        ),
        (
            [
                maximum.as_str(),
                negative.as_str(),
                maximum.as_str(),
                negative.as_str(),
            ],
            ValidationAdditiveStatus::Scored,
        ),
    ] {
        let rows: Vec<_> = values
            .into_iter()
            .enumerate()
            .map(|(ordinal, value)| ValidationAdditiveRow {
                ordinal,
                group_index: ordinal % 2,
                candidate: V::Finite { value },
                baseline: None,
            })
            .collect();
        let p = prepare(&f, ValidationAdditiveKind::Bias, true, false, &rows);
        let out = point(&p);
        assert_eq!(out.candidate.status, expected);
        if expected == ValidationAdditiveStatus::Scored {
            assert_eq!(out.candidate.mean.as_deref(), Some("0"));
        } else {
            assert_eq!(
                out.candidate.aggregate_failure.as_ref().unwrap().ordinal,
                Some(1)
            );
        }
        let draw = (0..32)
            .map(|ordinal| {
                draw_bootstrap_replicate(&f, 0, ordinal, p.reference_visits(), 0, &|| {
                    Ok::<_, DomainError>(())
                })
                .unwrap()
            })
            .find(|d| d.weights() == [1, 1])
            .unwrap();
        let repeated =
            calculate_validation_additive(&p, Some(&draw), draw.cumulative_visits(), 0, &|| {
                Ok::<_, DomainError>(())
            })
            .unwrap();
        assert_eq!(
            serde_json::to_value(&repeated.candidate).unwrap(),
            serde_json::to_value(&out.candidate).unwrap()
        );
    }
}
