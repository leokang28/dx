//! Real complete mathematical batches and original Holm results; no source/release authority.
use super::*;
use crate::domain::{
    validation_bootstrap::{ValidationBootstrapGroup, prepare_bootstrap_groups},
    validation_holm::{
        ValidationHolmEvidence, calculate_validation_holm, prepare_validation_holm_observation,
    },
    validation_hypotheses::{ValidationHypothesisScope, ValidationPrimaryLoss},
    validation_interval::{ValidationIntervalAccumulator, ValidationIntervalSpec},
    validation_release::ValidationEventDefinition,
    validation_resampling_batch::{ValidationResamplingInput, prepare_validation_resampling_batch},
    validation_scope::ValidationComponent,
    validation_weighted_additive::{
        ValidationAdditiveKind, ValidationAdditiveRow, ValidationAdditiveSpec,
        ValidationAdditiveValue, prepare_validation_additive,
    },
};
use ValidationInferenceGap::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn ok() -> Result<()> {
    Ok(())
}
fn plan(count: usize) -> ValidationHypothesisPlan {
    let mut p = crate::domain::validation_hypotheses::tests::fixture(count);
    for h in &mut p.families[0].hypotheses {
        h.minimum_improvement = "0".into();
    }
    p
}
fn conditions(p: &ValidationHypothesisPlan) -> ValidationReleaseConditions {
    let mut c = crate::application::validation_release_binding::tests::fixture().0;
    c.primary_loss = ValidationPrimaryLoss::MeanSquaredError;
    c.event = ValidationEventDefinition::NotApplicable {};
    c.required_hypothesis_ids = vec![p.families[0].hypotheses[0].hypothesis_id.clone()];
    c
}
#[derive(Clone, Copy)]
enum Shape {
    Gain,
    Loss,
    Zero,
    Split,
    Failure,
}
fn accumulator(
    samples: usize,
    groups: usize,
    shape: Shape,
    seed: u64,
) -> ValidationIntervalAccumulator {
    let frame = prepare_bootstrap_groups(
        &"a".repeat(64),
        &(0..groups)
            .map(|i| ValidationBootstrapGroup {
                group_id: format!("{:064x}", i + 1),
                selected_rows: samples / groups,
            })
            .collect::<Vec<_>>(),
        0,
        0,
        &ok,
    )
    .unwrap();
    let failure = DomainError::new(
        "numerical_failure",
        "original_loss",
        "original synthetic row overflow",
    );
    let rows: Vec<_> = (0..samples)
        .map(|ordinal| ValidationAdditiveRow {
            ordinal,
            group_index: ordinal / (samples / groups),
            candidate: match shape {
                Shape::Loss => ValidationAdditiveValue::Finite { value: "2" },
                Shape::Zero => ValidationAdditiveValue::Finite { value: "1" },
                Shape::Failure if ordinal == 0 => {
                    ValidationAdditiveValue::NumericalFailure { error: &failure }
                }
                _ => ValidationAdditiveValue::Finite { value: "0" },
            },
            baseline: Some(ValidationAdditiveValue::Finite {
                value: if matches!(shape, Shape::Split) {
                    if ordinal < samples / 2 { "0" } else { "2" }
                } else {
                    "1"
                },
            }),
        })
        .collect();
    let prepared = prepare_validation_additive(
        &frame,
        ValidationAdditiveSpec {
            kind: ValidationAdditiveKind::SquaredError,
            applicable: true,
            paired: true,
        },
        &rows,
        frame.reference_visits(),
        0,
        &ok,
    )
    .unwrap();
    let input = ValidationResamplingInput::Additive(&prepared);
    let mut acc = ValidationIntervalAccumulator::new(
        &frame,
        input,
        ValidationIntervalSpec {
            confidence_level: "0.95",
            seed,
            selection: ValidationIntervalSelection::PairedImprovement,
        },
        prepared.reference_visits(),
        0,
        &ok,
    )
    .unwrap();
    for index in 0..32 {
        let b = prepare_validation_resampling_batch(
            &frame,
            input,
            seed,
            index,
            acc.reference_visits(),
            acc.retained_bytes(),
            &ok,
        )
        .unwrap();
        acc.accept_batch(
            &b,
            b.reference_visits(),
            frame.retained_bytes() + prepared.retained_bytes(),
            &ok,
        )
        .unwrap();
    }
    acc
}
fn paired(acc: &ValidationIntervalAccumulator, minimum: &str) -> ValidationPairedTestResult {
    acc.finish_paired_test(
        ValidationPrimaryLoss::MeanSquaredError,
        minimum,
        acc.reference_visits(),
        0,
        &ok,
    )
    .unwrap()
}
fn observe(
    p: &ValidationHypothesisPlan,
    index: usize,
    pair: Option<&ValidationPairedTestResult>,
) -> ValidationHolmObservation {
    let error = DomainError::new(
        "unsupported_source",
        "original_baseline",
        "historical source unavailable",
    );
    prepare_validation_holm_observation(
        p,
        &p.families[0].hypotheses[index].hypothesis_id,
        pair.map_or(
            ValidationHolmEvidence::Unavailable(&error),
            ValidationHolmEvidence::Paired,
        ),
        pair.map_or(0, |p| p.reference_visits()),
        0,
        &ok,
    )
    .unwrap()
}
fn capture(
    p: &ValidationHypothesisPlan,
    original: &ValidationHolmObservation,
    pair: Option<&ValidationPairedTestResult>,
) -> ValidationInferenceObservation {
    capture_validation_inference_observation(
        p,
        original,
        pair,
        original
            .reference_visits()
            .max(pair.map_or(0, |p| p.reference_visits())),
        0,
        &ok,
    )
    .unwrap()
}
fn holm(
    p: &ValidationHypothesisPlan,
    observations: &[ValidationHolmObservation],
) -> ValidationHolmResult {
    calculate_validation_holm(
        p,
        observations,
        observations
            .iter()
            .map(|o| o.reference_visits())
            .max()
            .unwrap(),
        0,
        &ok,
    )
    .unwrap()
}
fn assess<'a>(
    p: &ValidationHypothesisPlan,
    c: &ValidationReleaseConditions,
    h: &'a ValidationHolmResult,
    observations: &[&'a ValidationInferenceObservation],
) -> ValidationReleaseInference<'a> {
    let visits = observations
        .iter()
        .map(|o| o.reference_visits())
        .max()
        .unwrap_or(0)
        .max(h.reference_visits());
    assess_validation_release_inference(p, c, h, observations, visits, 0, &ok).unwrap()
}

/// Shared real mathematical evidence for conclusion composition; never actual source qualification.
pub(crate) fn with_conclusion_fixture(
    event: bool,
    required_extra: bool,
    run: impl FnOnce(&ValidationReleaseConditions, &ValidationReleaseInference<'_>),
) {
    let p = plan(2);
    let mut c = conditions(&p);
    if event {
        c.event = ValidationEventDefinition::ContinuousEvent {
            threshold: crate::domain::comparison_rules::ComparisonThreshold {
                comparison: crate::domain::research_request::ResearchComparison::Ge,
                threshold: "2".into(),
            },
        };
    }
    if required_extra {
        c.required_hypothesis_ids
            .push(p.families[0].hypotheses[1].hypothesis_id.clone());
    }
    let pair = paired(&accumulator(80, 20, Shape::Gain, 42), "0");
    let observations = [observe(&p, 0, Some(&pair)), observe(&p, 1, None)];
    let captured = [
        capture(&p, &observations[0], Some(&pair)),
        capture(&p, &observations[1], None),
    ];
    let h = holm(&p, &observations);
    let result = assess(&p, &c, &h, &[&captured[0], &captured[1]]);
    run(&c, &result);
}

#[test]
fn exact_28_digit_minimum_keeps_strict_point_and_interval_boundaries() {
    let acc = accumulator(80, 20, Shape::Gain, 42);
    // Independent exact integer fractions around one; all three display as1 atQ12.
    for (minimum, expected) in [
        ("0.9999999999999999999999999999", true),
        ("1", false),
        ("1.0000000000000000000000000001", false),
    ] {
        let mut p = plan(1);
        p.families[0].hypotheses[0].minimum_improvement = minimum.into();
        let pair = paired(&acc, minimum);
        let original = observe(&p, 0, Some(&pair));
        let input = capture(&p, &original, Some(&pair));
        let h = holm(&p, &[original]);
        let result = assess(&p, &conditions(&p), &h, &[&input]);
        assert_eq!(result.required_conditions_met(), expected);
        let gaps = &result.hypotheses()[0].gaps;
        assert_eq!(gaps.contains(&PointDoesNotExceedMinimum), !expected);
        assert_eq!(gaps.contains(&IntervalDoesNotExceedMinimum), !expected);
        assert_eq!(input.interval().unwrap().point.value.as_deref(), Some("1"));
        assert_eq!(
            input.interval().unwrap().bounds.as_ref().unwrap().lower,
            "1"
        );
        assert_eq!(input.interval().unwrap().counts.finite, 1024);
    }
}

#[test]
fn complete_extra_negative_and_missing_hypotheses_remain_even_when_required_passes() {
    let p = plan(3);
    let gain = paired(&accumulator(80, 20, Shape::Gain, 42), "0");
    let loss = paired(&accumulator(80, 20, Shape::Loss, 42), "0");
    let originals = [
        observe(&p, 0, Some(&gain)),
        observe(&p, 1, Some(&loss)),
        observe(&p, 2, None),
    ];
    let inputs = [
        capture(&p, &originals[0], Some(&gain)),
        capture(&p, &originals[1], Some(&loss)),
        capture(&p, &originals[2], None),
    ];
    let h = holm(&p, &originals);
    let mut c = conditions(&p);
    let result = assess(&p, &c, &h, &[&inputs[2], &inputs[0], &inputs[1]]);
    assert!(result.required_conditions_met());
    assert_eq!(result.hypotheses().len(), 3);
    assert_eq!(result.original().families()[0].family_size, 3);
    let negative = result
        .hypotheses()
        .iter()
        .find(|v| v.original.hypothesis.hypothesis_id.ends_with("01"))
        .unwrap();
    assert_eq!(
        negative.interval.interval().unwrap().point.value.as_deref(),
        Some("-1")
    );
    assert_eq!(
        negative.gaps,
        [
            PointDoesNotExceedMinimum,
            IntervalDoesNotExceedMinimum,
            HolmNotRejected
        ]
    );
    let missing = result
        .hypotheses()
        .iter()
        .find(|v| v.original.hypothesis.hypothesis_id.ends_with("02"))
        .unwrap();
    assert_eq!(
        missing.gaps,
        [OriginalPairedResultUnavailable, HolmNotComputable]
    );
    assert!(missing.original.raw_p.is_none());
    assert_eq!(missing.original.work_p.numerator(), 1025);
    assert!(
        matches!(missing.interval.original(), ValidationHolmEvidenceSummary::Unavailable { error } if error.field == "original_baseline")
    );
    c.required_hypothesis_ids = p.families[0]
        .hypotheses
        .iter()
        .map(|v| v.hypothesis_id.clone())
        .collect();
    assert!(!assess(&p, &c, &h, &inputs.iter().collect::<Vec<_>>()).required_conditions_met());
}

#[test]
fn positive_point_and_holm_rejection_do_not_replace_an_interval_crossing_the_minimum() {
    let mut p = plan(1);
    p.families[0].alpha = "0.99".into();
    p.families[0].hypotheses[0].minimum_improvement = "0.8".into();
    let pair = paired(&accumulator(80, 20, Shape::Split, 42), "0.8");
    let original = observe(&p, 0, Some(&pair));
    let input = capture(&p, &original, Some(&pair));
    let h = holm(&p, &[original]);
    assert_eq!(pair.interval().point.value.as_deref(), Some("1"));
    assert!(
        number(&pair.interval().bounds.as_ref().unwrap().lower).unwrap() < number("0.8").unwrap()
    );
    assert!(h.families()[0].hypotheses[0].reject_null);
    let result = assess(&p, &conditions(&p), &h, &[&input]);
    assert_eq!(result.hypotheses()[0].gaps, [IntervalDoesNotExceedMinimum]);
    assert!(!result.required_conditions_met());
}

#[test]
fn zero_effect_and_unavailable_point_are_not_missing_value_defaults() {
    let p = plan(1);
    for shape in [Shape::Zero, Shape::Failure] {
        let pair = paired(&accumulator(80, 20, shape, 42), "0");
        let original = observe(&p, 0, Some(&pair));
        let input = capture(&p, &original, Some(&pair));
        let h = holm(&p, &[original]);
        let result = assess(&p, &conditions(&p), &h, &[&input]);
        let gaps = &result.hypotheses()[0].gaps;
        assert!(!result.required_conditions_met());
        if matches!(shape, Shape::Zero) {
            assert_eq!(input.interval().unwrap().point.value.as_deref(), Some("0"));
            assert_eq!(
                gaps,
                &[
                    PointDoesNotExceedMinimum,
                    IntervalDoesNotExceedMinimum,
                    HolmNotRejected
                ]
            );
        } else {
            assert!(gaps.contains(&IncompleteResampling));
            assert!(gaps.contains(&PointUnavailable));
            assert!(gaps.contains(&IntervalUnavailable));
            assert!(gaps.contains(&HolmNotComputable));
            let i = input.interval().unwrap();
            assert!(i.point.value.is_none());
            assert!(i.counts.numerical_failure > 0);
            assert_eq!(i.point.first_error.as_ref().unwrap().field, "original_loss");
            assert_eq!(
                serde_json::to_value(&i.counts).unwrap(),
                serde_json::to_value(&pair.interval().counts).unwrap()
            );
        }
    }
}

#[test]
fn original_support_and_higher_protocol_minima_preserve_every_independent_failure() {
    let p = plan(1);
    for (samples, groups) in [(40, 10), (80, 20)] {
        let pair = paired(&accumulator(samples, groups, Shape::Gain, 42), "0");
        let original = observe(&p, 0, Some(&pair));
        let input = capture(&p, &original, Some(&pair));
        let h = holm(&p, &[original]);
        let mut c = conditions(&p);
        c.evaluation.minimum_samples = 81;
        c.evaluation.minimum_groups = 21;
        let result = assess(&p, &c, &h, &[&input]);
        let gaps = &result.hypotheses()[0].gaps;
        assert!(gaps.contains(&InsufficientSamples));
        assert!(gaps.contains(&InsufficientGroups));
        assert_eq!(gaps.contains(&IntervalUnavailable), samples == 40);
        assert_eq!(gaps.contains(&HolmNotComputable), samples == 40);
        assert_eq!(input.interval().unwrap().support.eligible_samples, samples);
        assert_eq!(input.interval().unwrap().support.groups, groups);
    }
}

#[test]
fn exact_holm_ratio_and_family_resolution_cannot_be_replaced_by_display_p() {
    let pair = paired(&accumulator(80, 20, Shape::Gain, 42), "0");
    for (count, alpha, expected) in [
        (1, "0.000975609756", false),
        (1, "0.000975609757", true),
        (64, "0.05", false),
    ] {
        let mut p = plan(count);
        p.families[0].alpha = alpha.into();
        let originals: Vec<_> = (0..count).map(|i| observe(&p, i, Some(&pair))).collect();
        let inputs: Vec<_> = originals
            .iter()
            .map(|o| capture(&p, o, Some(&pair)))
            .collect();
        let h = holm(&p, &originals);
        let result = assess(
            &p,
            &conditions(&p),
            &h,
            &inputs.iter().rev().collect::<Vec<_>>(),
        );
        assert_eq!(result.required_conditions_met(), expected);
        assert_eq!(result.hypotheses().len(), count);
        for row in result.hypotheses() {
            assert_eq!(row.original.raw_p.as_ref().unwrap().numerator(), 1);
            assert_eq!(row.original.adjusted_p.numerator(), count);
            assert_eq!(
                row.gaps.contains(&InsufficientMonteCarloResolution),
                !expected
            );
            assert!(!row.gaps.contains(&HolmNotRejected));
        }
    }
}

#[test]
fn compact_capture_requires_the_exact_original_pair_and_complete_declared_identity() {
    let p = plan(1);
    let pair = paired(&accumulator(80, 20, Shape::Gain, 42), "0");
    let other = paired(&accumulator(80, 20, Shape::Gain, 43), "0");
    let original = observe(&p, 0, Some(&pair));
    let failed = observe(&p, 0, None);
    let visits = original.reference_visits().max(other.reference_visits());
    for (o, value) in [
        (&original, None),
        (&original, Some(&other)),
        (&failed, Some(&pair)),
    ] {
        assert_eq!(
            capture_validation_inference_observation(&p, o, value, visits, 0, &ok)
                .unwrap_err()
                .code,
            "context_conflict"
        );
    }
    for index in 0..7 {
        let mut changed = p.clone();
        let h = &mut changed.families[0].hypotheses[0];
        match index {
            0 => {
                h.scope = ValidationHypothesisScope::ScenarioTest {
                    scenario_id: "different".into(),
                }
            }
            1 => h.candidate = ValidationComponent::B4,
            2 => h.baseline = ValidationComponent::B0Random,
            3 => h.minimum_improvement = "0.0000000000000000000000000001".into(),
            4 => h.loss = ValidationPrimaryLoss::Brier,
            5 => changed.confidence_level = "0.9".into(),
            _ => changed.families[0].alpha = "0.01".into(),
        }
        assert_eq!(
            capture_validation_inference_observation(
                &changed,
                &original,
                Some(&pair),
                visits,
                0,
                &ok
            )
            .unwrap_err()
            .code,
            "context_conflict"
        );
    }
    let input = capture(&p, &original, Some(&pair));
    assert!(input.retained_bytes() < pair.retained_bytes());
    assert_eq!(input.interval().unwrap().seed, format!("{:016x}", 42));
    assert_eq!(input.interval().unwrap().scope_hash, "a".repeat(64));
}

#[test]
fn full_gate_rejects_missing_duplicate_extra_changed_plan_or_substituted_observations() {
    let p = plan(2);
    let pair = paired(&accumulator(80, 20, Shape::Gain, 42), "0");
    let originals = [observe(&p, 0, Some(&pair)), observe(&p, 1, None)];
    let inputs = [
        capture(&p, &originals[0], Some(&pair)),
        capture(&p, &originals[1], None),
    ];
    let replacement = observe(&p, 1, Some(&pair));
    let substitute = capture(&p, &replacement, Some(&pair));
    let h = holm(&p, &originals);
    let visits = h.reference_visits().max(substitute.reference_visits());
    for values in [
        vec![&inputs[0]],
        vec![&inputs[0], &inputs[0]],
        vec![&inputs[0], &inputs[1], &inputs[1]],
        vec![&inputs[0], &substitute],
    ] {
        assert_eq!(
            assess_validation_release_inference(&p, &conditions(&p), &h, &values, visits, 0, &ok)
                .unwrap_err()
                .code,
            "context_conflict"
        );
    }
    let mut changed = p.clone();
    changed.families[0].alpha = "0.2".into();
    assert_eq!(
        assess_validation_release_inference(
            &changed,
            &conditions(&p),
            &h,
            &[&inputs[0], &inputs[1]],
            visits,
            0,
            &ok
        )
        .unwrap_err()
        .code,
        "context_conflict"
    );
    let mut c = conditions(&p);
    c.required_hypothesis_ids = vec!["nonexistent".into()];
    assert_eq!(
        assess_validation_release_inference(&p, &c, &h, &[&inputs[0], &inputs[1]], visits, 0, &ok)
            .unwrap_err()
            .code,
        "context_conflict"
    );
}

#[test]
fn same_complete_inputs_normalize_order_preserve_originals_and_share_capacity_and_cancellation() {
    let p = plan(2);
    let pair = paired(&accumulator(80, 20, Shape::Gain, 42), "0");
    let original = [observe(&p, 0, Some(&pair)), observe(&p, 1, Some(&pair))];
    let inputs = [
        capture(&p, &original[0], Some(&pair)),
        capture(&p, &original[1], Some(&pair)),
    ];
    let h = holm(&p, &original);
    let c = conditions(&p);
    let refs = [&inputs[0], &inputs[1]];
    let before = content_hash(&(&p, &c, &pair, &original, &inputs, &h)).unwrap();
    let visits = h
        .reference_visits()
        .max(inputs.iter().map(|i| i.reference_visits()).max().unwrap());
    let calls = AtomicUsize::new(0);
    let result = assess_validation_release_inference(&p, &c, &h, &refs, visits, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        ok()
    })
    .unwrap();
    let checks = calls.load(Ordering::SeqCst);
    let held = result.retained_bytes();
    let mut equivalent = p.clone();
    equivalent.families[0].hypotheses.reverse();
    equivalent.confidence_level = "0.950000".into();
    assert_eq!(
        result.content_hash(),
        assess(&equivalent, &c, &h, &[&inputs[1], &inputs[0]]).content_hash()
    );
    for stop in [0, checks / 2, checks - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            assess_validation_release_inference(&p, &c, &h, &refs, visits, held, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(DomainError::new("cancelled", "test", "stop"))
                } else {
                    ok()
                }
            })
            .unwrap_err()
            .code,
            "cancelled"
        );
    }
    let used = result.reference_visits() - visits;
    let maximum = ValidationRules::baseline().maximum_visits;
    assert_eq!(
        assess_validation_release_inference(&p, &c, &h, &refs, maximum - used, held, &ok)
            .unwrap()
            .reference_visits(),
        maximum
    );
    assert_eq!(
        assess_validation_release_inference(&p, &c, &h, &refs, maximum - used + 1, held, &ok)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert_eq!(
        assess_validation_release_inference(&p, &c, &h, &refs, visits - 1, held, &ok)
            .unwrap_err()
            .code,
        "context_conflict"
    );
    let (mut low, mut high) = (held, ValidationRules::baseline().maximum_frozen_bytes);
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        match assess_validation_release_inference(&p, &c, &h, &refs, visits, mid, &ok) {
            Ok(v) => {
                assert_eq!(v.content_hash(), result.content_hash());
                low = mid;
            }
            Err(e) => {
                assert_eq!(e.code, "capacity_exceeded");
                high = mid;
            }
        }
    }
    assert!(assess_validation_release_inference(&p, &c, &h, &refs, visits, low, &ok).is_ok());
    assert_eq!(
        assess_validation_release_inference(&p, &c, &h, &refs, visits, high, &ok)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert_eq!(
        assess_validation_release_inference(&p, &c, &h, &refs, visits, usize::MAX, &ok)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert_eq!(
        content_hash(&(&p, &c, &pair, &original, &inputs, &h)).unwrap(),
        before
    );
}

#[test]
fn capture_is_atomic_on_cancelled_capacity_and_stale_visit_prefix() {
    let p = plan(1);
    let pair = paired(&accumulator(80, 20, Shape::Gain, 42), "0");
    let original = observe(&p, 0, Some(&pair));
    let before = content_hash(&(&p, &pair, &original)).unwrap();
    let visits = original.reference_visits();
    let calls = AtomicUsize::new(0);
    let out =
        capture_validation_inference_observation(&p, &original, Some(&pair), visits, 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            ok()
        })
        .unwrap();
    let checks = calls.load(Ordering::SeqCst);
    for stop in [0, checks / 2, checks - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            capture_validation_inference_observation(
                &p,
                &original,
                Some(&pair),
                visits,
                0,
                &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(DomainError::new("cancelled", "test", "stop"))
                    } else {
                        ok()
                    }
                }
            )
            .unwrap_err()
            .code,
            "cancelled"
        );
    }
    assert_eq!(
        capture_validation_inference_observation(&p, &original, Some(&pair), visits - 1, 0, &ok)
            .unwrap_err()
            .code,
        "context_conflict"
    );
    let maximum = ValidationRules::baseline().maximum_visits;
    let used = out.reference_visits() - visits;
    assert_eq!(
        capture_validation_inference_observation(
            &p,
            &original,
            Some(&pair),
            maximum - used,
            0,
            &ok
        )
        .unwrap()
        .reference_visits(),
        maximum
    );
    assert_eq!(
        capture_validation_inference_observation(
            &p,
            &original,
            Some(&pair),
            maximum - used + 1,
            0,
            &ok
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    assert_eq!(
        capture_validation_inference_observation(
            &p,
            &original,
            Some(&pair),
            visits,
            usize::MAX,
            &ok
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    assert_eq!(content_hash(&(&p, &pair, &original)).unwrap(), before);
}

#[test]
fn independent_families_keep_their_own_alpha_scope_components_and_required_status() {
    let mut p = plan(1);
    let mut family = p.families[0].clone();
    family.family_id = "sensitivity".into();
    family.alpha = "0.000975609756".into();
    let hypothesis = &mut family.hypotheses[0];
    hypothesis.hypothesis_id = "extra-window".into();
    hypothesis.scope = ValidationHypothesisScope::ScenarioTest {
        scenario_id: "window".into(),
    };
    hypothesis.baseline = ValidationComponent::B0Historical;
    p.families.push(family);
    let pair = paired(&accumulator(80, 20, Shape::Gain, 42), "0");
    let first = observe(&p, 0, Some(&pair));
    let second = prepare_validation_holm_observation(
        &p,
        "extra-window",
        ValidationHolmEvidence::Paired(&pair),
        pair.reference_visits(),
        0,
        &ok,
    )
    .unwrap();
    let inputs = [
        capture(&p, &first, Some(&pair)),
        capture(&p, &second, Some(&pair)),
    ];
    let h = holm(&p, &[first, second]);
    let mut c = conditions(&p);
    let result = assess(&p, &c, &h, &[&inputs[1], &inputs[0]]);
    assert_eq!(result.original().families().len(), 2);
    assert_eq!(result.hypotheses().len(), 2);
    assert!(result.required_conditions_met());
    let extra = result
        .hypotheses()
        .iter()
        .find(|h| h.family_id == "sensitivity")
        .unwrap();
    assert!(!extra.required);
    assert_eq!(extra.gaps, [InsufficientMonteCarloResolution]);
    assert_eq!(
        extra.original.hypothesis.scope,
        p.families[1].hypotheses[0].scope
    );
    assert_eq!(
        extra.original.hypothesis.baseline,
        ValidationComponent::B0Historical
    );
    assert_eq!(extra.original.adjusted_p.numerator(), 1);
    assert_eq!(extra.original.adjusted_p.denominator(), 1025);
    c.required_hypothesis_ids.push("extra-window".into());
    assert!(!assess(&p, &c, &h, &[&inputs[0], &inputs[1]]).required_conditions_met());
}

#[test]
fn valid_additional_required_loss_keeps_its_original_contract_and_failure() {
    let (mut conditions, manifest, mut plan) =
        crate::application::validation_release_binding::tests::fixture();
    let mut extra = plan.families[0].hypotheses[0].clone();
    extra.hypothesis_id = "extra-log-loss".into();
    extra.loss = ValidationPrimaryLoss::LogLoss;
    extra.minimum_improvement = "0.0000000000000000000000000001".into();
    conditions
        .required_hypothesis_ids
        .push(extra.hypothesis_id.clone());
    plan.families[0].hypotheses.push(extra.clone());
    // Four primary Brier controls remain required; the extra LogLoss is independently legal.
    crate::application::validation_release_binding::validate_release_binding(
        &conditions,
        &manifest,
        &plan,
        &ValidationRules::baseline(),
    )
    .unwrap();
    let original: Vec<_> = (0..5).map(|i| observe(&plan, i, None)).collect();
    let inputs: Vec<_> = original.iter().map(|o| capture(&plan, o, None)).collect();
    let corrected = holm(&plan, &original);
    let before = content_hash(&(&plan, &conditions, &corrected, &inputs)).unwrap();
    let result = assess(
        &plan,
        &conditions,
        &corrected,
        &inputs.iter().collect::<Vec<_>>(),
    );
    assert_eq!(result.hypotheses().len(), 5);
    assert!(!result.required_conditions_met());
    let actual = result
        .hypotheses()
        .iter()
        .find(|h| h.original.hypothesis.hypothesis_id == extra.hypothesis_id)
        .unwrap();
    assert!(actual.required);
    assert_eq!(actual.original.hypothesis, extra);
    assert_eq!(
        actual.gaps,
        [OriginalPairedResultUnavailable, HolmNotComputable]
    );
    assert!(actual.original.raw_p.is_none());
    assert_eq!(actual.original.work_p.numerator(), 1025);
    assert_eq!(
        content_hash(&(&plan, &conditions, &corrected, &inputs)).unwrap(),
        before
    );
}
