//! Synthetic expanded-row oracles, full original ranking regression and bounded actual draws.
use super::*;
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
    validation_bootstrap::{
        ValidationBootstrapGroup, draw_bootstrap_replicate, prepare_bootstrap_groups,
    },
    validation_ranking::{ValidationRankingObservation, calculate_validation_ranking},
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn policy(binary: bool, comparison: ResearchComparison, event: bool) -> ComparisonTriggerPolicy {
    let threshold = ComparisonThreshold {
        comparison,
        threshold: "0.5".into(),
    };
    ComparisonTriggerPolicy::new(
        &ResearchTarget {
            horizon: 3,
            metric: ResearchMetric::Outcome {
                target: OutcomeTarget::AnalysisPriceReturn,
            },
            response: if binary {
                ResearchResponse::Binary {
                    comparison,
                    threshold: "0.50".into(),
                }
            } else {
                ResearchResponse::Continuous {}
            },
        },
        &threshold,
        event.then_some(&threshold),
        &ComparisonRules::baseline(),
    )
    .unwrap()
}
fn default_policy() -> ComparisonTriggerPolicy {
    policy(true, ResearchComparison::Ge, false)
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
    prepare_bootstrap_groups(&"c".repeat(64), &groups, 0, 0, &|| Ok::<_, DomainError>(())).unwrap()
}
fn rows<'a>(values: &'a [(&'a str, bool, usize)]) -> Vec<ValidationWeightedRankingRow<'a>> {
    values
        .iter()
        .enumerate()
        .map(
            |(ordinal, (score, positive, group_index))| ValidationWeightedRankingRow {
                ordinal,
                group_index: *group_index,
                score,
                positive: *positive,
            },
        )
        .collect()
}
fn prepare(
    f: &ValidationBootstrapGroups,
    p: &ComparisonTriggerPolicy,
    rows: &[ValidationWeightedRankingRow<'_>],
) -> ValidationPreparedWeightedRanking {
    prepare_validation_weighted_ranking(f, p, rows, f.reference_visits(), 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap()
}
fn point(p: &ValidationPreparedWeightedRanking) -> ValidationWeightedRankingResult {
    calculate_validation_weighted_ranking(p, None, p.reference_visits(), 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap()
}
fn ap(out: &ValidationWeightedRankingResult) -> Option<&str> {
    out.average_precision
        .as_ref()
        .and_then(|a| a.value.as_deref())
}
fn draw(f: &ValidationBootstrapGroups, previous: usize, ordinal: usize) -> ValidationBootstrapDraw {
    draw_bootstrap_replicate(f, 0, ordinal, previous, 0, &|| Ok::<_, DomainError>(())).unwrap()
}
fn draw_with(
    f: &ValidationBootstrapGroups,
    previous: usize,
    weights: &[u32],
) -> ValidationBootstrapDraw {
    (0..64)
        .map(|i| draw(f, previous, i))
        .find(|d| d.weights() == weights)
        .expect("registered deterministic small-group pattern")
}
#[test]
fn independent_expanded_rows_match_all_ten_weight_patterns_for_both_original_score_orders() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_weighted_reference.json"
    ))
    .unwrap();
    assert_eq!(fixture["synthetic"], true);
    let f = frame(&[1, 3, 2]);
    assert_eq!(f.content_hash(), fixture["groups_hash"].as_str().unwrap());
    let rows_for = |side: &str| {
        fixture["rows"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(ordinal, r)| ValidationWeightedRankingRow {
                ordinal,
                group_index: r["group"].as_u64().unwrap() as usize,
                score: r[side].as_str().unwrap(),
                positive: r["positive"].as_bool().unwrap(),
            })
            .collect::<Vec<_>>()
    };
    let candidate = prepare(&f, &default_policy(), &rows_for("candidate"));
    let baseline = prepare(&f, &default_policy(), &rows_for("baseline"));
    let before = (
        candidate.content_hash().to_owned(),
        baseline.content_hash().to_owned(),
    );
    for vector in fixture["vectors"].as_array().unwrap() {
        let previous = candidate
            .reference_visits()
            .max(baseline.reference_visits());
        let d = vector["replicate"]
            .as_u64()
            .map(|i| draw(&f, previous, i as usize));
        if let Some(d) = &d {
            assert_eq!(
                serde_json::to_value(d.weights()).unwrap(),
                vector["weights"]
            );
        }
        let mut visits = d.as_ref().map_or(previous, |d| d.cumulative_visits());
        for (side, input) in [("candidate", &candidate), ("baseline", &baseline)] {
            let out = calculate_validation_weighted_ranking(
                input,
                d.as_ref(),
                visits,
                candidate.retained_bytes() + baseline.retained_bytes(),
                &|| Ok::<_, DomainError>(()),
            )
            .unwrap();
            visits = out.reference_visits();
            assert_eq!(
                out.eligible_samples,
                vector["weighted_rows"].as_u64().unwrap()
            );
            assert_eq!(
                out.positive_samples + out.negative_samples,
                out.eligible_samples
            );
            let expected = &vector["sides"][side]["ap"];
            assert_eq!(
                serde_json::to_value(out.status).unwrap(),
                expected["status"]
            );
            let actual = out.average_precision.as_ref().unwrap();
            assert_eq!(ap(&out), expected["value"]["q12"].as_str());
            assert_eq!(
                actual.exact_numerator.as_deref(),
                expected["value"]["numerator"].as_str()
            );
            assert_eq!(
                actual.exact_denominator.as_deref(),
                expected["value"]["denominator"].as_str()
            );
        }
    }
    assert_eq!(
        (candidate.content_hash(), baseline.content_hash()),
        (before.0.as_str(), before.1.as_str())
    );
}
#[test]
fn original_all_one_points_match_every_original_independent_curve_reference_certificate() {
    let reference: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_ranking_reference.json"
    ))
    .unwrap();
    assert_eq!(reference["synthetic"], true);
    let p = default_policy();
    let rules = ValidationRules::baseline();
    for case in reference["cases"].as_array().unwrap() {
        let values = case["rows"].as_array().unwrap();
        let group_count = values.len().min(3);
        let mut counts = vec![0; group_count];
        let mut input = Vec::new();
        let mut old = Vec::new();
        for (i, r) in values.iter().enumerate() {
            let group_index = i % group_count;
            counts[group_index] += 1;
            input.push(ValidationWeightedRankingRow {
                ordinal: r["ordinal"].as_u64().unwrap() as usize,
                group_index,
                score: r["score"].as_str().unwrap(),
                positive: r["positive"].as_bool().unwrap(),
            });
            old.push(ValidationRankingObservation {
                ordinal: input[i].ordinal,
                score: input[i].score,
                positive: input[i].positive,
            });
        }
        let f = frame(&counts);
        let prepared = prepare(&f, &p, &input);
        let result = point(&prepared);
        let original =
            calculate_validation_ranking(&p, &old, &rules, prepared.retained_bytes(), &|| {
                Ok::<_, DomainError>(())
            })
            .unwrap();
        assert_eq!(result.status, original.status());
        assert_eq!(result.classes, original.classes());
        assert_eq!(result.active_score_groups, original.curve().len());
        assert_eq!(
            serde_json::to_value(&result.average_precision).unwrap(),
            serde_json::to_value(original.average_precision()).unwrap()
        );
        assert_eq!(ap(&result), case["ap"].as_str());
    }
}
#[test]
fn original_digits_and_direction_are_preserved_without_probability_clipping() {
    let f = frame(&[2]);
    for input in [
        rows(&[
            ("9007199254740993", true, 0),
            ("9007199254740992", false, 0),
        ]),
        rows(&[
            ("0.5000000000000000000000000001", true, 0),
            ("0.5", false, 0),
        ]),
        rows(&[
            ("79228162514264337593543950335", true, 0),
            ("-79228162514264337593543950335", false, 0),
        ]),
    ] {
        for comparison in [
            ResearchComparison::Gt,
            ResearchComparison::Ge,
            ResearchComparison::Lt,
            ResearchComparison::Le,
        ] {
            let binary = point(&prepare(&f, &policy(true, comparison, false), &input));
            assert_eq!(ap(&binary), Some("1"));
            assert_eq!(
                binary.direction,
                Some(ValidationRankingDirection::HigherPositive)
            );
            let continuous = point(&prepare(&f, &policy(false, comparison, true), &input));
            let lower = matches!(comparison, ResearchComparison::Lt | ResearchComparison::Le);
            assert_eq!(ap(&continuous), Some(if lower { "0.5" } else { "1" }));
            assert_eq!(
                continuous.direction,
                Some(if lower {
                    ValidationRankingDirection::LowerPositive
                } else {
                    ValidationRankingDirection::HigherPositive
                })
            );
        }
    }
}
#[test]
fn ties_crossing_128_rows_aliases_and_input_order_have_one_stable_complete_preparation() {
    let f = frame(&[66, 66]);
    let p = default_policy();
    let mut input: Vec<_> = (0..132)
        .map(|ordinal| ValidationWeightedRankingRow {
            ordinal,
            group_index: ordinal % 2,
            score: if ordinal < 128 { "0.50" } else { "0.5" },
            positive: ordinal % 3 == 0,
        })
        .collect();
    let original = prepare(&f, &p, &input);
    assert_eq!(original.original_score_groups(), 1);
    for r in &mut input {
        r.score = "0.5000";
    }
    input.reverse();
    let repeated = prepare_validation_weighted_ranking(
        &f,
        &p,
        &input,
        f.reference_visits() + 123,
        original.retained_bytes(),
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    assert_eq!(original.content_hash(), repeated.content_hash());
    let d = draw_with(&f, repeated.reference_visits(), &[2, 0]);
    let out = calculate_validation_weighted_ranking(
        &repeated,
        Some(&d),
        d.cumulative_visits(),
        original.retained_bytes(),
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    assert_eq!(out.active_score_groups, 1);
    assert_eq!((out.eligible_samples, out.positive_samples), (132, 44));
    assert_eq!(ap(&out), Some("0.333333333333"));
}
#[test]
fn empty_not_applicable_single_classes_and_zero_weight_positive_groups_stay_explicit() {
    let empty = frame(&[]);
    let result = point(&prepare(&empty, &default_policy(), &[]));
    assert_eq!(result.status, ValidationRankingStatus::NoEligibleSamples);
    assert_eq!(result.classes, ValidationRankingClasses::Empty);
    assert!(result.average_precision.is_none());
    let result = point(&prepare(
        &empty,
        &policy(false, ResearchComparison::Ge, false),
        &[],
    ));
    assert_eq!(result.status, ValidationRankingStatus::NotApplicable);
    let f = frame(&[2]);
    let positive = point(&prepare(
        &f,
        &default_policy(),
        &rows(&[("1", true, 0), ("0", true, 0)]),
    ));
    assert_eq!(positive.classes, ValidationRankingClasses::PositiveOnly);
    assert_eq!(ap(&positive), Some("1"));
    let negative = point(&prepare(
        &f,
        &default_policy(),
        &rows(&[("1", false, 0), ("0", false, 0)]),
    ));
    assert_eq!(negative.classes, ValidationRankingClasses::NegativeOnly);
    assert_eq!(negative.status, ValidationRankingStatus::NoPositiveSamples);
    assert!(ap(&negative).is_none());
    let f = frame(&[1, 2]);
    let p = prepare(
        &f,
        &default_policy(),
        &rows(&[("1", true, 0), ("0", false, 1), ("-1", false, 1)]),
    );
    for (weights, status, classes, n, groups) in [
        (
            [0, 2],
            ValidationRankingStatus::NoPositiveSamples,
            ValidationRankingClasses::NegativeOnly,
            4,
            2,
        ),
        (
            [2, 0],
            ValidationRankingStatus::Scored,
            ValidationRankingClasses::PositiveOnly,
            2,
            1,
        ),
    ] {
        let d = draw_with(&f, p.reference_visits(), &weights);
        let out =
            calculate_validation_weighted_ranking(&p, Some(&d), d.cumulative_visits(), 0, &|| {
                Ok::<_, DomainError>(())
            })
            .unwrap();
        assert_eq!(out.status, status);
        assert_eq!(out.classes, classes);
        assert_eq!(out.eligible_samples, n);
        assert_eq!(out.active_score_groups, groups);
        assert_eq!(out.original_samples, 3);
        if n == 2 {
            assert_eq!(ap(&out), Some("1"));
        } else {
            assert!(ap(&out).is_none());
        }
    }
}
#[test]
fn actual_full_input_and_whole_group_draw_exceed_original_count_without_expansion() {
    let reference: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_weighted_ap_reference.json"
    ))
    .unwrap();
    let expected = &reference["large_actual_draw"];
    let f = frame(&[262143, 1]);
    let input: Vec<_> = (0..262144)
        .map(|ordinal| ValidationWeightedRankingRow {
            ordinal,
            group_index: usize::from(ordinal == 262143),
            score: if ordinal == 262143 {
                "2"
            } else if ordinal < 131072 {
                "1"
            } else {
                "0"
            },
            positive: ordinal < 100000 || (131072..231072).contains(&ordinal),
        })
        .collect();
    let p = prepare(&f, &default_policy(), &input);
    assert_eq!(p.original_score_groups(), 3);
    assert_eq!(p.original_samples(), 262144);
    assert!(p.retained_bytes() < 8 * 1024 * 1024);
    let d = draw_with(&f, p.reference_visits(), &[2, 0]);
    let out =
        calculate_validation_weighted_ranking(&p, Some(&d), d.cumulative_visits(), 0, &|| {
            Ok::<_, DomainError>(())
        })
        .unwrap();
    assert_eq!(
        out.eligible_samples,
        expected["weighted_rows"].as_u64().unwrap()
    );
    assert_eq!(out.positive_samples, 400000);
    assert_eq!(out.negative_samples, 124286);
    assert_eq!(out.active_score_groups, 2);
    assert_eq!(ap(&out), expected["q12"].as_str());
    let exact = out.average_precision.as_ref().unwrap();
    assert_eq!(
        exact.exact_numerator.as_deref(),
        expected["numerator"].as_str()
    );
    assert_eq!(
        exact.exact_denominator.as_deref(),
        expected["denominator"].as_str()
    );
    let repeated = calculate_validation_weighted_ranking(
        &p,
        Some(&d),
        out.reference_visits(),
        out.retained_bytes(),
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    assert_eq!(out.content_hash(), repeated.content_hash());
}
#[test]
fn full_original_exact_half_and_single_group_draw_keep_original_certification() {
    let f = frame(&[245760]);
    let input: Vec<_> = (0..245760)
        .map(|ordinal| ValidationWeightedRankingRow {
            ordinal,
            group_index: 0,
            score: if ordinal < 234375 { "1" } else { "0" },
            positive: ordinal < 7 || (234375..237493).contains(&ordinal),
        })
        .collect();
    let p = prepare(&f, &default_policy(), &input);
    let original = point(&p);
    assert_eq!(ap(&original), Some("0.01268724138"));
    let a = original.average_precision.as_ref().unwrap();
    assert_ne!(a.lower_coefficient, a.upper_coefficient);
    assert_eq!(a.exact_numerator.as_deref(), Some("25374482761"));
    assert_eq!(a.exact_denominator.as_deref(), Some("2000000000000"));
    let d = draw(&f, p.reference_visits(), 1023);
    let resampled = calculate_validation_weighted_ranking(
        &p,
        Some(&d),
        d.cumulative_visits(),
        original.retained_bytes(),
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(original.average_precision).unwrap(),
        serde_json::to_value(resampled.average_precision).unwrap()
    );
}
#[test]
fn malformed_original_rows_and_frame_mismatches_never_return_partial_ranking() {
    let f = frame(&[1, 1]);
    let p = default_policy();
    for values in [
        [("NaN", true, 0), ("1", false, 1)],
        [("1e2", true, 0), ("1", false, 1)],
        [("1", true, 0), ("1", false, 0)],
        [("1", true, 0), ("1", false, 2)],
    ] {
        assert!(
            prepare_validation_weighted_ranking(
                &f,
                &p,
                &rows(&values),
                f.reference_visits(),
                0,
                &|| Ok::<_, DomainError>(())
            )
            .is_err()
        );
    }
    let mut input = rows(&[("1", true, 0), ("0", false, 1)]);
    input[1].ordinal = 0;
    assert!(
        prepare_validation_weighted_ranking(&f, &p, &input, f.reference_visits(), 0, &|| Ok::<
            _,
            DomainError,
        >(
            ()
        ))
        .is_err()
    );
    input[1].ordinal = 262144;
    assert!(
        prepare_validation_weighted_ranking(&f, &p, &input, f.reference_visits(), 0, &|| Ok::<
            _,
            DomainError,
        >(
            ()
        ))
        .is_err()
    );
    input[1].ordinal = 1;
    assert!(
        prepare_validation_weighted_ranking(
            &f,
            &p,
            &input[..1],
            f.reference_visits(),
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    assert!(
        prepare_validation_weighted_ranking(
            &f,
            &policy(false, ResearchComparison::Ge, false),
            &input,
            f.reference_visits(),
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    let prepared = prepare(&f, &p, &input);
    let other = frame(&[1, 2]);
    let d = draw(&other, prepared.reference_visits() + 100, 0);
    assert!(
        calculate_validation_weighted_ranking(
            &prepared,
            Some(&d),
            d.cumulative_visits(),
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    let d = draw(&f, prepared.reference_visits(), 0);
    assert!(
        calculate_validation_weighted_ranking(
            &prepared,
            Some(&d),
            prepared.reference_visits(),
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
}
#[test]
fn cancellation_shared_capacity_and_exact_visit_bound_preserve_immutable_inputs() {
    let f = frame(&[1, 2]);
    let p = default_policy();
    let input = rows(&[("0.8", true, 0), ("0.8", false, 1), ("0.3", true, 1)]);
    let before = f.content_hash().to_owned();
    let calls = AtomicUsize::new(0);
    let prepared =
        prepare_validation_weighted_ranking(&f, &p, &input, f.reference_visits(), 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, DomainError>(())
        })
        .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            prepare_validation_weighted_ranking(&f, &p, &input, f.reference_visits(), 0, &|| {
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
    }
    let frozen = content_hash(&prepared).unwrap();
    let d = draw(&f, prepared.reference_visits(), 0);
    calls.store(0, Ordering::SeqCst);
    let out = calculate_validation_weighted_ranking(
        &prepared,
        Some(&d),
        d.cumulative_visits(),
        0,
        &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, DomainError>(())
        },
    )
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            calculate_validation_weighted_ranking(
                &prepared,
                Some(&d),
                d.cumulative_visits(),
                0,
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
    let max = ValidationRules::baseline().maximum_visits;
    let charged = out.reference_visits() - d.cumulative_visits();
    let limit =
        calculate_validation_weighted_ranking(&prepared, Some(&d), max - charged, 0, &|| {
            Ok::<_, DomainError>(())
        })
        .unwrap();
    assert_eq!(limit.reference_visits(), max);
    assert_eq!(limit.content_hash(), out.content_hash());
    assert_eq!(
        calculate_validation_weighted_ranking(&prepared, Some(&d), max - charged + 1, 0, &|| Ok::<
            _,
            DomainError,
        >(
            ()
        ))
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    assert!(
        prepare_validation_weighted_ranking(&f, &p, &input, 0, 0, &|| Ok::<_, DomainError>(()))
            .is_err()
    );
    for reserved in [ValidationRules::baseline().maximum_frozen_bytes, usize::MAX] {
        assert_eq!(
            prepare_validation_weighted_ranking(
                &f,
                &p,
                &input,
                f.reference_visits(),
                reserved,
                &|| Ok::<_, DomainError>(())
            )
            .unwrap_err()
            .code,
            "capacity_exceeded"
        );
        assert_eq!(
            calculate_validation_weighted_ranking(
                &prepared,
                Some(&d),
                d.cumulative_visits(),
                reserved,
                &|| Ok::<_, DomainError>(())
            )
            .unwrap_err()
            .code,
            "capacity_exceeded"
        );
    }
    assert_eq!(content_hash(&prepared).unwrap(), frozen);
    assert_eq!(f.content_hash(), before);
}
