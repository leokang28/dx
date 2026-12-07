use super::*;
use crate::domain::{
    validation_bootstrap::{
        ValidationBootstrapGroup, ValidationBootstrapGroups, prepare_bootstrap_groups,
    },
    validation_interval::{ValidationIntervalSpec, ValidationIntervalValueStatus},
    validation_resampling_batch::{ValidationResamplingInput, prepare_validation_resampling_batch},
    validation_weighted_additive::{
        ValidationAdditiveRow, ValidationAdditiveSpec, ValidationAdditiveValue,
        ValidationPreparedAdditive, prepare_validation_additive,
    },
    validation_weighted_reliability::{
        ValidationWeightedReliabilityRow, prepare_validation_weighted_reliability,
    },
};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
fn ok() -> Result<()> {
    Ok(())
}
fn reference() -> Value {
    serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_paired_test_reference.json"
    ))
    .unwrap()
}
fn frame(counts: &[usize]) -> ValidationBootstrapGroups {
    let groups: Vec<_> = counts
        .iter()
        .enumerate()
        .map(|(i, n)| ValidationBootstrapGroup {
            group_id: format!("{:064x}", i + 1),
            selected_rows: *n,
        })
        .collect();
    prepare_bootstrap_groups(&"c".repeat(64), &groups, 0, 0, &ok).unwrap()
}
struct Fixture {
    frame: ValidationBootstrapGroups,
    input: ValidationPreparedAdditive,
}
impl Fixture {
    fn new(
        counts: &[usize],
        kind: ValidationAdditiveKind,
        values: &[(String, String)],
        applicable: bool,
        paired: bool,
    ) -> Self {
        let frame = frame(counts);
        let rows: Vec<_> = counts
            .iter()
            .enumerate()
            .flat_map(|(g, n)| std::iter::repeat_n(g, *n))
            .enumerate()
            .map(|(ordinal, group_index)| ValidationAdditiveRow {
                ordinal,
                group_index,
                candidate: if applicable {
                    ValidationAdditiveValue::Finite {
                        value: &values[group_index].0,
                    }
                } else {
                    ValidationAdditiveValue::NotApplicable
                },
                baseline: paired.then(|| {
                    if applicable {
                        ValidationAdditiveValue::Finite {
                            value: &values[group_index].1,
                        }
                    } else {
                        ValidationAdditiveValue::NotApplicable
                    }
                }),
            })
            .collect();
        let input = prepare_validation_additive(
            &frame,
            ValidationAdditiveSpec {
                kind,
                applicable,
                paired,
            },
            &rows,
            frame.reference_visits(),
            0,
            &ok,
        )
        .unwrap();
        Self { frame, input }
    }
    fn constant(counts: &[usize], kind: ValidationAdditiveKind, a: &str, b: &str) -> Self {
        Self::new(
            counts,
            kind,
            &vec![(a.into(), b.into()); counts.len()],
            true,
            true,
        )
    }
    fn reserved(&self) -> usize {
        self.frame.retained_bytes() + self.input.retained_bytes()
    }
    fn collector(&self, selection: ValidationIntervalSelection) -> ValidationIntervalAccumulator {
        ValidationIntervalAccumulator::new(
            &self.frame,
            ValidationResamplingInput::Additive(&self.input),
            ValidationIntervalSpec {
                confidence_level: "0.95",
                seed: 42,
                selection,
            },
            self.input.reference_visits(),
            0,
            &ok,
        )
        .unwrap()
    }
    fn fill(&self, a: &mut ValidationIntervalAccumulator, count: usize) {
        for index in a.accepted_batches()..count {
            let batch = prepare_validation_resampling_batch(
                &self.frame,
                ValidationResamplingInput::Additive(&self.input),
                42,
                index,
                a.reference_visits(),
                a.retained_bytes(),
                &ok,
            )
            .unwrap();
            a.accept_batch(&batch, batch.reference_visits(), self.reserved(), &ok)
                .unwrap();
        }
    }
    fn complete(&self) -> ValidationIntervalAccumulator {
        let mut a = self.collector(ValidationIntervalSelection::PairedImprovement);
        self.fill(&mut a, 32);
        a
    }
}
fn state(a: &ValidationIntervalAccumulator) -> Value {
    serde_json::json!([
        a.prefix_hash(),
        a.accepted_batches(),
        a.accepted_replicates(),
        a.reference_visits(),
        a.retained_bytes()
    ])
}
fn finish(
    f: &Fixture,
    a: &ValidationIntervalAccumulator,
    loss: ValidationPrimaryLoss,
    minimum: &str,
) -> ValidationPairedTestResult {
    a.finish_paired_test(loss, minimum, a.reference_visits(), f.reserved(), &ok)
        .unwrap()
}

#[test]
fn exact_centered_comparison_matches_fraction_oracle_at_all_scales_and_signs() {
    let oracle = reference();
    assert!(oracle["synthetic"].as_bool().unwrap());
    for row in oracle["vectors"].as_array().unwrap() {
        let actual = centered_order(
            number(row["draw"].as_str().unwrap()).unwrap(),
            number(row["point"].as_str().unwrap()).unwrap(),
            number(row["minimum"].as_str().unwrap()).unwrap(),
        )
        .unwrap();
        let expected = row["ordering"].as_i64().unwrap().cmp(&0);
        assert_eq!(actual, expected, "{row}");
    }
    let below = number("0.9999999999999999999999999999").unwrap();
    assert_eq!(store(below), "1");
    assert_eq!(
        centered_order(Decimal::ONE, Decimal::ONE, below).unwrap(),
        Ordering::Less
    );
    // The ordinary Decimal intermediate 2*MAX cannot be represented, but the comparison is exact.
    assert!(Decimal::MAX.checked_add(Decimal::MAX).is_none());
    assert_eq!(
        centered_order(Decimal::MAX, Decimal::MAX, Decimal::MAX).unwrap(),
        Ordering::Equal
    );
}

#[test]
fn full_original_distributions_match_independent_centered_counts_and_keep_both_signs() {
    let oracle = reference();
    let old: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_interval_reference.json"
    ))
    .unwrap();
    for sign in [1, -1] {
        let values: Vec<_> = (0..20)
            .map(|i| {
                if sign == 1 {
                    (i.to_string(), (20 - i).to_string())
                } else {
                    ((20 - i).to_string(), i.to_string())
                }
            })
            .collect();
        let f = Fixture::new(
            &[4; 20],
            ValidationAdditiveKind::AbsoluteError,
            &values,
            true,
            true,
        );
        let a = f.complete();
        let before = state(&a);
        let mut interval_hash = None;
        for plan in oracle["plans"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["sign"] == sign)
        {
            let minimum = plan["minimum"].as_str().unwrap();
            let out = finish(&f, &a, ValidationPrimaryLoss::MeanAbsoluteError, minimum);
            assert_eq!(out.status(), ValidationIntervalStatus::Computed);
            assert_eq!(
                out.interval().point.value.as_deref(),
                plan["point"].as_str()
            );
            let c = out.exceedances().unwrap();
            assert_eq!(
                c.strictly_greater,
                plan["greater"].as_u64().unwrap() as usize
            );
            assert_eq!(c.equal, plan["equal"].as_u64().unwrap() as usize);
            assert_eq!(c.total, c.strictly_greater + c.equal);
            let p = out.raw_p().unwrap();
            assert_eq!(p.numerator(), plan["numerator"].as_u64().unwrap() as usize);
            assert_eq!(p.denominator(), 1025);
            assert_eq!(p.display(), plan["display"].as_str().unwrap());
            assert_eq!(out.minimum_improvement(), minimum);
            assert_eq!(out.interval().observations.len(), 1024);
            assert_eq!(out.interval().counts.finite, 1024);
            assert_eq!(out.interval().batch_hashes.len(), 32);
            for row in &out.interval().observations {
                let expected = number(
                    old["replicates"][row.replicate]["values"]["improvement"]
                        .as_str()
                        .unwrap(),
                )
                .unwrap();
                let expected = if sign == 1 { expected } else { -expected };
                assert_eq!(
                    row.value.as_deref(),
                    Some(expected.normalize().to_string().as_str())
                );
            }
            let bounds = out.interval().bounds.as_ref().unwrap();
            assert!(
                number(&bounds.lower).unwrap() < Decimal::ZERO
                    && number(&bounds.upper).unwrap() > Decimal::ZERO
            );
            assert_eq!(out.interval().plan.confidence_level, "0.95");
            if let Some(h) = &interval_hash {
                assert_eq!(out.interval().content_hash(), h);
            } else {
                interval_hash = Some(out.interval().content_hash().to_string());
            }
            let wire = serde_json::to_value(&out).unwrap();
            assert_eq!(wire["approximate"], true);
            assert_eq!(wire["direction"], "baseline_minus_candidate");
            assert_eq!(wire["exceedance_condition"], CONDITION);
            let repeat = a
                .finish_paired_test(
                    ValidationPrimaryLoss::MeanAbsoluteError,
                    minimum,
                    out.reference_visits(),
                    f.reserved() + out.retained_bytes(),
                    &ok,
                )
                .unwrap();
            assert_eq!(serde_json::to_value(repeat).unwrap(), wire);
            assert_eq!(state(&a), before);
        }
    }
}

#[test]
fn all_four_losses_keep_zero_negative_equal_and_no_exceedance_monte_carlo_boundaries() {
    for (kind, loss) in [
        (
            ValidationAdditiveKind::AbsoluteError,
            ValidationPrimaryLoss::MeanAbsoluteError,
        ),
        (
            ValidationAdditiveKind::SquaredError,
            ValidationPrimaryLoss::MeanSquaredError,
        ),
        (ValidationAdditiveKind::Brier, ValidationPrimaryLoss::Brier),
        (
            ValidationAdditiveKind::LogLoss,
            ValidationPrimaryLoss::LogLoss,
        ),
    ] {
        let f = Fixture::constant(&[4; 20], kind, "0.25", "0.75");
        let a = f.complete();
        for (minimum, numerator, greater, equal) in [
            ("0", 1, 0, 0),
            ("0.4999999999999999999999999999", 1, 0, 0),
            ("0.5", 1025, 0, 1024),
            ("0.5000000000000000000000000001", 1025, 1024, 0),
        ] {
            let out = finish(&f, &a, loss, minimum);
            assert_eq!(out.loss(), loss);
            assert_eq!(out.raw_p().unwrap().numerator(), numerator);
            assert_eq!(out.raw_p().unwrap().denominator(), 1025);
            let counts = out.exceedances().unwrap();
            assert_eq!((counts.strictly_greater, counts.equal), (greater, equal));
            if numerator == 1 {
                assert_eq!(out.raw_p().unwrap().display(), "0.000975609756");
            }
        }
    }
    for (left, right, point, equal) in [("0", "0", "0", 1024), ("0.75", "0.25", "-0.5", 0)] {
        let f = Fixture::constant(&[4; 20], ValidationAdditiveKind::AbsoluteError, left, right);
        let a = f.complete();
        let out = finish(&f, &a, ValidationPrimaryLoss::MeanAbsoluteError, "-0.000");
        assert_eq!(out.minimum_improvement(), "0");
        assert_eq!(out.interval().point.value.as_deref(), Some(point));
        assert_eq!(out.raw_p().unwrap().numerator(), 1025);
        assert_eq!(out.raw_p().unwrap().denominator(), 1025);
        assert_eq!(out.exceedances().unwrap().equal, equal);
    }
}

#[test]
fn wrong_primary_loss_and_nonpaired_or_nonadditive_input_cannot_claim_a_test() {
    let loss = ValidationPrimaryLoss::MeanAbsoluteError;
    let f = Fixture::constant(&[4; 20], ValidationAdditiveKind::AbsoluteError, "0", "1");
    for selection in [
        ValidationIntervalSelection::CandidateMean,
        ValidationIntervalSelection::BaselineMean,
    ] {
        let a = f.collector(selection);
        assert_eq!(
            a.finish_paired_test(loss, "0", a.reference_visits(), 0, &ok)
                .unwrap_err()
                .code,
            "unsupported_hypothesis"
        );
    }
    let a = f.collector(ValidationIntervalSelection::PairedImprovement);
    assert_eq!(
        a.finish_paired_test(
            ValidationPrimaryLoss::Brier,
            "0",
            a.reference_visits(),
            0,
            &ok
        )
        .unwrap_err()
        .code,
        "unsupported_hypothesis"
    );
    let bias = Fixture::constant(&[4; 20], ValidationAdditiveKind::Bias, "-1", "1");
    let a = bias.collector(ValidationIntervalSelection::PairedImprovement);
    assert_eq!(
        a.finish_paired_test(loss, "0", a.reference_visits(), 0, &ok)
            .unwrap_err()
            .code,
        "unsupported_hypothesis"
    );
    let single = Fixture::new(
        &[4; 20],
        ValidationAdditiveKind::AbsoluteError,
        &vec![("0".into(), "1".into()); 20],
        true,
        false,
    );
    let a = single.collector(ValidationIntervalSelection::CandidateMean);
    assert_eq!(
        a.finish_paired_test(loss, "0", a.reference_visits(), 0, &ok)
            .unwrap_err()
            .code,
        "unsupported_hypothesis"
    );
    let rows: Vec<_> = (0..80)
        .map(|ordinal| ValidationWeightedReliabilityRow {
            ordinal,
            group_index: ordinal / 4,
            probability: "0.5",
            positive: ordinal % 2 == 0,
        })
        .collect();
    let reliable = prepare_validation_weighted_reliability(
        &f.frame,
        true,
        &rows,
        f.frame.reference_visits(),
        0,
        &ok,
    )
    .unwrap();
    let a = ValidationIntervalAccumulator::new(
        &f.frame,
        ValidationResamplingInput::Reliability(&reliable),
        ValidationIntervalSpec {
            confidence_level: "0.95",
            seed: 42,
            selection: ValidationIntervalSelection::ExpectedCalibrationError,
        },
        reliable.reference_visits(),
        0,
        &ok,
    )
    .unwrap();
    assert_eq!(
        a.finish_paired_test(loss, "0", a.reference_visits(), 0, &ok)
            .unwrap_err()
            .code,
        "unsupported_hypothesis"
    );
    let a = f.collector(ValidationIntervalSelection::PairedImprovement);
    for minimum in ["-0.1", "NaN", "1e-3", "0.00000000000000000000000000001", ""] {
        assert!(
            a.finish_paired_test(loss, minimum, a.reference_visits(), 0, &ok)
                .is_err()
        );
    }
    for label in ["average_precision", "expected_calibration_error", "bias"] {
        assert!(
            serde_json::from_value::<ValidationPrimaryLoss>(Value::String(label.into())).is_err()
        );
    }
}

#[test]
fn incomplete_batch_prefix_is_an_error_and_cannot_become_insufficient_or_a_partial_p() {
    let f = Fixture::constant(&[4; 20], ValidationAdditiveKind::AbsoluteError, "0", "1");
    let mut a = f.collector(ValidationIntervalSelection::PairedImprovement);
    for n in [0, 1, 31] {
        f.fill(&mut a, n);
        let before = state(&a);
        assert_eq!(
            a.finish_paired_test(
                ValidationPrimaryLoss::MeanAbsoluteError,
                "0",
                a.reference_visits(),
                f.reserved(),
                &ok
            )
            .unwrap_err()
            .field,
            "validation_interval_incomplete_batches"
        );
        assert_eq!(state(&a), before);
    }
    f.fill(&mut a, 32);
    assert_eq!(
        finish(&f, &a, ValidationPrimaryLoss::MeanAbsoluteError, "0")
            .raw_p()
            .unwrap()
            .numerator(),
        1
    );
}

#[test]
fn undefined_originals_and_failed_replicates_keep_all_failures_and_never_get_a_raw_p() {
    let error = DomainError::new(
        "numerical_failure",
        "synthetic_loss",
        &"original_failure".repeat(512),
    );
    for failed in [false, true] {
        let frame = frame(&[4; 20]);
        let rows: Vec<_> = (0..80)
            .map(|ordinal| ValidationAdditiveRow {
                ordinal,
                group_index: ordinal / 4,
                candidate: if ordinal < 4 {
                    if failed {
                        ValidationAdditiveValue::NumericalFailure { error: &error }
                    } else {
                        ValidationAdditiveValue::PositiveInfinity
                    }
                } else {
                    ValidationAdditiveValue::Finite { value: "0" }
                },
                baseline: Some(ValidationAdditiveValue::Finite { value: "0" }),
            })
            .collect();
        let input = prepare_validation_additive(
            &frame,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::LogLoss,
                applicable: true,
                paired: true,
            },
            &rows,
            frame.reference_visits(),
            0,
            &ok,
        )
        .unwrap();
        let f = Fixture { frame, input };
        let a = f.complete();
        let out = finish(&f, &a, ValidationPrimaryLoss::LogLoss, "0");
        assert_eq!(out.status(), ValidationIntervalStatus::IncompleteResampling);
        assert!(out.raw_p().is_none() && out.exceedances().is_none());
        assert!(out.interval().point.value.is_none());
        let c = &out.interval().counts;
        assert!(c.finite > 0 && c.finite < 1024);
        if failed {
            assert_eq!(c.numerical_failure + c.finite, 1024);
            assert_eq!(out.interval().point.first_error.as_ref(), Some(&error));
        } else {
            assert_eq!(c.non_finite_difference + c.finite, 1024);
        }
        assert_eq!(out.interval().observations.len(), 1024);
        let wire = serde_json::to_value(&out).unwrap();
        assert!(wire["raw_p"].is_null());
    }
    for applicable in [false, true] {
        let f = Fixture::new(
            &[],
            ValidationAdditiveKind::AbsoluteError,
            &[],
            applicable,
            true,
        );
        let a = f.complete();
        let out = finish(&f, &a, ValidationPrimaryLoss::MeanAbsoluteError, "0");
        assert_eq!(out.status(), ValidationIntervalStatus::IncompleteResampling);
        assert!(out.raw_p().is_none());
        assert_eq!(out.interval().observations.len(), 1024);
        if applicable {
            assert_eq!(out.interval().counts.no_eligible_samples, 1024);
        } else {
            assert_eq!(out.interval().counts.not_applicable, 1024);
        }
    }
}

#[test]
fn finite_original_point_does_not_hide_resampled_arithmetic_failures() {
    let mut values = vec![("0".into(), "0".into()); 20];
    values[0].1 = "10000000000000000000000000000".into();
    let f = Fixture::new(
        &[4; 20],
        ValidationAdditiveKind::SquaredError,
        &values,
        true,
        true,
    );
    let a = f.complete();
    let out = finish(&f, &a, ValidationPrimaryLoss::MeanSquaredError, "0");
    assert_eq!(
        out.interval().point.status,
        ValidationIntervalValueStatus::Finite
    );
    assert_eq!(
        out.interval().point.value.as_deref(),
        Some("500000000000000000000000000")
    );
    assert!(out.interval().counts.numerical_failure > 0 && out.interval().counts.finite > 0);
    assert_eq!(
        out.interval().counts.numerical_failure + out.interval().counts.finite,
        1024
    );
    assert_eq!(out.status(), ValidationIntervalStatus::IncompleteResampling);
    assert!(
        out.raw_p().is_none() && out.exceedances().is_none() && out.interval().bounds.is_none()
    );
}

#[test]
fn original_support_floor_is_preserved_before_any_significance_claim() {
    let mut exact = vec![3; 20];
    exact[..4].fill(4);
    for (counts, expected) in [
        (exact, ValidationIntervalStatus::Computed),
        (vec![3; 20], ValidationIntervalStatus::InsufficientData),
        (vec![4; 19], ValidationIntervalStatus::InsufficientData),
    ] {
        let f = Fixture::constant(&counts, ValidationAdditiveKind::AbsoluteError, "0", "1");
        let a = f.complete();
        let out = finish(&f, &a, ValidationPrimaryLoss::MeanAbsoluteError, "0");
        assert_eq!(out.status(), expected);
        assert_eq!(out.interval().counts.finite, 1024);
        assert_eq!(out.interval().point.value.as_deref(), Some("1"));
        assert_eq!(
            out.raw_p().is_some(),
            expected == ValidationIntervalStatus::Computed
        );
        assert_eq!(
            out.exceedances().is_some(),
            expected == ValidationIntervalStatus::Computed
        );
    }
}

#[test]
fn cancellation_during_centered_scan_or_final_hash_preserves_the_original_complete_prefix() {
    let f = Fixture::constant(&[4; 20], ValidationAdditiveKind::Brier, "0.25", "0.75");
    let a = f.complete();
    let before = state(&a);
    let interval_calls = AtomicUsize::new(0);
    a.finish(a.reference_visits(), f.reserved() + SCRATCH, &|| {
        interval_calls.fetch_add(1, AtomicOrdering::SeqCst);
        ok()
    })
    .unwrap();
    let base = 1 + interval_calls.load(AtomicOrdering::SeqCst); // the paired entry check precedes finish
    let all_calls = AtomicUsize::new(0);
    a.finish_paired_test(
        ValidationPrimaryLoss::Brier,
        "0",
        a.reference_visits(),
        f.reserved(),
        &|| {
            all_calls.fetch_add(1, AtomicOrdering::SeqCst);
            ok()
        },
    )
    .unwrap();
    assert_eq!(all_calls.load(AtomicOrdering::SeqCst), base + 1026);
    for failure in [0, base, base + 511, base + 1023, base + 1024, base + 1025] {
        let calls = AtomicUsize::new(0);
        let error = a
            .finish_paired_test(
                ValidationPrimaryLoss::Brier,
                "0",
                a.reference_visits(),
                f.reserved(),
                &|| {
                    if calls.fetch_add(1, AtomicOrdering::SeqCst) == failure {
                        Err(DomainError::new(
                            "cancelled",
                            "synthetic_check",
                            "cancelled at fixed boundary",
                        ))
                    } else {
                        ok()
                    }
                },
            )
            .unwrap_err();
        assert_eq!(error.code, "cancelled");
        assert_eq!(state(&a), before);
    }
    assert_eq!(
        finish(&f, &a, ValidationPrimaryLoss::Brier, "0")
            .raw_p()
            .unwrap()
            .numerator(),
        1
    );
}

#[test]
fn cumulative_visit_and_byte_budgets_include_paired_output_and_hash_without_mutation() {
    let f = Fixture::constant(&[4; 20], ValidationAdditiveKind::AbsoluteError, "0", "1");
    let a = f.complete();
    let before = state(&a);
    let loss = ValidationPrimaryLoss::MeanAbsoluteError;
    let out = finish(&f, &a, loss, "0");
    let cost = out.reference_visits() - a.reference_visits();
    let maximum = ValidationRules::baseline().maximum_visits;
    let exact = a
        .finish_paired_test(loss, "0", maximum - cost, f.reserved(), &ok)
        .unwrap();
    assert_eq!(exact.reference_visits(), maximum);
    assert_eq!(out.content_hash(), exact.content_hash());
    assert_eq!(
        a.finish_paired_test(loss, "0", maximum - cost + 1, f.reserved(), &ok)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert_eq!(
        a.finish_paired_test(loss, "0", a.reference_visits() - 1, f.reserved(), &ok)
            .unwrap_err()
            .code,
        "context_conflict"
    );
    assert_eq!(
        a.finish_paired_test(loss, "0", a.reference_visits(), usize::MAX, &ok)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    let mut low = 0;
    let mut high = ValidationRules::baseline().maximum_frozen_bytes;
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        match a.finish_paired_test(loss, "0", a.reference_visits(), middle, &ok) {
            Ok(v) => {
                assert_eq!(v.content_hash(), out.content_hash());
                low = middle;
            }
            Err(e) => {
                assert_eq!(e.code, "capacity_exceeded");
                high = middle - 1;
            }
        }
    }
    assert!(low > 0);
    assert!(
        a.finish_paired_test(loss, "0", a.reference_visits(), low, &ok)
            .is_ok()
    );
    assert_eq!(
        a.finish_paired_test(loss, "0", a.reference_visits(), low + 1, &ok)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert_eq!(state(&a), before);
}
