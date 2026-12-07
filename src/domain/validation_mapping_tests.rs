use super::*;
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_trigger::ComparisonTriggerPolicy,
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
    validation_pav::{ValidationPavObservation, fit_validation_pav},
};
use ValidationMappingExtrapolation as X;
use serde::Deserialize;
use std::cell::Cell;

fn check() -> Result<()> {
    Ok(())
}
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
fn data(groups: &[(usize, usize)]) -> Vec<(String, String, bool)> {
    let mut rows = Vec::new();
    for (score, &(positive, samples)) in groups.iter().enumerate() {
        for i in 0..samples {
            rows.push((
                format!("{:064x}", rows.len()),
                score.to_string(),
                i < positive,
            ));
        }
    }
    rows
}
fn fit_with_policy(
    policy: &ComparisonTriggerPolicy,
    data: &[(String, String, bool)],
) -> ValidationPavFit {
    let rows: Vec<_> = data
        .iter()
        .enumerate()
        .map(
            |(ordinal, (id, score, positive))| ValidationPavObservation {
                ordinal,
                sample_id: id,
                score,
                positive: *positive,
            },
        )
        .collect();
    fit_validation_pav(policy, &rows, &ValidationRules::baseline(), 0, &check).unwrap()
}
fn standard(data: &[(String, String, bool)]) -> ValidationPavFit {
    fit_with_policy(&policy(true, ResearchComparison::Ge, false), data)
}
fn mapper(fit: &ValidationPavFit) -> ValidationPavMap<'_> {
    ValidationPavMap::new(fit, &ValidationRules::baseline(), 0, &check).unwrap()
}
fn block(map: &ValidationPavMap<'_>, score: &str) -> ValidationMappedBlock {
    map.map(score, 0, &check).unwrap().block.unwrap()
}

#[test]
fn step_boundaries_preserve_merged_interiors_and_the_full_training_range() {
    let fit = standard(&data(&[(0, 1), (2, 2), (0, 2), (2, 2)]));
    let map = mapper(&fit);
    assert!(std::ptr::eq(map.fit(), &fit));
    for (score, ordinal, probability, boundary, extrapolation) in [
        ("-1", 0, "0", false, X::BelowOriginalScoreRange),
        ("0", 0, "0", true, X::WithinTrainingRange),
        (
            "0.9999999999999999999999999999",
            0,
            "0",
            false,
            X::WithinTrainingRange,
        ),
        ("1", 1, "0.5", true, X::WithinTrainingRange),
        ("2", 1, "0.5", false, X::WithinTrainingRange),
        (
            "2.9999999999999999999999999999",
            1,
            "0.5",
            false,
            X::WithinTrainingRange,
        ),
        ("3", 2, "1", true, X::WithinTrainingRange),
        (
            "3.0000000000000000000000000001",
            2,
            "1",
            false,
            X::AboveOriginalScoreRange,
        ),
    ] {
        let value = block(&map, score);
        assert_eq!(
            (
                value.ordinal,
                value.probability.as_str(),
                value.at_left_boundary,
                value.extrapolation
            ),
            (ordinal, probability, boundary, extrapolation)
        );
        let original = &fit.blocks()[ordinal];
        assert_eq!(
            (
                value.first_group,
                value.through_group,
                value.positive,
                value.samples
            ),
            (
                original.first_group,
                original.through_group,
                original.positive,
                original.samples
            )
        );
    }
    let fit = standard(&data(&[(0, 2), (2, 2), (0, 2)]));
    let map = mapper(&fit);
    assert_eq!(block(&map, "1.5").extrapolation, X::WithinTrainingRange);
    assert_eq!(block(&map, "2").extrapolation, X::WithinTrainingRange);
    assert!(!block(&map, "2").at_left_boundary);
    assert_eq!(
        block(&map, "2.0000000000001").extrapolation,
        X::AboveOriginalScoreRange
    );
}

#[test]
fn equal_probabilities_retain_each_original_block_boundary() {
    let fit = standard(&data(&[(1, 2), (2, 4), (3, 6)]));
    let map = mapper(&fit);
    for index in 0..3 {
        let b = block(&map, &index.to_string());
        assert_eq!(b.ordinal, index);
        assert_eq!(b.probability, "0.5");
        assert!(b.at_left_boundary);
    }
    assert_eq!(block(&map, "0.9999999999999").ordinal, 0);
    assert_eq!(block(&map, "1.9999999999999").ordinal, 1);
}

#[test]
fn probabilities_match_independent_exact_rationals_including_both_half_even_directions() {
    #[derive(Deserialize)]
    struct Case {
        positive: usize,
        samples: usize,
        probability: String,
    }
    #[derive(Deserialize)]
    struct Reference {
        cases: Vec<Case>,
    }
    let reference: Reference = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_mapping_reference.json"
    ))
    .unwrap();
    let groups: Vec<_> = reference
        .cases
        .iter()
        .map(|c| (c.positive, c.samples))
        .collect();
    let fit = standard(&data(&groups));
    assert_eq!(fit.blocks().len(), groups.len());
    let map = mapper(&fit);
    for (i, expected) in reference.cases.iter().enumerate() {
        let value = block(&map, &i.to_string());
        assert_eq!(value.probability, expected.probability);
        assert_eq!(
            (value.positive, value.samples),
            (expected.positive, expected.samples)
        );
    }
}

#[test]
fn continuous_low_events_reverse_the_lookup_but_not_original_axis_extrapolation() {
    for comparison in [
        ResearchComparison::Lt,
        ResearchComparison::Le,
        ResearchComparison::Gt,
        ResearchComparison::Ge,
    ] {
        let low = matches!(comparison, ResearchComparison::Lt | ResearchComparison::Le);
        let samples = data(if low {
            &[(1, 1), (0, 1)]
        } else {
            &[(0, 1), (1, 1)]
        });
        let fit = fit_with_policy(&policy(false, comparison, true), &samples);
        let map = mapper(&fit);
        assert_eq!(block(&map, "0").probability, if low { "1" } else { "0" });
        assert_eq!(block(&map, "1").probability, if low { "0" } else { "1" });
        assert_eq!(block(&map, "0.5").probability, "0");
        assert_eq!(block(&map, "-1").extrapolation, X::BelowOriginalScoreRange);
        assert_eq!(block(&map, "2").extrapolation, X::AboveOriginalScoreRange);
        assert_eq!(
            map.map("0.5", 0, &check).unwrap().oriented_score.as_deref(),
            Some(if low { "-0.5" } else { "0.5" })
        );
        let binary = fit_binary(comparison);
        let map = mapper(&binary);
        assert_eq!(block(&map, "0").probability, "0");
        assert_eq!(block(&map, "1").probability, "1");
    }
}
fn fit_binary(comparison: ResearchComparison) -> ValidationPavFit {
    fit_with_policy(&policy(true, comparison, false), &data(&[(0, 1), (1, 1)]))
}

#[test]
fn exact_score_resolution_magnitude_and_canonical_decimal_forms_survive_mapping() {
    let mut rows = data(&[(0, 1), (1, 1)]);
    rows[0].1 = "1.0000000000001".into();
    rows[1].1 = "1.0000000000002".into();
    let fit = standard(&rows);
    let map = mapper(&fit);
    assert_eq!(block(&map, "1.00000000000015").ordinal, 0);
    assert_eq!(block(&map, "1.0000000000002").ordinal, 1);
    assert_eq!(
        map.map("-0", 0, &check).unwrap(),
        map.map("0.000", 0, &check).unwrap()
    );
    for comparison in [ResearchComparison::Ge, ResearchComparison::Le] {
        let low = comparison == ResearchComparison::Le;
        let mut rows = data(if low {
            &[(1, 1), (0, 1)]
        } else {
            &[(0, 1), (1, 1)]
        });
        rows[0].1 = Decimal::MIN.to_string();
        rows[1].1 = Decimal::MAX.to_string();
        let fit = fit_with_policy(&policy(false, comparison, true), &rows);
        let map = mapper(&fit);
        for (score, expected) in [
            (&rows[0].1, if low { "1" } else { "0" }),
            (&rows[1].1, if low { "0" } else { "1" }),
        ] {
            let b = block(&map, score);
            assert_eq!(b.probability, expected);
            assert!(b.at_left_boundary);
            assert_eq!(b.extrapolation, X::WithinTrainingRange);
        }
    }
}

#[test]
fn empty_one_class_and_no_event_keep_distinct_status_without_a_default_probability() {
    for (policy, rows, status) in [
        (
            policy(true, ResearchComparison::Ge, false),
            data(&[]),
            ValidationPavStatus::NoEligibleSamples,
        ),
        (
            policy(true, ResearchComparison::Ge, false),
            data(&[(1, 1)]),
            ValidationPavStatus::PositiveOnly,
        ),
        (
            policy(true, ResearchComparison::Ge, false),
            data(&[(0, 1)]),
            ValidationPavStatus::NegativeOnly,
        ),
        (
            policy(false, ResearchComparison::Ge, false),
            data(&[]),
            ValidationPavStatus::NotApplicable,
        ),
    ] {
        let fit = fit_with_policy(&policy, &rows);
        let map = mapper(&fit);
        let value = map.map("0.25", 0, &check).unwrap();
        assert_eq!(value.fit_status, status);
        assert!(value.block.is_none());
        assert_eq!(
            value.oriented_score.is_none(),
            status == ValidationPavStatus::NotApplicable
        );
        for invalid in [
            "",
            "+0",
            "00",
            "1.",
            ".5",
            "1e-3",
            "NaN",
            " 1",
            "0.00000000000000000000000000001",
            "79228162514264337593543950336",
        ] {
            assert!(map.map(invalid, 0, &check).is_err(), "{invalid}");
        }
        assert!(map.map(&"1".repeat(8192), 0, &check).is_err());
    }
}

#[test]
fn frozen_identity_is_deterministic_and_binds_original_fit_and_registered_policy() {
    let mut rows = data(&[(1, 2), (1, 2)]);
    let fit = standard(&rows);
    let rules = ValidationRules::baseline();
    let map = mapper(&fit);
    let repeat = ValidationPavMap::new(&fit, &rules, 1024, &check).unwrap();
    assert_eq!(map.content_hash(), repeat.content_hash());
    assert_eq!(
        map.map("1.00", 0, &check).unwrap(),
        repeat.map("1", 4096, &check).unwrap()
    );
    rows[0].2 = false;
    rows[1].2 = true;
    let different = standard(&rows);
    let changed = mapper(&different);
    assert_eq!(block(&map, "1"), block(&changed, "1"));
    assert_ne!(map.content_hash(), changed.content_hash());
    let mut invalid = rules;
    invalid.probability_decimal_places = 13;
    assert!(ValidationPavMap::new(&fit, &invalid, 0, &check).is_err());
    assert_eq!(
        map.map("1", 0, &check).unwrap(),
        repeat.map("1", 0, &check).unwrap()
    );
}

#[test]
fn construction_and_lookup_have_exact_joint_budget_edges_and_atomic_cancellation() {
    let fit = standard(&data(&[(0, 1), (2, 2), (0, 2), (1, 1)]));
    let before = serde_json::to_vec(&fit).unwrap();
    let rules = ValidationRules::baseline();
    let map = mapper(&fit);
    let available = rules.maximum_frozen_bytes - fit.retained_bytes() - map.retained_bytes();
    let exact = ValidationPavMap::new(&fit, &rules, available, &check).unwrap();
    assert_eq!(map.content_hash(), exact.content_hash());
    assert_eq!(
        ValidationPavMap::new(&fit, &rules, available + 1, &check)
            .err()
            .unwrap()
            .code,
        "capacity_exceeded"
    );
    assert!(ValidationPavMap::new(&fit, &rules, usize::MAX, &check).is_err());
    assert_eq!(
        map.map("1", available - SCORE_BYTES, &check).unwrap(),
        map.map("1", 0, &check).unwrap()
    );
    assert_eq!(
        map.map("1", available - SCORE_BYTES + 1, &check)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    let calls = Cell::new(0);
    ValidationPavMap::new(&fit, &rules, 0, &|| {
        calls.set(calls.get() + 1);
        check()
    })
    .unwrap();
    for fail_at in 0..calls.get() {
        let n = Cell::new(0);
        let e = ValidationPavMap::new(&fit, &rules, 0, &|| {
            let i = n.get();
            n.set(i + 1);
            if i == fail_at {
                Err(DomainError::new("cancelled", "synthetic", "cancelled"))
            } else {
                Ok(())
            }
        })
        .err()
        .unwrap();
        assert_eq!(e.code, "cancelled");
    }
    calls.set(0);
    map.map("1.5", 0, &|| {
        calls.set(calls.get() + 1);
        check()
    })
    .unwrap();
    for fail_at in 0..calls.get() {
        let n = Cell::new(0);
        let e = map
            .map("1.5", 0, &|| {
                let i = n.get();
                n.set(i + 1);
                if i == fail_at {
                    Err(DomainError::new("cancelled", "synthetic", "cancelled"))
                } else {
                    Ok(())
                }
            })
            .unwrap_err();
        assert_eq!(e.code, "cancelled");
    }
    assert_eq!(before, serde_json::to_vec(&fit).unwrap());
    assert_eq!(
        map.map("1.5", 0, &check).unwrap(),
        exact.map("1.5", 0, &check).unwrap()
    );
}

#[test]
fn maximum_frozen_block_index_stays_within_the_joint_bound_and_uses_logarithmic_lookup() {
    let n = ValidationRules::baseline().maximum_samples;
    let rows: Vec<_> = (0..n)
        .map(|i| (format!("{i:064x}"), i.to_string(), i >= n / 2))
        .collect();
    let fit = standard(&rows);
    assert_eq!(fit.blocks().len(), n);
    let calls = Cell::new(0);
    let map = ValidationPavMap::new(&fit, &ValidationRules::baseline(), 0, &|| {
        calls.set(calls.get() + 1);
        check()
    })
    .unwrap();
    assert!(calls.get() <= n + n / 128 + 3);
    for ordinal in [0, n / 2 - 1, n / 2, n - 1] {
        calls.set(0);
        let value = map
            .map(&ordinal.to_string(), 0, &|| {
                calls.set(calls.get() + 1);
                check()
            })
            .unwrap();
        let block = value.block.unwrap();
        assert_eq!(block.ordinal, ordinal);
        assert!(block.at_left_boundary);
        assert_eq!(block.probability, if ordinal < n / 2 { "0" } else { "1" });
        assert!(calls.get() <= 20);
    }
    assert!(
        fit.retained_bytes() + map.retained_bytes() + SCORE_BYTES
            <= ValidationRules::baseline().maximum_frozen_bytes
    );
}
