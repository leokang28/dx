use super::*;
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_trigger::ComparisonTriggerPolicy,
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
    validation_bootstrap::{ValidationBootstrapGroup, prepare_bootstrap_groups},
    validation_resampling_batch::prepare_validation_resampling_batch,
    validation_weighted_additive::{
        ValidationAdditiveKind, ValidationAdditiveRow, ValidationAdditiveSpec,
        ValidationAdditiveValue, ValidationPreparedAdditive, prepare_validation_additive,
    },
    validation_weighted_ranking::{
        ValidationPreparedWeightedRanking, ValidationWeightedRankingRow,
        prepare_validation_weighted_ranking,
    },
    validation_weighted_reliability::{
        ValidationPreparedWeightedReliability, ValidationWeightedReliabilityRow,
        prepare_validation_weighted_reliability,
    },
};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
fn ok() -> Result<()> {
    Ok(())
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
fn policy() -> ComparisonTriggerPolicy {
    ComparisonTriggerPolicy::new(
        &ResearchTarget {
            horizon: 3,
            metric: ResearchMetric::Outcome {
                target: OutcomeTarget::AnalysisPriceReturn,
            },
            response: ResearchResponse::Binary {
                comparison: ResearchComparison::Ge,
                threshold: "0.5".into(),
            },
        },
        &ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: "0.5".into(),
        },
        None,
        &ComparisonRules::baseline(),
    )
    .unwrap()
}
fn reference() -> Value {
    serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_interval_reference.json"
    ))
    .unwrap()
}
struct Inputs {
    frame: ValidationBootstrapGroups,
    additive: ValidationPreparedAdditive,
    ranking: ValidationPreparedWeightedRanking,
    reliability: ValidationPreparedWeightedReliability,
    visits: usize,
}
impl Inputs {
    fn new() -> Self {
        let frame = frame(&[4; 20]);
        let values: Vec<_> = (0..80usize)
            .map(|i| {
                (
                    (i / 4).to_string(),
                    (20 - i / 4).to_string(),
                    Decimal::from_i128_with_scale((2 * (i / 4) as i128 + 1) * 25_000_000_000, 12)
                        .normalize()
                        .to_string(),
                )
            })
            .collect();
        let rows: Vec<_> = values
            .iter()
            .enumerate()
            .map(|(ordinal, (a, b, _))| ValidationAdditiveRow {
                ordinal,
                group_index: ordinal / 4,
                candidate: ValidationAdditiveValue::Finite { value: a },
                baseline: Some(ValidationAdditiveValue::Finite { value: b }),
            })
            .collect();
        let additive = prepare_validation_additive(
            &frame,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::AbsoluteError,
                applicable: true,
                paired: true,
            },
            &rows,
            frame.reference_visits(),
            0,
            &ok,
        )
        .unwrap();
        let rows: Vec<_> = values
            .iter()
            .enumerate()
            .map(|(ordinal, (score, _, _))| ValidationWeightedRankingRow {
                ordinal,
                group_index: ordinal / 4,
                score,
                positive: (ordinal / 4).is_multiple_of(3),
            })
            .collect();
        let ranking = prepare_validation_weighted_ranking(
            &frame,
            &policy(),
            &rows,
            additive.reference_visits(),
            additive.retained_bytes(),
            &ok,
        )
        .unwrap();
        let rows: Vec<_> = values
            .iter()
            .enumerate()
            .map(
                |(ordinal, (_, _, probability))| ValidationWeightedReliabilityRow {
                    ordinal,
                    group_index: ordinal / 4,
                    probability,
                    positive: (ordinal / 4).is_multiple_of(3),
                },
            )
            .collect();
        let reliability = prepare_validation_weighted_reliability(
            &frame,
            true,
            &rows,
            ranking.reference_visits(),
            additive.retained_bytes() + ranking.retained_bytes(),
            &ok,
        )
        .unwrap();
        let visits = reliability.reference_visits();
        Self {
            frame,
            additive,
            ranking,
            reliability,
            visits,
        }
    }
    fn all(
        &self,
    ) -> [(
        ValidationResamplingInput<'_>,
        Vec<(ValidationIntervalSelection, &'static str)>,
    ); 3] {
        use ValidationIntervalSelection::*;
        [
            (
                ValidationResamplingInput::Additive(&self.additive),
                vec![
                    (CandidateMean, "candidate"),
                    (BaselineMean, "baseline"),
                    (PairedImprovement, "improvement"),
                ],
            ),
            (
                ValidationResamplingInput::Ranking(&self.ranking),
                vec![(AveragePrecision, "ap")],
            ),
            (
                ValidationResamplingInput::Reliability(&self.reliability),
                vec![(ExpectedCalibrationError, "ece")],
            ),
        ]
    }
    fn reserved(&self) -> usize {
        self.frame.retained_bytes()
            + self.additive.retained_bytes()
            + self.ranking.retained_bytes()
            + self.reliability.retained_bytes()
            + 16 * 1024
    }
}
fn collector(
    f: &ValidationBootstrapGroups,
    input: ValidationResamplingInput<'_>,
    selection: ValidationIntervalSelection,
    seed: u64,
    confidence: &str,
    visits: usize,
    reserved: usize,
) -> ValidationIntervalAccumulator {
    ValidationIntervalAccumulator::new(
        f,
        input,
        ValidationIntervalSpec {
            confidence_level: confidence,
            seed,
            selection,
        },
        visits,
        reserved,
        &ok,
    )
    .unwrap()
}
fn fill(
    f: &ValidationBootstrapGroups,
    input: ValidationResamplingInput<'_>,
    acc: &mut ValidationIntervalAccumulator,
    seed: u64,
    reserved: usize,
) {
    for index in 0..32 {
        let b = prepare_validation_resampling_batch(
            f,
            input,
            seed,
            index,
            acc.reference_visits(),
            reserved + acc.retained_bytes(),
            &ok,
        )
        .unwrap();
        acc.accept_batch(
            &b,
            b.reference_visits(),
            reserved + input.retained_bytes() + f.retained_bytes(),
            &ok,
        )
        .unwrap();
    }
}
fn state(acc: &ValidationIntervalAccumulator) -> Value {
    serde_json::to_value((
        &acc.observations,
        &acc.batch_hashes,
        &acc.counts,
        &acc.prefix_hash,
        acc.reference_visits,
    ))
    .unwrap()
}
fn constant(f: &ValidationBootstrapGroups, applicable: bool) -> ValidationPreparedAdditive {
    let rows: Vec<_> = f
        .groups()
        .iter()
        .enumerate()
        .flat_map(|(group, g)| std::iter::repeat_n(group, g.selected_rows))
        .enumerate()
        .map(|(ordinal, group_index)| ValidationAdditiveRow {
            ordinal,
            group_index,
            candidate: if applicable {
                ValidationAdditiveValue::Finite { value: "0" }
            } else {
                ValidationAdditiveValue::NotApplicable
            },
            baseline: Some(if applicable {
                ValidationAdditiveValue::Finite { value: "0" }
            } else {
                ValidationAdditiveValue::NotApplicable
            }),
        })
        .collect();
    prepare_validation_additive(
        f,
        ValidationAdditiveSpec {
            kind: ValidationAdditiveKind::AbsoluteError,
            applicable,
            paired: true,
        },
        &rows,
        f.reference_visits(),
        0,
        &ok,
    )
    .unwrap()
}

#[test]
fn exact_tail_integer_ranks_match_independent_fraction_boundaries_without_quantization() {
    let f = reference();
    assert_eq!(f["synthetic"], true);
    for expected in f["plans"].as_array().unwrap() {
        let plan = validation_nearest_rank_plan(expected["confidence"].as_str().unwrap()).unwrap();
        assert_eq!(
            plan.lower_rank as u64,
            expected["lower_rank"].as_u64().unwrap()
        );
        assert_eq!(
            plan.upper_rank as u64,
            expected["upper_rank"].as_u64().unwrap()
        );
        assert_eq!(plan.replicates, 1024);
        for (n, key) in [
            (&plan.lower_tail_numerator, "lower_tail"),
            (&plan.upper_tail_numerator, "upper_tail"),
        ] {
            let actual = n.parse::<u128>().unwrap();
            let d = plan.tail_denominator.parse::<u128>().unwrap();
            // Reduce before comparison: multiplying two full28-digit denominators could overflow.
            fn gcd(mut a: u128, mut b: u128) -> u128 {
                while b != 0 {
                    let r = a % b;
                    a = b;
                    b = r;
                }
                a
            }
            let g = gcd(actual, d);
            assert_eq!((actual / g).to_string(), expected[key][0].as_str().unwrap());
            assert_eq!((d / g).to_string(), expected[key][1].as_str().unwrap());
        }
    }
    assert_eq!(
        validation_nearest_rank_plan("0.9980468749999998")
            .unwrap()
            .lower_rank,
        2
    );
    assert_eq!(
        validation_nearest_rank_plan("0.998046875")
            .unwrap()
            .lower_rank,
        1
    );
    assert_eq!(
        validation_nearest_rank_plan("0.9492187499999999999999999999")
            .unwrap()
            .lower_rank,
        27
    );
    assert_eq!(
        validation_nearest_rank_plan("0.94921875")
            .unwrap()
            .lower_rank,
        26
    );
    assert_eq!(
        validation_nearest_rank_plan("0.9500000000000000000000000000").unwrap(),
        validation_nearest_rank_plan("0.95").unwrap()
    );
    for invalid in [
        "0",
        "1",
        "-0.1",
        "1.1",
        "NaN",
        "1e-1",
        "0.12345678901234567890123456789",
    ] {
        assert!(validation_nearest_rank_plan(invalid).is_err());
    }
}

#[test]
fn all_five_selections_keep_complete_actual_batches_and_independent_interval_endpoints() {
    let inputs = Inputs::new();
    let f = reference();
    assert_eq!(
        inputs.frame.content_hash(),
        f["groups_hash"].as_str().unwrap()
    );
    for (input, selections) in inputs.all() {
        let mut visits = inputs.visits;
        let mut accumulators = Vec::new();
        for (selection, key) in &selections {
            for plan_index in [0, 1] {
                let held = accumulators
                    .iter()
                    .map(|(_, _, a): &(&str, usize, ValidationIntervalAccumulator)| {
                        a.retained_bytes()
                    })
                    .sum::<usize>();
                let a = collector(
                    &inputs.frame,
                    input,
                    *selection,
                    42,
                    f["plans"][plan_index]["confidence"].as_str().unwrap(),
                    visits,
                    inputs.reserved() + held,
                );
                visits = a.reference_visits();
                accumulators.push((*key, plan_index, a));
            }
        }
        for index in 0..32 {
            let held = accumulators
                .iter()
                .map(|(_, _, a)| a.retained_bytes())
                .sum::<usize>();
            let b = prepare_validation_resampling_batch(
                &inputs.frame,
                input,
                42,
                index,
                visits,
                inputs.reserved() + held,
                &ok,
            )
            .unwrap();
            visits = b.reference_visits();
            for (_, _, a) in &mut accumulators {
                a.accept_batch(
                    &b,
                    visits,
                    inputs.reserved() + held - a.retained_bytes(),
                    &ok,
                )
                .unwrap();
                visits = a.reference_visits();
            }
        }
        let held = accumulators
            .iter()
            .map(|(_, _, a)| a.retained_bytes())
            .sum::<usize>();
        for (key, plan_index, a) in accumulators {
            let out = a.finish(visits, inputs.reserved() + held, &ok).unwrap();
            visits = out.reference_visits();
            assert_eq!(out.status, ValidationIntervalStatus::Computed);
            assert!(out.approximate);
            assert_eq!(out.counts.finite, 1024);
            assert_eq!(out.counts.total(), 1024);
            assert_eq!(out.point.value.as_deref(), f["point"][key].as_str());
            assert_eq!(out.observations.len(), 1024);
            assert_eq!(out.batch_hashes.len(), 32);
            for row in &out.observations {
                assert_eq!(row.status, ValidationIntervalValueStatus::Finite);
                assert_eq!(
                    row.value.as_deref(),
                    f["replicates"][row.replicate]["values"][key].as_str()
                );
            }
            assert_eq!(
                serde_json::to_value(&out.bounds).unwrap(),
                f["plans"][plan_index]["bounds"][key]
            );
            if key == "improvement" {
                assert!(number(&out.bounds.as_ref().unwrap().lower).unwrap() < Decimal::ZERO);
                assert!(number(&out.bounds.as_ref().unwrap().upper).unwrap() > Decimal::ZERO);
            }
            let repeated = a
                .finish(visits, inputs.reserved() + held + out.retained_bytes(), &ok)
                .unwrap();
            assert_eq!(
                serde_json::to_value(&out).unwrap(),
                serde_json::to_value(repeated).unwrap()
            );
        }
    }
}

#[test]
fn constant_zero_at_support_boundary_and_few_groups_do_not_share_interval_qualification() {
    let mut exact = vec![3; 20];
    exact[..4].fill(4);
    for (counts, expected, samples, groups) in [
        (exact, ValidationIntervalStatus::Computed, true, true),
        (
            vec![4; 19],
            ValidationIntervalStatus::InsufficientData,
            true,
            false,
        ),
        (
            vec![3; 20],
            ValidationIntervalStatus::InsufficientData,
            false,
            true,
        ),
        (
            vec![64],
            ValidationIntervalStatus::InsufficientData,
            true,
            false,
        ),
    ] {
        let f = frame(&counts);
        let p = constant(&f, true);
        let input = ValidationResamplingInput::Additive(&p);
        let mut a = collector(
            &f,
            input,
            ValidationIntervalSelection::CandidateMean,
            42,
            "0.95",
            p.reference_visits(),
            0,
        );
        fill(&f, input, &mut a, 42, 0);
        let out = a
            .finish(
                a.reference_visits(),
                f.retained_bytes() + p.retained_bytes(),
                &ok,
            )
            .unwrap();
        assert_eq!(out.status, expected);
        assert_eq!(out.point.value.as_deref(), Some("0"));
        assert_eq!(out.counts.finite, 1024);
        assert_eq!(
            (
                out.support.sample_minimum_met,
                out.support.group_minimum_met
            ),
            (samples, groups)
        );
        if expected == ValidationIntervalStatus::Computed {
            let bounds = out.bounds.unwrap();
            assert_eq!((bounds.lower.as_str(), bounds.upper.as_str()), ("0", "0"));
            assert_eq!(
                (bounds.lower_replicate, bounds.upper_replicate),
                (out.plan.lower_rank - 1, out.plan.upper_rank - 1)
            );
        } else {
            assert!(out.bounds.is_none());
        }
    }
}

#[test]
fn infinite_and_numerical_failures_keep_the_full_denominator_and_original_point() {
    let f = frame(&[4; 20]);
    let error = DomainError::new(
        "numerical_failure",
        "synthetic_original",
        "original calculation failure",
    );
    for failed in [false, true] {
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
        let p = prepare_validation_additive(
            &f,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::LogLoss,
                applicable: true,
                paired: true,
            },
            &rows,
            f.reference_visits(),
            0,
            &ok,
        )
        .unwrap();
        let input = ValidationResamplingInput::Additive(&p);
        for selection in [
            ValidationIntervalSelection::CandidateMean,
            ValidationIntervalSelection::PairedImprovement,
        ] {
            let mut a = collector(&f, input, selection, 42, "0.95", p.reference_visits(), 0);
            fill(&f, input, &mut a, 42, 0);
            let out = a
                .finish(
                    a.reference_visits(),
                    f.retained_bytes() + p.retained_bytes(),
                    &ok,
                )
                .unwrap();
            assert_eq!(out.status, ValidationIntervalStatus::IncompleteResampling);
            assert!(out.bounds.is_none());
            assert_eq!(out.counts.total(), 1024);
            assert!(out.counts.finite > 0 && out.counts.finite < 1024);
            assert!(out.point.value.is_none());
            let unavailable = if failed {
                assert_eq!(out.point.first_error.as_ref(), Some(&error));
                out.counts.numerical_failure
            } else if selection == ValidationIntervalSelection::CandidateMean {
                out.counts.positive_infinity
            } else {
                out.counts.non_finite_difference
            };
            assert_eq!(out.counts.finite + unavailable, 1024);
            assert_eq!(out.observations.len(), 1024);
        }
    }
}

#[test]
fn undefined_ap_and_empty_or_not_applicable_populations_never_become_valid_zero() {
    let f = frame(&[4; 20]);
    let rows: Vec<_> = (0..80)
        .map(|ordinal| ValidationWeightedRankingRow {
            ordinal,
            group_index: ordinal / 4,
            score: if ordinal < 4 { "1" } else { "0" },
            positive: ordinal < 4,
        })
        .collect();
    let p = prepare_validation_weighted_ranking(&f, &policy(), &rows, f.reference_visits(), 0, &ok)
        .unwrap();
    let input = ValidationResamplingInput::Ranking(&p);
    let mut a = collector(
        &f,
        input,
        ValidationIntervalSelection::AveragePrecision,
        42,
        "0.95",
        p.reference_visits(),
        0,
    );
    fill(&f, input, &mut a, 42, 0);
    let out = a.finish(a.reference_visits(), 0, &ok).unwrap();
    assert_eq!(out.status, ValidationIntervalStatus::IncompleteResampling);
    assert_eq!(out.point.value.as_deref(), Some("1"));
    assert!(out.counts.no_positive_samples > 0);
    assert_eq!(out.counts.finite + out.counts.no_positive_samples, 1024);
    let empty = frame(&[]);
    for applicable in [false, true] {
        let p = constant(&empty, applicable);
        let input = ValidationResamplingInput::Additive(&p);
        let mut a = collector(
            &empty,
            input,
            ValidationIntervalSelection::CandidateMean,
            0,
            "0.95",
            p.reference_visits(),
            0,
        );
        fill(&empty, input, &mut a, 0, 0);
        let out = a.finish(a.reference_visits(), 0, &ok).unwrap();
        assert_eq!(out.status, ValidationIntervalStatus::IncompleteResampling);
        assert!(out.point.value.is_none());
        assert!(out.bounds.is_none());
        assert_eq!(
            if applicable {
                out.counts.no_eligible_samples
            } else {
                out.counts.not_applicable
            },
            1024
        );
    }
}

#[test]
fn unavailable_original_point_is_not_replaced_by_finite_resampled_group_sums() {
    let f = frame(&[4; 20]);
    let maximum = Decimal::MAX.to_string();
    let negative = (-Decimal::MAX).to_string();
    let groups: Vec<_> = [0, 1, 0, 1, 0, 0, 1, 1]
        .into_iter()
        .chain((2..20).flat_map(|g| std::iter::repeat_n(g, 4)))
        .collect();
    let rows: Vec<_> = groups
        .into_iter()
        .enumerate()
        .map(|(ordinal, group_index)| ValidationAdditiveRow {
            ordinal,
            group_index,
            candidate: ValidationAdditiveValue::Finite {
                value: if ordinal < 2 {
                    &maximum
                } else if ordinal < 4 {
                    &negative
                } else {
                    "0"
                },
            },
            baseline: None,
        })
        .collect();
    let p = prepare_validation_additive(
        &f,
        ValidationAdditiveSpec {
            kind: ValidationAdditiveKind::Bias,
            applicable: true,
            paired: false,
        },
        &rows,
        f.reference_visits(),
        0,
        &ok,
    )
    .unwrap();
    let input = ValidationResamplingInput::Additive(&p);
    let mut a = collector(
        &f,
        input,
        ValidationIntervalSelection::CandidateMean,
        42,
        "0.95",
        p.reference_visits(),
        0,
    );
    fill(&f, input, &mut a, 42, 0);
    let out = a.finish(a.reference_visits(), 0, &ok).unwrap();
    assert_eq!(out.counts.finite, 1024);
    assert_eq!(out.status, ValidationIntervalStatus::PointUnavailable);
    assert!(out.bounds.is_none());
    assert_eq!(
        out.point.status,
        ValidationIntervalValueStatus::NumericalFailure
    );
    assert!(out.point.first_error.is_some());
}

#[test]
fn wrong_kind_scope_seed_order_missing_batches_and_duplicate_batches_never_advance() {
    let inputs = Inputs::new();
    let input = ValidationResamplingInput::Additive(&inputs.additive);
    assert!(
        ValidationIntervalAccumulator::new(
            &inputs.frame,
            input,
            ValidationIntervalSpec {
                confidence_level: "0.95",
                seed: 42,
                selection: ValidationIntervalSelection::AveragePrecision
            },
            inputs.visits,
            0,
            &ok
        )
        .is_err()
    );
    let other_frame = frame(&[80]);
    assert!(
        ValidationIntervalAccumulator::new(
            &other_frame,
            input,
            ValidationIntervalSpec {
                confidence_level: "0.95",
                seed: 42,
                selection: ValidationIntervalSelection::CandidateMean
            },
            inputs.visits,
            0,
            &ok
        )
        .is_err()
    );
    let other = constant(&inputs.frame, true);
    let unpaired_rows = [ValidationAdditiveRow {
        ordinal: 0,
        group_index: 0,
        candidate: ValidationAdditiveValue::Finite { value: "0" },
        baseline: None,
    }];
    let one = frame(&[1]);
    let unpaired = prepare_validation_additive(
        &one,
        ValidationAdditiveSpec {
            kind: ValidationAdditiveKind::AbsoluteError,
            applicable: true,
            paired: false,
        },
        &unpaired_rows,
        one.reference_visits(),
        0,
        &ok,
    )
    .unwrap();
    for selection in [
        ValidationIntervalSelection::BaselineMean,
        ValidationIntervalSelection::PairedImprovement,
    ] {
        assert!(
            ValidationIntervalAccumulator::new(
                &one,
                ValidationResamplingInput::Additive(&unpaired),
                ValidationIntervalSpec {
                    confidence_level: "0.95",
                    seed: 42,
                    selection
                },
                unpaired.reference_visits(),
                0,
                &ok
            )
            .is_err()
        );
    }
    let mut a = collector(
        &inputs.frame,
        input,
        ValidationIntervalSelection::CandidateMean,
        42,
        "0.95",
        inputs.visits,
        0,
    );
    let before = state(&a);
    assert!(a.finish(a.reference_visits(), 0, &ok).is_err());
    let cases = [
        (input, 42, 1),
        (input, 43, 0),
        (ValidationResamplingInput::Additive(&other), 42, 0),
        (ValidationResamplingInput::Ranking(&inputs.ranking), 42, 0),
    ];
    for (wrong, seed, index) in cases {
        let b = prepare_validation_resampling_batch(
            &inputs.frame,
            wrong,
            seed,
            index,
            a.reference_visits().max(wrong.reference_visits()),
            inputs.reserved() + a.retained_bytes(),
            &ok,
        )
        .unwrap();
        assert!(
            a.accept_batch(&b, b.reference_visits(), inputs.reserved(), &ok)
                .is_err()
        );
        assert_eq!(state(&a), before);
    }
    let b = prepare_validation_resampling_batch(
        &inputs.frame,
        input,
        42,
        0,
        a.reference_visits(),
        inputs.reserved() + a.retained_bytes(),
        &ok,
    )
    .unwrap();
    a.accept_batch(&b, b.reference_visits(), inputs.reserved(), &ok)
        .unwrap();
    let after = state(&a);
    assert!(
        a.accept_batch(&b, a.reference_visits(), inputs.reserved(), &ok)
            .is_err()
    );
    assert_eq!(state(&a), after);
    assert!(
        a.finish(a.reference_visits(), inputs.reserved(), &ok)
            .is_err()
    );
}

#[test]
fn cancellation_at_constructor_page_and_finish_boundaries_preserves_complete_prefixes() {
    let f = frame(&[4; 20]);
    let p = constant(&f, true);
    let input = ValidationResamplingInput::Additive(&p);
    let original = content_hash(&(&f, &p)).unwrap();
    let calls = AtomicUsize::new(0);
    let mut a = ValidationIntervalAccumulator::new(
        &f,
        input,
        ValidationIntervalSpec {
            confidence_level: "0.95",
            seed: 42,
            selection: ValidationIntervalSelection::CandidateMean,
        },
        p.reference_visits(),
        0,
        &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            ok()
        },
    )
    .unwrap();
    for stop in [
        0,
        calls.load(Ordering::SeqCst) / 2,
        calls.load(Ordering::SeqCst) - 1,
    ] {
        let at = AtomicUsize::new(0);
        assert_eq!(
            ValidationIntervalAccumulator::new(
                &f,
                input,
                ValidationIntervalSpec {
                    confidence_level: "0.95",
                    seed: 42,
                    selection: ValidationIntervalSelection::CandidateMean
                },
                p.reference_visits(),
                a.retained_bytes(),
                &|| {
                    if at.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(DomainError::new("cancelled", "synthetic", "cancelled"))
                    } else {
                        Ok(())
                    }
                }
            )
            .err()
            .unwrap()
            .code,
            "cancelled"
        );
    }
    let b = prepare_validation_resampling_batch(
        &f,
        input,
        42,
        0,
        a.reference_visits(),
        a.retained_bytes(),
        &ok,
    )
    .unwrap();
    let mut probe = collector(
        &f,
        input,
        ValidationIntervalSelection::CandidateMean,
        42,
        "0.95",
        b.reference_visits(),
        a.retained_bytes() + b.retained_bytes(),
    );
    calls.store(0, Ordering::SeqCst);
    probe
        .accept_batch(&b, probe.reference_visits(), a.retained_bytes(), &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            ok()
        })
        .unwrap();
    let before = state(&a);
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            a.accept_batch(&b, b.reference_visits(), probe.retained_bytes(), &|| {
                if at.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(DomainError::new("cancelled", "synthetic", "cancelled"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code,
            "cancelled"
        );
        assert_eq!(state(&a), before);
    }
    fill(
        &f,
        input,
        &mut a,
        42,
        probe.retained_bytes() + b.retained_bytes(),
    );
    let before = state(&a);
    calls.store(0, Ordering::SeqCst);
    let out = a
        .finish(
            a.reference_visits(),
            p.retained_bytes() + f.retained_bytes(),
            &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                ok()
            },
        )
        .unwrap();
    for stop in [
        0,
        calls.load(Ordering::SeqCst) / 2,
        calls.load(Ordering::SeqCst) - 1,
    ] {
        let at = AtomicUsize::new(0);
        assert_eq!(
            a.finish(a.reference_visits(), out.retained_bytes(), &|| {
                if at.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(DomainError::new("cancelled", "synthetic", "cancelled"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code,
            "cancelled"
        );
        assert_eq!(state(&a), before);
    }
    assert_eq!(content_hash(&(&f, &p)).unwrap(), original);
}

#[test]
fn exact_shared_visit_and_byte_boundaries_do_not_reset_accepted_work() {
    let rules = ValidationRules::baseline();
    let f = frame(&[4; 20]);
    let p = constant(&f, true);
    let input = ValidationResamplingInput::Additive(&p);
    let mut a = collector(
        &f,
        input,
        ValidationIntervalSelection::CandidateMean,
        42,
        "0.95",
        p.reference_visits(),
        0,
    );
    let used = a.reference_visits() - p.reference_visits();
    let at_limit = collector(
        &f,
        input,
        ValidationIntervalSelection::CandidateMean,
        42,
        "0.95",
        rules.maximum_visits - used,
        a.retained_bytes(),
    );
    assert_eq!(at_limit.reference_visits(), rules.maximum_visits);
    assert!(
        ValidationIntervalAccumulator::new(
            &f,
            input,
            ValidationIntervalSpec {
                confidence_level: "0.95",
                seed: 42,
                selection: ValidationIntervalSelection::CandidateMean
            },
            rules.maximum_visits - used + 1,
            0,
            &ok
        )
        .is_err()
    );
    let b = prepare_validation_resampling_batch(
        &f,
        input,
        42,
        0,
        a.reference_visits(),
        a.retained_bytes(),
        &ok,
    )
    .unwrap();
    let mut exact = collector(
        &f,
        input,
        ValidationIntervalSelection::CandidateMean,
        42,
        "0.95",
        b.reference_visits(),
        a.retained_bytes() + b.retained_bytes(),
    );
    let reserved =
        rules.maximum_frozen_bytes - exact.retained_bytes() - b.retained_bytes() - SCRATCH;
    let before = state(&exact);
    assert!(
        exact
            .accept_batch(&b, exact.reference_visits(), reserved + 1, &ok)
            .is_err()
    );
    assert_eq!(state(&exact), before);
    exact
        .accept_batch(&b, exact.reference_visits(), reserved, &ok)
        .unwrap();
    let before = state(&a);
    assert!(
        a.accept_batch(&b, b.reference_visits() - 1, 0, &ok)
            .is_err()
    );
    assert_eq!(state(&a), before);
    fill(
        &f,
        input,
        &mut a,
        42,
        exact.retained_bytes() + b.retained_bytes(),
    );
    let out = a.finish(a.reference_visits(), 0, &ok).unwrap();
    let used = out.reference_visits() - a.reference_visits();
    let at_limit = a
        .finish(rules.maximum_visits - used, out.retained_bytes(), &ok)
        .unwrap();
    assert_eq!(at_limit.reference_visits(), rules.maximum_visits);
    assert_eq!(at_limit.content_hash(), out.content_hash());
    let before = state(&a);
    assert!(a.finish(rules.maximum_visits - used + 1, 0, &ok).is_err());
    assert_eq!(state(&a), before);
    for reserved in [rules.maximum_frozen_bytes, usize::MAX] {
        assert!(
            ValidationIntervalAccumulator::new(
                &f,
                input,
                ValidationIntervalSpec {
                    confidence_level: "0.95",
                    seed: 42,
                    selection: ValidationIntervalSelection::CandidateMean
                },
                p.reference_visits(),
                reserved,
                &ok
            )
            .is_err()
        );
        assert!(a.finish(a.reference_visits(), reserved, &ok).is_err());
        assert_eq!(state(&a), before);
    }
}

#[test]
fn large_original_error_requires_space_for_point_hash_tree_and_encoding() {
    let f = frame(&[1]);
    let error = DomainError::new(
        "numerical_failure",
        "synthetic_original",
        &"x".repeat(1024 * 1024),
    );
    let rows = [ValidationAdditiveRow {
        ordinal: 0,
        group_index: 0,
        candidate: ValidationAdditiveValue::NumericalFailure { error: &error },
        baseline: None,
    }];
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
        &ok,
    )
    .unwrap();
    let input = ValidationResamplingInput::Additive(&p);
    let a = collector(
        &f,
        input,
        ValidationIntervalSelection::CandidateMean,
        42,
        "0.95",
        p.reference_visits(),
        0,
    );
    let original = input
        .calculate(
            None,
            a.reference_visits(),
            f.retained_bytes() + a.retained_bytes(),
            &ok,
        )
        .unwrap();
    let point_bytes =
        encoded_size(&a.point, ValidationRules::baseline().maximum_frozen_bytes).unwrap();
    // Space for the original point and collector plus only one encoding copy cannot cover
    // the simultaneously retained JSON tree and the encoded hash buffer.
    let reserved = ValidationRules::baseline().maximum_frozen_bytes
        - f.retained_bytes()
        - p.retained_bytes()
        - original.retained_bytes()
        - a.retained_bytes()
        - point_bytes;
    let result = ValidationIntervalAccumulator::new(
        &f,
        input,
        ValidationIntervalSpec {
            confidence_level: "0.95",
            seed: 42,
            selection: ValidationIntervalSelection::CandidateMean,
        },
        p.reference_visits(),
        reserved,
        &ok,
    );
    let failure = match result {
        Ok(_) => panic!("insufficient budget for point JSON tree and encoded buffer was accepted"),
        Err(error) => error,
    };
    assert_eq!(failure.code, "capacity_exceeded");
    assert_eq!(a.point.first_error.as_ref(), Some(&error));
}
