use super::*;
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
};
use ValidationPavStatus as S;
use serde::Deserialize;
use std::cell::Cell;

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
                    threshold: "0.5".into(),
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
fn standard() -> ComparisonTriggerPolicy {
    policy(true, ResearchComparison::Ge, false)
}
fn check() -> Result<()> {
    Ok(())
}
fn data(groups: &[(usize, usize)]) -> Vec<(String, String, bool)> {
    let mut result = Vec::new();
    for (index, (positive, count)) in groups.iter().enumerate() {
        for i in 0..*count {
            result.push((
                format!("{:064x}", result.len() + 1),
                index.to_string(),
                i < *positive,
            ));
        }
    }
    result
}
fn rows(data: &[(String, String, bool)]) -> Vec<ValidationPavObservation<'_>> {
    data.iter()
        .enumerate()
        .map(
            |(ordinal, (id, score, positive))| ValidationPavObservation {
                ordinal,
                sample_id: id,
                score,
                positive: *positive,
            },
        )
        .collect()
}
fn run(rows: &[ValidationPavObservation<'_>]) -> ValidationPavFit {
    fit_validation_pav(&standard(), rows, &ValidationRules::baseline(), 0, &check).unwrap()
}
fn blocks(fit: &ValidationPavFit) -> Vec<[usize; 4]> {
    fit.blocks()
        .iter()
        .map(|b| [b.first_group, b.through_group, b.positive, b.samples])
        .collect()
}

#[test]
fn integer_pav_matches_independent_exhaustive_constrained_optimization() {
    #[derive(Deserialize)]
    struct Case {
        groups: Vec<(usize, usize)>,
        status: String,
        blocks: Vec<[usize; 4]>,
    }
    #[derive(Deserialize)]
    struct Reference {
        cases: Vec<Case>,
    }
    let reference: Reference = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_pav_reference.json"
    ))
    .unwrap();
    for case in reference.cases {
        let data = data(&case.groups);
        let result = run(&rows(&data));
        assert_eq!(blocks(&result), case.blocks, "{:?}", case.groups);
        assert_eq!(
            serde_json::to_value(result.status())
                .unwrap()
                .as_str()
                .unwrap(),
            case.status
        );
        assert_eq!(
            result
                .groups()
                .iter()
                .map(|g| (g.positive, g.samples))
                .collect::<Vec<_>>(),
            case.groups
        );
        assert_eq!(result.eligible_samples(), data.len());
        assert_eq!(
            result.positive_samples() + result.negative_samples(),
            data.len()
        );
        for pair in result.blocks().windows(2) {
            assert_eq!(pair[0].through_group, pair[1].first_group);
            assert!(
                pair[0].positive as u128 * pair[1].samples as u128
                    <= pair[1].positive as u128 * pair[0].samples as u128
            );
        }
    }
}

#[test]
fn unequal_weights_cascade_and_equal_rates_keep_original_boundaries() {
    let d = data(&[(3, 4), (1, 2), (0, 3), (2, 2)]);
    let result = run(&rows(&d));
    assert_eq!(blocks(&result), vec![[0, 3, 4, 9], [3, 4, 2, 2]]);
    assert_eq!(result.positive_samples(), 6);
    assert_eq!(result.negative_samples(), 5);
    let d = data(&[(1, 2), (2, 4), (3, 6)]);
    assert_eq!(
        blocks(&run(&rows(&d))),
        vec![[0, 1, 1, 2], [1, 2, 2, 4], [2, 3, 3, 6]]
    );
    let d = data(&[(1, 1), (0, 1), (1, 1), (0, 1)]);
    assert_eq!(blocks(&run(&rows(&d))), vec![[0, 2, 1, 2], [2, 4, 1, 2]]);
}

#[test]
fn exact_score_ties_are_grouped_before_pooling_without_display_rounding() {
    let mut d = data(&[(1, 3), (1, 1)]);
    for (i, (_, score, _)) in d.iter_mut().enumerate() {
        *score = ["0.50", "0.5", "0.500000", "0.5000000000001"][i].into();
    }
    let result = run(&rows(&d));
    assert_eq!(result.groups().len(), 2);
    assert_eq!(
        (result.groups()[0].samples, result.groups()[0].positive),
        (3, 1)
    );
    assert_eq!(result.groups()[0].original_score, "0.5");
    assert_eq!(result.groups()[1].oriented_score, "0.5000000000001");
    assert_eq!(blocks(&result), vec![[0, 1, 1, 3], [1, 2, 1, 1]]);
}

#[test]
fn input_order_and_equivalent_decimals_preserve_identity_but_original_facts_do_not() {
    let mut d = data(&[(1, 2), (1, 2)]);
    let expected = run(&rows(&d));
    let mut r = rows(&d);
    r.reverse();
    assert_eq!(run(&r).content_hash(), expected.content_hash());
    r.rotate_left(1);
    assert_eq!(run(&r).content_hash(), expected.content_hash());
    drop(r);
    for (_, score, _) in &mut d {
        score.push_str(".000");
    }
    assert_eq!(run(&rows(&d)).content_hash(), expected.content_hash());
    d[0].2 = false;
    d[1].2 = true;
    let changed = run(&rows(&d));
    assert_eq!(changed.groups(), expected.groups());
    assert_eq!(changed.blocks(), expected.blocks());
    assert_ne!(changed.input_hash(), expected.input_hash());
    let mut r = rows(&d);
    r[0].ordinal = 50;
    assert_ne!(run(&r).input_hash(), changed.input_hash());
}

#[test]
fn continuous_lower_event_reverses_coordinate_but_binary_less_than_does_not() {
    let d = data(&[(0, 1), (1, 1)]);
    let r = rows(&d);
    let rules = ValidationRules::baseline();
    for comparison in [
        ResearchComparison::Gt,
        ResearchComparison::Ge,
        ResearchComparison::Lt,
        ResearchComparison::Le,
    ] {
        let binary =
            fit_validation_pav(&policy(true, comparison, false), &r, &rules, 0, &check).unwrap();
        assert_eq!(
            binary.direction(),
            Some(ValidationRankingDirection::HigherPositive)
        );
        assert_eq!(blocks(&binary), vec![[0, 1, 0, 1], [1, 2, 1, 1]]);
        let continuous =
            fit_validation_pav(&policy(false, comparison, true), &r, &rules, 0, &check).unwrap();
        if matches!(comparison, ResearchComparison::Lt | ResearchComparison::Le) {
            assert_eq!(
                continuous.direction(),
                Some(ValidationRankingDirection::LowerPositive)
            );
            assert_eq!(continuous.groups()[0].original_score, "1");
            assert_eq!(continuous.groups()[0].oriented_score, "-1");
            assert_eq!(blocks(&continuous), vec![[0, 2, 1, 2]]);
        } else {
            assert_eq!(blocks(&continuous), blocks(&binary));
        }
    }
}

#[test]
fn full_decimal_extremes_and_negative_scores_stay_exact_under_orientation() {
    let mut d = data(&[(1, 1), (0, 1), (1, 1)]);
    for (row, value) in d.iter_mut().zip([
        Decimal::MIN.to_string(),
        "-0.0000000000000000000000000001".into(),
        Decimal::MAX.to_string(),
    ]) {
        row.1 = value;
    }
    let fit = fit_validation_pav(
        &policy(false, ResearchComparison::Lt, true),
        &rows(&d),
        &ValidationRules::baseline(),
        0,
        &check,
    )
    .unwrap();
    assert_eq!(fit.groups()[0].oriented_score, Decimal::MIN.to_string());
    assert_eq!(fit.groups()[2].oriented_score, Decimal::MAX.to_string());
    assert_eq!(
        fit.groups()[1].oriented_score,
        "0.0000000000000000000000000001"
    );
    assert_eq!(fit.eligible_samples(), 3);
}

#[test]
fn exact_integer_ratios_preserve_a_one_unit_cross_product_difference() {
    let d = data(&[(1023, 2047), (1024, 2049)]);
    let fit = run(&rows(&d));
    assert_eq!(1024u128 * 2047 - 1023u128 * 2049, 1);
    assert_eq!(blocks(&fit), vec![[0, 1, 1023, 2047], [1, 2, 1024, 2049]]);
    let reversed = fit_validation_pav(
        &policy(false, ResearchComparison::Lt, true),
        &rows(&d),
        &ValidationRules::baseline(),
        0,
        &check,
    )
    .unwrap();
    assert_eq!(blocks(&reversed), vec![[0, 2, 2047, 4096]]);
}

#[test]
fn empty_no_event_and_both_single_classes_never_produce_a_default_mapper() {
    assert_eq!(run(&[]).status(), S::NoEligibleSamples);
    assert!(run(&[]).blocks().is_empty());
    let p = policy(false, ResearchComparison::Ge, false);
    let rules = ValidationRules::baseline();
    let none = fit_validation_pav(&p, &[], &rules, 0, &check).unwrap();
    assert_eq!(none.status(), S::NotApplicable);
    assert!(none.groups().is_empty() && none.blocks().is_empty());
    for (groups, status) in [
        (vec![(0, 2), (0, 3)], S::NegativeOnly),
        (vec![(2, 2), (3, 3)], S::PositiveOnly),
    ] {
        let d = data(&groups);
        let r = rows(&d);
        let fit = run(&r);
        assert_eq!(fit.status(), status);
        assert_eq!(fit.groups().len(), 2);
        assert!(fit.blocks().is_empty());
        assert_eq!(
            fit_validation_pav(&p, &r, &rules, 0, &check)
                .unwrap_err()
                .field,
            "validation_pav_event"
        );
    }
}

#[test]
fn duplicate_original_ids_ordinals_and_malformed_inputs_are_rejected() {
    let d = data(&[(1, 2)]);
    let rules = ValidationRules::baseline();
    let p = standard();
    let mut r = rows(&d);
    r[1].ordinal = 0;
    assert_eq!(
        fit_validation_pav(&p, &r, &rules, 0, &check)
            .unwrap_err()
            .field,
        "validation_pav_ordinal"
    );
    r[1].ordinal = 1;
    let id = r[0].sample_id;
    r[1].sample_id = id;
    assert_eq!(
        fit_validation_pav(&p, &r, &rules, 0, &check)
            .unwrap_err()
            .field,
        "validation_pav_sample_id"
    );
    r[1].sample_id = &d[1].0;
    for bad in [
        "",
        "abc",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    ] {
        r[0].sample_id = bad;
        assert_eq!(
            fit_validation_pav(&p, &r, &rules, 0, &check)
                .unwrap_err()
                .field,
            "validation_pav_sample_id"
        );
    }
    r[0].sample_id = &d[0].0;
    for score in ["NaN", "1e-3", "01.0", "0.00000000000000000000000000001"] {
        r[0].score = score;
        assert!(fit_validation_pav(&p, &r, &rules, 0, &check).is_err());
    }
    let oversized = "1".repeat(1000);
    r[0].score = &oversized;
    assert_eq!(
        fit_validation_pav(&p, &r, &rules, 0, &check)
            .unwrap_err()
            .field,
        "validation_pav_score"
    );
    r[0].score = "0";
    r[0].ordinal = rules.maximum_samples;
    assert_eq!(
        fit_validation_pav(&p, &r, &rules, 0, &check)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}

#[test]
fn joint_workspace_accepts_the_exact_remaining_budget_and_rejects_one_more_byte() {
    let d = data(&[(3, 4), (1, 2), (0, 3), (2, 2)]);
    let r = rows(&d);
    let rules = ValidationRules::baseline();
    let p = standard();
    let expected = run(&r);
    let (mut low, mut high) = (0, rules.maximum_frozen_bytes);
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if fit_validation_pav(&p, &r, &rules, mid, &check).is_ok() {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    assert!(low > 0);
    assert_eq!(
        fit_validation_pav(&p, &r, &rules, low, &check)
            .unwrap()
            .content_hash(),
        expected.content_hash()
    );
    assert_eq!(
        fit_validation_pav(&p, &r, &rules, low + 1, &check)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert!(fit_validation_pav(&p, &r, &rules, usize::MAX, &check).is_err());
    assert!(expected.retained_bytes() <= rules.maximum_frozen_bytes - low);
}

#[test]
fn maximum_single_experiment_and_cascaded_pooling_remain_bounded() {
    let rules = ValidationRules::baseline();
    let n = rules.maximum_samples;
    let d: Vec<_> = (0..n)
        .map(|i| (format!("{:064x}", i + 1), i.to_string(), i < n / 2))
        .collect();
    let mut r = rows(&d);
    let calls = Cell::new(0);
    let fit = fit_validation_pav(&standard(), &r, &rules, 0, &|| {
        calls.set(calls.get() + 1);
        check()
    })
    .unwrap();
    assert_eq!(fit.groups().len(), n);
    assert_eq!(blocks(&fit), vec![[0, n, n / 2, n]]);
    assert!(calls.get() < 8 * n + 100);
    assert!(fit.retained_bytes() <= rules.maximum_frozen_bytes);
    r.push(ValidationPavObservation {
        ordinal: n,
        sample_id: &d[0].0,
        score: "0",
        positive: false,
    });
    assert_eq!(
        fit_validation_pav(&standard(), &r, &rules, 0, &check)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}

#[test]
fn cancellation_at_every_small_fit_boundary_returns_no_partial_fit_or_changed_input() {
    #[derive(Debug, PartialEq)]
    enum Error {
        Domain(DomainError),
        Cancelled,
    }
    impl From<DomainError> for Error {
        fn from(e: DomainError) -> Self {
            Self::Domain(e)
        }
    }
    let d = data(&[(3, 4), (1, 2), (0, 3), (2, 2)]);
    let r = rows(&d);
    let rules = ValidationRules::baseline();
    let p = standard();
    let calls = Cell::new(0);
    let expected = fit_validation_pav(&p, &r, &rules, 0, &|| {
        calls.set(calls.get() + 1);
        check()
    })
    .unwrap();
    let total = calls.get();
    for cancel_at in 0..total {
        calls.set(0);
        let result = fit_validation_pav(&p, &r, &rules, 0, &|| {
            let old = calls.get();
            calls.set(old + 1);
            if old == cancel_at {
                Err(Error::Cancelled)
            } else {
                Ok(())
            }
        });
        assert_eq!(result.unwrap_err(), Error::Cancelled);
    }
    assert_eq!(run(&r).content_hash(), expected.content_hash());
}
