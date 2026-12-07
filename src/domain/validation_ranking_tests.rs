use super::*;
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    outcome_access::OutcomeTarget,
    research_request::{ResearchMetric, ResearchTarget},
};
use serde::Deserialize;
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
fn rows<'a>(values: &'a [(&'a str, bool)]) -> Vec<ValidationRankingObservation<'a>> {
    values
        .iter()
        .enumerate()
        .map(
            |(ordinal, (score, positive))| ValidationRankingObservation {
                ordinal,
                score,
                positive: *positive,
            },
        )
        .collect()
}
fn run(input: &[ValidationRankingObservation<'_>]) -> ValidationRankingResult {
    calculate_validation_ranking(
        &policy(true, ResearchComparison::Ge, false),
        input,
        &ValidationRules::baseline(),
        0,
        &|| Ok::<(), DomainError>(()),
    )
    .unwrap()
}
fn ap(result: &ValidationRankingResult) -> Option<&str> {
    result.average_precision().and_then(|v| v.value.as_deref())
}

#[test]
fn hand_curve_groups_ties_and_ap_is_not_trapezoidal_area_or_rounded_terms() {
    let input = rows(&[("0.9", true), ("0.8", false), ("0.8", true), ("0.1", true)]);
    let result = run(&input);
    assert_eq!(ap(&result), Some("0.805555555556")); // 1/3 +2/9 +1/4 =29/36.
    assert_eq!(result.curve().len(), 3);
    assert_eq!(
        result
            .curve()
            .iter()
            .map(|p| (
                p.tied_positive,
                p.tied_negative,
                p.true_positive,
                p.false_positive
            ))
            .collect::<Vec<_>>(),
        [(1, 0, 1, 0), (1, 1, 2, 1), (1, 0, 3, 1)]
    );
    assert_eq!(result.curve()[1].precision, "0.666666666667");
    assert_eq!(result.curve()[1].recall.as_deref(), Some("0.666666666667"));
    let exact = result.average_precision().unwrap();
    assert_eq!(exact.exact_numerator.as_deref(), Some("29"));
    assert_eq!(exact.exact_denominator.as_deref(), Some("36"));
    assert_ne!(ap(&result), Some("0.805555555555"));
    let separate = run(&rows(&[
        ("4", true),
        ("3", false),
        ("2", true),
        ("1", true),
    ]));
    assert_eq!(ap(&separate), ap(&result));
}

#[test]
fn numerical_ties_input_permutations_and_page_boundaries_preserve_results() {
    let mut input = rows(&[
        ("0.50", true),
        ("0.5", false),
        ("0.500", true),
        ("0.1", false),
    ]);
    let original = run(&input);
    assert_eq!(ap(&original), Some("0.666666666667"));
    assert_eq!(original.curve()[0].threshold, "0.5");
    assert_eq!(
        (
            original.curve()[0].tied_positive,
            original.curve()[0].tied_negative
        ),
        (2, 1)
    );
    input.reverse();
    assert_eq!(run(&input).content_hash(), original.content_hash());
    input.rotate_left(1);
    assert_eq!(run(&input).content_hash(), original.content_hash());
    let first = run(&input[..2]);
    let second = run(&input[2..]);
    assert_ne!((ap(&first), ap(&second)), (ap(&original), ap(&original)));
    let all_tied = run(&rows(&[("1", true), ("1.0", false), ("1.00", false)]));
    assert_eq!(ap(&all_tied), Some("0.333333333333"));
}

#[test]
fn score_order_uses_all_original_digits_without_probability_clipping() {
    let result = run(&rows(&[
        ("9007199254740992", false),
        ("9007199254740993", true),
    ]));
    assert_eq!(ap(&result), Some("1"));
    assert_eq!(result.curve()[0].threshold, "9007199254740993");
    let result = run(&rows(&[
        ("0.5", false),
        ("0.5000000000000000000000000001", true),
    ]));
    assert_eq!(result.curve().len(), 2);
    assert_eq!(ap(&result), Some("1"));
    let result = run(&rows(&[
        ("-79228162514264337593543950335", true),
        ("79228162514264337593543950335", false),
    ]));
    assert_eq!(ap(&result), Some("0.5"));
}

#[test]
fn empty_single_classes_and_undefined_continuous_events_have_separate_states() {
    let empty = run(&[]);
    assert_eq!(empty.status(), ValidationRankingStatus::NoEligibleSamples);
    assert_eq!(empty.classes(), ValidationRankingClasses::Empty);
    assert!(ap(&empty).is_none());
    let negative = run(&rows(&[("1", false), ("0", false)]));
    assert_eq!(
        negative.status(),
        ValidationRankingStatus::NoPositiveSamples
    );
    assert_eq!(negative.classes(), ValidationRankingClasses::NegativeOnly);
    assert!(
        negative
            .curve()
            .iter()
            .all(|p| p.precision == "0" && p.recall.is_none())
    );
    assert!(ap(&negative).is_none());
    let positive = run(&rows(&[("1", true), ("0", true)]));
    assert_eq!(positive.classes(), ValidationRankingClasses::PositiveOnly);
    assert_eq!(ap(&positive), Some("1"));
    let undefined = policy(false, ResearchComparison::Ge, false);
    let empty =
        calculate_validation_ranking(&undefined, &[], &ValidationRules::baseline(), 0, &|| {
            Ok::<(), DomainError>(())
        })
        .unwrap();
    assert_eq!(empty.status(), ValidationRankingStatus::NotApplicable);
    assert!(empty.direction().is_none());
    assert!(
        calculate_validation_ranking(
            &undefined,
            &rows(&[("1", true)]),
            &ValidationRules::baseline(),
            0,
            &|| Ok::<(), DomainError>(())
        )
        .is_err()
    );
}

#[test]
fn binary_condition_never_flips_positive_model_scores_but_continuous_low_event_does() {
    let input = rows(&[("2", true), ("1", false)]);
    for comparison in [
        ResearchComparison::Gt,
        ResearchComparison::Ge,
        ResearchComparison::Lt,
        ResearchComparison::Le,
    ] {
        let binary = calculate_validation_ranking(
            &policy(true, comparison, false),
            &input,
            &ValidationRules::baseline(),
            0,
            &|| Ok::<(), DomainError>(()),
        )
        .unwrap();
        assert_eq!(
            binary.direction(),
            Some(ValidationRankingDirection::HigherPositive)
        );
        assert_eq!(ap(&binary), Some("1"));
        let continuous = calculate_validation_ranking(
            &policy(false, comparison, true),
            &input,
            &ValidationRules::baseline(),
            0,
            &|| Ok::<(), DomainError>(()),
        )
        .unwrap();
        let lower = matches!(comparison, ResearchComparison::Lt | ResearchComparison::Le);
        assert_eq!(ap(&continuous), Some(if lower { "0.5" } else { "1" }));
    }
}

#[derive(Deserialize)]
struct Reference {
    synthetic: bool,
    cases: Vec<ReferenceCase>,
}
#[derive(Deserialize)]
struct ReferenceCase {
    rows: Vec<ReferenceRow>,
    curve: serde_json::Value,
    ap: Option<String>,
}
#[derive(Deserialize)]
struct ReferenceRow {
    ordinal: usize,
    score: String,
    positive: bool,
}
#[test]
fn independent_fraction_reference_matches_every_curve_point_and_final_ap() {
    let reference: Reference = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_ranking_reference.json"
    ))
    .unwrap();
    assert!(reference.synthetic);
    assert_eq!(reference.cases.len(), 65);
    for (i, case) in reference.cases.iter().enumerate() {
        let rows: Vec<_> = case
            .rows
            .iter()
            .map(|r| ValidationRankingObservation {
                ordinal: r.ordinal,
                score: &r.score,
                positive: r.positive,
            })
            .collect();
        let actual = run(&rows);
        assert_eq!(
            serde_json::to_value(actual.curve()).unwrap(),
            case.curve,
            "case{i}"
        );
        assert_eq!(ap(&actual), case.ap.as_deref(), "case{i}");
        assert_eq!(actual.eligible_samples(), case.rows.len());
        assert_eq!(
            actual.positive_samples() + actual.negative_samples(),
            case.rows.len()
        );
    }
    let fallback = reference.cases.last().unwrap();
    let rows: Vec<_> = fallback
        .rows
        .iter()
        .map(|r| ValidationRankingObservation {
            ordinal: r.ordinal,
            score: &r.score,
            positive: r.positive,
        })
        .collect();
    assert!(
        run(&rows)
            .average_precision()
            .unwrap()
            .exact_denominator
            .is_none()
    );
}

#[test]
fn exact_half_with_nonterminating_terms_is_certified_without_arbitrary_precision() {
    // P=3125; first234375 ranks include7 positives, next11385 include3118.
    // AP=49/(3125*234375)+3118/245760=25374482761/2e12, an exact Q12 half.
    let rows: Vec<_> = (0..245_760)
        .map(|i| ValidationRankingObservation {
            ordinal: i,
            score: if i < 234_375 { "1" } else { "0" },
            positive: i < 7 || (234_375..237_493).contains(&i),
        })
        .collect();
    let actual = run(&rows);
    assert_eq!(actual.positive_samples(), 3125);
    assert_eq!(actual.curve().len(), 2);
    let ap = actual.average_precision().unwrap();
    assert_eq!(ap.value.as_deref(), Some("0.01268724138"));
    assert_eq!(ap.exact_numerator.as_deref(), Some("25374482761"));
    assert_eq!(ap.exact_denominator.as_deref(), Some("2000000000000"));
    assert_ne!(ap.lower_coefficient, ap.upper_coefficient);
}

#[test]
fn malformed_duplicate_over_limit_and_shared_workspace_rejections_keep_inputs() {
    let rules = ValidationRules::baseline();
    let policy = policy(true, ResearchComparison::Ge, false);
    for score in ["NaN", "1e2", "01", "79228162514264337593543950336"] {
        assert!(
            calculate_validation_ranking(&policy, &rows(&[(score, true)]), &rules, 0, &|| Ok::<
                (),
                DomainError,
            >(
                ()
            ))
            .is_err()
        );
    }
    let duplicate = [
        ValidationRankingObservation {
            ordinal: 0,
            score: "1",
            positive: true,
        },
        ValidationRankingObservation {
            ordinal: 0,
            score: "0",
            positive: false,
        },
    ];
    assert!(
        calculate_validation_ranking(
            &policy,
            &duplicate,
            &rules,
            0,
            &|| Ok::<(), DomainError>(())
        )
        .is_err()
    );
    let input = rows(&[("1", true)]);
    for reserved in [usize::MAX, rules.maximum_frozen_bytes] {
        assert_eq!(
            calculate_validation_ranking(&policy, &input, &rules, reserved, &|| Ok::<
                (),
                DomainError,
            >(()))
            .unwrap_err()
            .code,
            "capacity_exceeded"
        );
    }
    let too_many: Vec<_> = (0..=rules.maximum_total_samples)
        .map(|ordinal| ValidationRankingObservation {
            ordinal,
            score: "1",
            positive: true,
        })
        .collect();
    assert_eq!(
        calculate_validation_ranking(&policy, &too_many, &rules, 0, &|| Ok::<(), DomainError>(()))
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert_eq!(
        run(&too_many[..rules.maximum_total_samples]).eligible_samples(),
        rules.maximum_total_samples
    );
    assert_eq!(input[0].score, "1");
}

#[test]
fn cancellation_in_sorting_preparation_and_at_final_output_preserves_error_type() {
    #[derive(Debug)]
    enum CheckError {
        Cancelled,
        Domain(DomainError),
    }
    impl From<DomainError> for CheckError {
        fn from(e: DomainError) -> Self {
            Self::Domain(e)
        }
    }
    let input = rows(&[("1", true), ("0", false)]);
    let policy = policy(true, ResearchComparison::Ge, false);
    let rules = ValidationRules::baseline();
    let calls = AtomicUsize::new(0);
    let before = calculate_validation_ranking(&policy, &input, &rules, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<(), CheckError>(())
    })
    .unwrap();
    let count = calls.load(Ordering::SeqCst);
    for stop in [0, 1, 3, count - 1] {
        calls.store(0, Ordering::SeqCst);
        let error = calculate_validation_ranking(&policy, &input, &rules, 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == stop {
                Err(CheckError::Cancelled)
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        match error {
            CheckError::Cancelled => {}
            CheckError::Domain(e) => panic!("wrong error {e}"),
        }
    }
    assert_eq!(run(&input).content_hash(), before.content_hash());
}
