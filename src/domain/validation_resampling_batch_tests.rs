use super::*;
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_trigger::ComparisonTriggerPolicy,
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
    validation_bootstrap::{ValidationBootstrapGroup, prepare_bootstrap_groups},
    validation_weighted_additive::{
        ValidationAdditiveDifferenceStatus, ValidationAdditiveKind, ValidationAdditiveRow,
        ValidationAdditiveSpec, ValidationAdditiveStatus, ValidationAdditiveValue,
        prepare_validation_additive,
    },
    validation_weighted_ranking::{
        ValidationWeightedRankingRow, prepare_validation_weighted_ranking,
    },
    validation_weighted_reliability::{
        ValidationWeightedReliabilityRow, prepare_validation_weighted_reliability,
    },
};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};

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
        "../../tests/fixtures/validation_weighted_reference.json"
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
        let f = reference();
        let frame = frame(&[1, 3, 2]);
        let rows: Vec<_> = f["rows"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(ordinal, r)| ValidationAdditiveRow {
                ordinal,
                group_index: r["group"].as_u64().unwrap() as usize,
                candidate: ValidationAdditiveValue::Finite {
                    value: r["contributions"]["candidate"]["absolute"]
                        .as_str()
                        .unwrap(),
                },
                baseline: Some(ValidationAdditiveValue::Finite {
                    value: r["contributions"]["baseline"]["absolute"].as_str().unwrap(),
                }),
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
            &|| Ok::<_, DomainError>(()),
        )
        .unwrap();
        let rows: Vec<_> = f["rows"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(ordinal, r)| ValidationWeightedRankingRow {
                ordinal,
                group_index: r["group"].as_u64().unwrap() as usize,
                score: r["candidate"].as_str().unwrap(),
                positive: r["positive"].as_bool().unwrap(),
            })
            .collect();
        let ranking = prepare_validation_weighted_ranking(
            &frame,
            &policy(),
            &rows,
            additive.reference_visits(),
            additive.retained_bytes(),
            &|| Ok::<_, DomainError>(()),
        )
        .unwrap();
        let rows: Vec<_> = f["rows"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(ordinal, r)| ValidationWeightedReliabilityRow {
                ordinal,
                group_index: r["group"].as_u64().unwrap() as usize,
                probability: r["candidate_p"].as_str().unwrap(),
                positive: r["positive"].as_bool().unwrap(),
            })
            .collect();
        let reliability = prepare_validation_weighted_reliability(
            &frame,
            true,
            &rows,
            ranking.reference_visits(),
            additive.retained_bytes() + ranking.retained_bytes(),
            &|| Ok::<_, DomainError>(()),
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
    fn all(&self) -> [ValidationResamplingInput<'_>; 3] {
        [
            ValidationResamplingInput::Additive(&self.additive),
            ValidationResamplingInput::Ranking(&self.ranking),
            ValidationResamplingInput::Reliability(&self.reliability),
        ]
    }
    fn reserved(&self, input: ValidationResamplingInput<'_>) -> usize {
        self.additive.retained_bytes()
            + self.ranking.retained_bytes()
            + self.reliability.retained_bytes()
            - input.retained_bytes()
            + 16 * 1024
    }
}
fn batch(
    f: &ValidationBootstrapGroups,
    input: ValidationResamplingInput<'_>,
    seed: u64,
    index: usize,
    visits: usize,
    reserved: usize,
) -> ValidationResamplingBatch {
    prepare_validation_resampling_batch(f, input, seed, index, visits, reserved, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap()
}
fn check_reference(entry: &ValidationResamplingEntry, expected_draw: &Value, metrics: &Value) {
    assert_eq!(
        entry.replicate() as u64,
        expected_draw["replicate"].as_u64().unwrap()
    );
    assert_eq!(
        entry.replicate_id(),
        expected_draw["replicate_id"].as_str().unwrap()
    );
    let v = &metrics["vectors"][expected_draw["pattern_index"].as_u64().unwrap() as usize];
    assert_eq!(entry.weighted_rows(), v["weighted_rows"].as_u64().unwrap());
    match entry.statistic() {
        ValidationResamplingStatistic::Additive(s) => {
            assert_eq!(
                s.candidate.mean.as_deref(),
                v["sides"]["candidate"]["metrics"]["absolute"]["mean"]["q12"].as_str()
            );
            assert_eq!(
                s.baseline.as_ref().unwrap().mean.as_deref(),
                v["sides"]["baseline"]["metrics"]["absolute"]["mean"]["q12"].as_str()
            );
            assert_eq!(
                s.paired_improvement.as_ref().unwrap().mean.as_deref(),
                v["paired_improvement"]["absolute"]["q12"].as_str()
            );
            assert_eq!(
                s.candidate.eligible_rows,
                s.baseline.as_ref().unwrap().eligible_rows
            );
        }
        ValidationResamplingStatistic::Ranking(s) => {
            assert_eq!(
                s.average_precision
                    .as_ref()
                    .and_then(|a| a.value.as_deref()),
                v["sides"]["candidate"]["ap"]["value"]["q12"].as_str()
            );
            assert_eq!(
                serde_json::to_value(s.status).unwrap(),
                v["sides"]["candidate"]["ap"]["status"]
            );
        }
        ValidationResamplingStatistic::Reliability(s) => {
            assert_eq!(
                s.ece.as_deref(),
                v["sides"]["candidate"]["reliability"]["ece"]["q12"].as_str()
            );
            for (actual, expected) in s.bins.iter().zip(
                v["sides"]["candidate"]["reliability"]["bins"]
                    .as_array()
                    .unwrap(),
            ) {
                assert_eq!(actual.eligible_samples, expected["n"].as_u64().unwrap());
                assert_eq!(actual.positive, expected["positive"].as_u64().unwrap());
                assert_eq!(
                    actual.eligible_probability_sum,
                    expected["p_sum"]["q12"].as_str().unwrap()
                );
            }
        }
    }
}

#[test]
fn all_1024_replicates_in_all_three_statistics_match_independent_draws_and_expanded_metrics() {
    let inputs = Inputs::new();
    let metrics = reference();
    let draws: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_resampling_reference.json"
    ))
    .unwrap();
    assert_eq!(draws["synthetic"], true);
    for input in inputs.all() {
        let mut visits = inputs.visits;
        let mut seen = vec![false; 1024];
        for index in 0..32 {
            let out = batch(
                &inputs.frame,
                input,
                0,
                index,
                visits,
                inputs.reserved(input),
            );
            visits = out.reference_visits();
            assert_eq!(
                (
                    out.batch_index(),
                    out.first_replicate(),
                    out.next_replicate(),
                    out.entries().len()
                ),
                (index, index * 32, (index + 1) * 32, 32)
            );
            for entry in out.entries() {
                assert!(!seen[entry.replicate()]);
                seen[entry.replicate()] = true;
                check_reference(entry, &draws["zero_seed"][entry.replicate()], &metrics);
                if [0, 31, 32, 1023].contains(&entry.replicate()) {
                    let draw = draw_bootstrap_replicate(
                        &inputs.frame,
                        0,
                        entry.replicate(),
                        visits,
                        inputs.reserved(input) + input.retained_bytes() + out.retained_bytes(),
                        &|| Ok::<_, DomainError>(()),
                    )
                    .unwrap();
                    let original = input
                        .calculate(
                            Some(&draw),
                            draw.cumulative_visits(),
                            inputs.reserved(input)
                                + inputs.frame.retained_bytes()
                                + out.retained_bytes(),
                            &|| Ok::<_, DomainError>(()),
                        )
                        .unwrap();
                    visits = original.reference_visits();
                    assert_eq!(entry.draw_hash(), draw.content_hash());
                    assert_eq!(
                        serde_json::to_value(entry.statistic()).unwrap(),
                        serde_json::to_value(original).unwrap()
                    );
                }
            }
            assert!(out.retained_bytes() < 6 * 1024 * 1024);
            let encoded = serde_json::to_string(&out).unwrap();
            assert!(!encoded.contains("\"weights\":"));
        }
        assert!(seen.iter().all(|v| *v));
    }
}

#[test]
fn high_seed_out_of_order_retry_and_extra_budget_preserve_complete_batch_bytes() {
    let inputs = Inputs::new();
    let metrics = reference();
    let draws: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_resampling_reference.json"
    ))
    .unwrap();
    for input in inputs.all() {
        let last = batch(
            &inputs.frame,
            input,
            u64::MAX,
            31,
            inputs.visits,
            inputs.reserved(input),
        );
        for (entry, reference) in last
            .entries()
            .iter()
            .zip(draws["high_seed_last_batch"].as_array().unwrap())
        {
            check_reference(entry, reference, &metrics);
        }
        let earlier = batch(
            &inputs.frame,
            input,
            u64::MAX,
            0,
            last.reference_visits(),
            inputs.reserved(input) + last.retained_bytes(),
        );
        let repeated = batch(
            &inputs.frame,
            input,
            u64::MAX,
            31,
            earlier.reference_visits(),
            inputs.reserved(input) + last.retained_bytes() + earlier.retained_bytes(),
        );
        assert_eq!(
            serde_json::to_value(&last).unwrap(),
            serde_json::to_value(&repeated).unwrap()
        );
        let other_seed = batch(
            &inputs.frame,
            input,
            0,
            31,
            repeated.reference_visits(),
            inputs.reserved(input)
                + last.retained_bytes()
                + earlier.retained_bytes()
                + repeated.retained_bytes(),
        );
        assert_ne!(last.content_hash(), other_seed.content_hash());
        assert_ne!(
            last.entries()[0].replicate_id(),
            other_seed.entries()[0].replicate_id()
        );
    }
}

#[test]
fn nonfinite_numeric_failures_and_zero_weight_groups_keep_all_original_results() {
    let f = frame(&[1, 1]);
    let error = DomainError::new(
        "numerical_failure",
        "synthetic_original",
        "retained original failure",
    );
    let rows = [
        ValidationAdditiveRow {
            ordinal: 0,
            group_index: 0,
            candidate: ValidationAdditiveValue::NumericalFailure { error: &error },
            baseline: Some(ValidationAdditiveValue::Finite { value: "0" }),
        },
        ValidationAdditiveRow {
            ordinal: 1,
            group_index: 1,
            candidate: ValidationAdditiveValue::PositiveInfinity,
            baseline: Some(ValidationAdditiveValue::Finite { value: "0" }),
        },
    ];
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
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    let out = batch(
        &f,
        ValidationResamplingInput::Additive(&p),
        0,
        0,
        p.reference_visits(),
        0,
    );
    assert_eq!(out.entries().len(), 32);
    let (mut failed, mut infinite) = (0, 0);
    for entry in out.entries() {
        let d = draw_bootstrap_replicate(
            &f,
            0,
            entry.replicate(),
            out.reference_visits(),
            p.retained_bytes() + out.retained_bytes(),
            &|| Ok::<_, DomainError>(()),
        )
        .unwrap();
        let ValidationResamplingStatistic::Additive(s) = entry.statistic() else {
            panic!("additive result")
        };
        assert_eq!(s.candidate.eligible_rows, 2);
        assert_eq!(s.candidate.failed_rows, u64::from(d.weights()[0]));
        assert_eq!(s.candidate.infinite_rows, u64::from(d.weights()[1]));
        assert_eq!(s.baseline.as_ref().unwrap().mean.as_deref(), Some("0"));
        if d.weights()[0] > 0 {
            failed += 1;
            assert_eq!(
                s.candidate.status,
                ValidationAdditiveStatus::NumericalFailure
            );
            assert_eq!(s.candidate.first_row_failure.as_ref().unwrap().error, error);
            assert_eq!(
                s.paired_improvement.as_ref().unwrap().status,
                ValidationAdditiveDifferenceStatus::NumericalFailure
            );
        } else {
            infinite += 1;
            assert_eq!(
                s.candidate.status,
                ValidationAdditiveStatus::PositiveInfinity
            );
            assert_eq!(
                s.paired_improvement.as_ref().unwrap().status,
                ValidationAdditiveDifferenceStatus::NonFinite
            );
        }
    }
    assert!(failed > 0 && infinite > 0);
    assert_eq!(failed + infinite, 32);
}

#[test]
fn empty_and_not_applicable_batches_stay_complete_without_inventing_success() {
    let f = frame(&[]);
    for applicable in [false, true] {
        let a = prepare_validation_additive(
            &f,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::AbsoluteError,
                applicable,
                paired: true,
            },
            &[],
            f.reference_visits(),
            0,
            &|| Ok::<_, DomainError>(()),
        )
        .unwrap();
        let out = batch(
            &f,
            ValidationResamplingInput::Additive(&a),
            0,
            31,
            a.reference_visits(),
            0,
        );
        for entry in out.entries() {
            assert_eq!(entry.weighted_rows(), 0);
            let ValidationResamplingStatistic::Additive(s) = entry.statistic() else {
                panic!("additive")
            };
            assert_eq!(
                s.candidate.status,
                if applicable {
                    ValidationAdditiveStatus::NoEligibleSamples
                } else {
                    ValidationAdditiveStatus::NotApplicable
                }
            );
            assert!(s.candidate.mean.is_none());
        }
        assert_eq!(out.entries().len(), 32);
    }
    let r =
        prepare_validation_weighted_ranking(&f, &policy(), &[], f.reference_visits(), 0, &|| {
            Ok::<_, DomainError>(())
        })
        .unwrap();
    let c = prepare_validation_weighted_reliability(
        &f,
        false,
        &[],
        r.reference_visits(),
        r.retained_bytes(),
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    for input in [
        ValidationResamplingInput::Ranking(&r),
        ValidationResamplingInput::Reliability(&c),
    ] {
        let out = batch(
            &f,
            input,
            0,
            0,
            c.reference_visits(),
            r.retained_bytes() + c.retained_bytes(),
        );
        assert_eq!(out.entries().len(), 32);
        for entry in out.entries() {
            match entry.statistic() {
                ValidationResamplingStatistic::Ranking(s) => {
                    assert!(s.average_precision.is_none());
                    assert_eq!(s.status,crate::domain::validation_ranking::ValidationRankingStatus::NoEligibleSamples);
                }
                ValidationResamplingStatistic::Reliability(s) => {
                    assert!(s.ece.is_none());
                    assert_eq!(s.status,crate::domain::validation_reliability::ValidationReliabilityStatus::NotApplicable);
                }
                _ => panic!("diagnostic"),
            }
        }
    }
}

#[test]
fn wrong_metric_frame_invalid_index_and_rewound_input_budget_never_return_partial_batches() {
    let inputs = Inputs::new();
    let other = frame(&[2, 2, 2]);
    for input in inputs.all() {
        for index in [32, usize::MAX] {
            assert!(
                prepare_validation_resampling_batch(
                    &inputs.frame,
                    input,
                    0,
                    index,
                    inputs.visits,
                    0,
                    &|| Ok::<_, DomainError>(())
                )
                .is_err()
            );
        }
        assert!(
            prepare_validation_resampling_batch(&other, input, 0, 0, inputs.visits, 0, &|| Ok::<
                _,
                DomainError,
            >(
                ()
            ))
            .is_err()
        );
        assert!(
            prepare_validation_resampling_batch(
                &inputs.frame,
                input,
                0,
                0,
                input.reference_visits() - 1,
                0,
                &|| Ok::<_, DomainError>(())
            )
            .is_err()
        );
    }
}

#[test]
fn cancelled_batch_and_exact_shared_visits_leave_inputs_and_previous_output_unchanged() {
    let inputs = Inputs::new();
    let before = content_hash(&(
        &inputs.frame,
        &inputs.additive,
        &inputs.ranking,
        &inputs.reliability,
    ))
    .unwrap();
    let rules = ValidationRules::baseline();
    for input in inputs.all() {
        let calls = AtomicUsize::new(0);
        let out = prepare_validation_resampling_batch(
            &inputs.frame,
            input,
            0,
            0,
            inputs.visits,
            inputs.reserved(input),
            &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok::<_, DomainError>(())
            },
        )
        .unwrap();
        let total = calls.load(Ordering::SeqCst);
        let output_before = content_hash(&out).unwrap();
        for stop in [0, total / 2, total - 1] {
            let at = AtomicUsize::new(0);
            assert_eq!(
                prepare_validation_resampling_batch(
                    &inputs.frame,
                    input,
                    0,
                    0,
                    inputs.visits,
                    inputs.reserved(input) + out.retained_bytes(),
                    &|| {
                        if at.fetch_add(1, Ordering::SeqCst) == stop {
                            Err(DomainError::new("cancelled", "synthetic", "cancelled"))
                        } else {
                            Ok(())
                        }
                    }
                )
                .unwrap_err()
                .code,
                "cancelled"
            );
        }
        let used = out.reference_visits() - inputs.visits;
        let at_limit = batch(
            &inputs.frame,
            input,
            0,
            0,
            rules.maximum_visits - used,
            inputs.reserved(input) + out.retained_bytes(),
        );
        assert_eq!(at_limit.reference_visits(), rules.maximum_visits);
        assert_eq!(out.content_hash(), at_limit.content_hash());
        assert!(
            prepare_validation_resampling_batch(
                &inputs.frame,
                input,
                0,
                0,
                rules.maximum_visits - used + 1,
                inputs.reserved(input) + out.retained_bytes(),
                &|| Ok::<_, DomainError>(())
            )
            .is_err()
        );
        assert_eq!(content_hash(&out).unwrap(), output_before);
    }
    assert_eq!(
        content_hash(&(
            &inputs.frame,
            &inputs.additive,
            &inputs.ranking,
            &inputs.reliability
        ))
        .unwrap(),
        before
    );
}

#[test]
fn previous_replicates_are_charged_to_one_byte_budget_until_the_final_result() {
    let inputs = Inputs::new();
    let rules = ValidationRules::baseline();
    for input in inputs.all() {
        let calls = AtomicUsize::new(0);
        let full = prepare_validation_resampling_batch(
            &inputs.frame,
            input,
            0,
            0,
            inputs.visits,
            inputs.reserved(input),
            &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok::<_, DomainError>(())
            },
        )
        .unwrap();
        let total = calls.load(Ordering::SeqCst);
        calls.store(0, Ordering::SeqCst);
        // Enough for the first few results, too little for all32 retained complete results.
        let reserved = rules.maximum_frozen_bytes
            - inputs.frame.retained_bytes()
            - input.retained_bytes()
            - 2 * 1024 * 1024;
        let error = prepare_validation_resampling_batch(
            &inputs.frame,
            input,
            0,
            0,
            inputs.visits,
            reserved,
            &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok::<_, DomainError>(())
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "capacity_exceeded");
        assert!(calls.load(Ordering::SeqCst) > 10 && calls.load(Ordering::SeqCst) < total);
        assert_eq!(full.entries().len(), 32);
        for reserved in [rules.maximum_frozen_bytes, usize::MAX] {
            assert!(
                prepare_validation_resampling_batch(
                    &inputs.frame,
                    input,
                    0,
                    0,
                    inputs.visits,
                    reserved,
                    &|| Ok::<_, DomainError>(())
                )
                .is_err()
            );
        }
    }
}
