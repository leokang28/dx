use super::*;
use crate::domain::{
    validation_bootstrap::{
        ValidationBootstrapGroup, draw_bootstrap_replicate, prepare_bootstrap_groups,
    },
    validation_reliability::ValidationReliabilityAccumulator,
};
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
fn rows<'a>(v: &'a [(&'a str, bool, usize)]) -> Vec<ValidationWeightedReliabilityRow<'a>> {
    v.iter()
        .enumerate()
        .map(
            |(ordinal, (probability, positive, group_index))| ValidationWeightedReliabilityRow {
                ordinal,
                group_index: *group_index,
                probability,
                positive: *positive,
            },
        )
        .collect()
}
fn prepare(
    f: &ValidationBootstrapGroups,
    event: bool,
    r: &[ValidationWeightedReliabilityRow<'_>],
) -> ValidationPreparedWeightedReliability {
    prepare_validation_weighted_reliability(f, event, r, f.reference_visits(), 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap()
}
fn point(p: &ValidationPreparedWeightedReliability) -> ValidationWeightedReliabilityResult {
    calculate_validation_weighted_reliability(p, None, p.reference_visits(), 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap()
}
fn draw_with(
    f: &ValidationBootstrapGroups,
    previous: usize,
    weights: &[u32],
) -> ValidationBootstrapDraw {
    (0..64)
        .map(|i| {
            draw_bootstrap_replicate(f, 0, i, previous, 0, &|| Ok::<_, DomainError>(())).unwrap()
        })
        .find(|d| d.weights() == weights)
        .unwrap()
}

#[test]
fn independent_expanded_reference_matches_all_weights_for_both_probability_mappings() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_weighted_reference.json"
    ))
    .unwrap();
    assert_eq!(fixture["synthetic"], true);
    let f = frame(&[1, 3, 2]);
    assert_eq!(f.content_hash(), fixture["groups_hash"].as_str().unwrap());
    let input = |side: &str| {
        fixture["rows"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(ordinal, r)| ValidationWeightedReliabilityRow {
                ordinal,
                group_index: r["group"].as_u64().unwrap() as usize,
                probability: r[format!("{side}_p")].as_str().unwrap(),
                positive: r["positive"].as_bool().unwrap(),
            })
            .collect::<Vec<_>>()
    };
    let candidate = prepare(&f, true, &input("candidate"));
    let baseline = prepare(&f, true, &input("baseline"));
    let roots = (
        candidate.content_hash().to_owned(),
        baseline.content_hash().to_owned(),
    );
    for vector in fixture["vectors"].as_array().unwrap() {
        let previous = candidate
            .reference_visits()
            .max(baseline.reference_visits());
        let d = vector["replicate"].as_u64().map(|i| {
            draw_bootstrap_replicate(&f, 0, i as usize, previous, 0, &|| Ok::<_, DomainError>(()))
                .unwrap()
        });
        if let Some(d) = &d {
            assert_eq!(
                serde_json::to_value(d.weights()).unwrap(),
                vector["weights"]
            );
        }
        let mut visits = d.as_ref().map_or(previous, |d| d.cumulative_visits());
        for (side, p) in [("candidate", &candidate), ("baseline", &baseline)] {
            let out = calculate_validation_weighted_reliability(
                p,
                d.as_ref(),
                visits,
                candidate.retained_bytes() + baseline.retained_bytes(),
                &|| Ok::<_, DomainError>(()),
            )
            .unwrap();
            visits = out.reference_visits();
            let expected = &vector["sides"][side]["reliability"];
            assert_eq!(out.ece.as_deref(), expected["ece"]["q12"].as_str());
            assert_eq!(
                out.eligible_samples,
                vector["weighted_rows"].as_u64().unwrap()
            );
            assert_eq!(
                out.positive_samples + out.negative_samples,
                out.eligible_samples
            );
            for (bin, expected) in out.bins.iter().zip(expected["bins"].as_array().unwrap()) {
                assert_eq!(bin.eligible_samples, expected["n"].as_u64().unwrap());
                assert_eq!(bin.positive, expected["positive"].as_u64().unwrap());
                assert_eq!(
                    bin.eligible_probability_sum,
                    expected["p_sum"]["q12"].as_str().unwrap()
                );
            }
        }
    }
    assert_eq!(
        (candidate.content_hash(), baseline.content_hash()),
        (roots.0.as_str(), roots.1.as_str())
    );
}

#[test]
fn every_original_reference_keeps_eligible_bins_boundaries_means_and_final_rounding() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_reliability_reference.json"
    ))
    .unwrap();
    let rules = ValidationRules::baseline();
    for case in fixture["cases"].as_array().unwrap() {
        let event = case["event_defined"].as_bool().unwrap();
        let mut old = ValidationReliabilityAccumulator::new(event, &rules).unwrap();
        let mut input = Vec::new();
        for (ordinal, row) in case["rows"].as_array().unwrap().iter().enumerate() {
            old.observe(
                ordinal,
                row["probability"].as_str(),
                row["positive"].as_bool(),
                row["event_eligible"].as_bool().unwrap(),
                &|| Ok::<_, DomainError>(()),
            )
            .unwrap();
            if row["event_eligible"] == true
                && let Some(probability) = row["probability"].as_str()
            {
                input.push(ValidationWeightedReliabilityRow {
                    ordinal,
                    group_index: 0,
                    probability,
                    positive: row["positive"].as_bool().unwrap(),
                });
            }
        }
        let f = frame(&if input.is_empty() {
            vec![]
        } else {
            vec![input.len()]
        });
        let out = point(&prepare(&f, event, &input));
        let original = old.finish().unwrap();
        assert_eq!(out.ece, original.ece, "{}", case["name"]);
        assert_eq!(out.absolute_deviation_sum, original.absolute_deviation_sum);
        assert_eq!(
            out.eligible_samples as usize,
            original.counts.eligible_samples
        );
        for (a, b) in out.bins.iter().zip(&original.bins) {
            assert_eq!(
                (&a.lower, &a.upper, a.upper_inclusive),
                (&b.lower, &b.upper, b.upper_inclusive)
            );
            assert_eq!(
                (a.eligible_samples as usize, a.positive as usize),
                (b.eligible_samples, b.positive)
            );
            assert_eq!(
                (
                    &a.eligible_probability_sum,
                    &a.mean_probability,
                    &a.event_rate
                ),
                (
                    &b.eligible_probability_sum,
                    &b.mean_probability,
                    &b.event_rate
                )
            );
        }
    }
}

#[test]
fn bins_merge_before_absolute_deviation_and_zero_weight_groups_remain_whole() {
    let f = frame(&[1, 1]);
    let p = prepare(&f, true, &rows(&[("0.5", true, 0), ("0.50", false, 1)]));
    let original = point(&p);
    assert_eq!(original.ece.as_deref(), Some("0")); // each group's ECE is0.5: averaging is wrong.
    assert_eq!(original.absolute_deviation_sum, "0");
    for (weights, positive) in [([2, 0], 2), ([0, 2], 0)] {
        let d = draw_with(&f, p.reference_visits(), &weights);
        let out = calculate_validation_weighted_reliability(
            &p,
            Some(&d),
            d.cumulative_visits(),
            0,
            &|| Ok::<_, DomainError>(()),
        )
        .unwrap();
        assert_eq!(out.ece.as_deref(), Some("0.5"));
        assert_eq!(out.bins[5].eligible_samples, 2);
        assert_eq!(out.positive_samples, positive);
        assert_eq!(out.original_samples, 2);
        assert_eq!(out.bins[5].eligible_probability_sum, "1");
    }
    let aliases = prepare(
        &f,
        true,
        &rows(&[
            ("0.5000000000000000000000000000", true, 0),
            ("0.5", false, 1),
        ]),
    );
    assert_eq!(p.content_hash(), aliases.content_hash());
}

#[test]
fn empty_undefined_and_perfect_single_class_are_distinct_without_fake_probabilities() {
    let f = frame(&[]);
    for (event, status) in [
        (true, ValidationReliabilityStatus::NoSamples),
        (false, ValidationReliabilityStatus::NotApplicable),
    ] {
        let p = prepare(&f, event, &[]);
        let d = draw_bootstrap_replicate(&f, 0, 0, p.reference_visits(), 0, &|| {
            Ok::<_, DomainError>(())
        })
        .unwrap();
        let out = calculate_validation_weighted_reliability(
            &p,
            Some(&d),
            d.cumulative_visits(),
            0,
            &|| Ok::<_, DomainError>(()),
        )
        .unwrap();
        assert_eq!(out.status, status);
        assert!(out.ece.is_none());
        assert_eq!(out.eligible_samples, 0);
        assert!(
            out.bins
                .iter()
                .all(|b| b.mean_probability.is_none() && b.event_rate.is_none())
        );
    }
    for (probability, positive, index) in [("0", false, 0), ("1", true, 9)] {
        let f = frame(&[1]);
        let p = prepare(&f, true, &rows(&[(probability, positive, 0)]));
        let original = point(&p);
        let d = draw_bootstrap_replicate(&f, 0, 1023, p.reference_visits(), 0, &|| {
            Ok::<_, DomainError>(())
        })
        .unwrap();
        let out = calculate_validation_weighted_reliability(
            &p,
            Some(&d),
            d.cumulative_visits(),
            0,
            &|| Ok::<_, DomainError>(()),
        )
        .unwrap();
        assert_eq!(out.status, ValidationReliabilityStatus::Scored);
        assert_eq!(out.ece.as_deref(), Some("0"));
        assert_eq!(out.bins[index].eligible_samples, 1);
        assert_eq!(
            serde_json::to_value(&out.bins).unwrap(),
            serde_json::to_value(&original.bins).unwrap()
        );
    }
}

#[test]
fn wide_integer_units_exceed_u64_without_rounding_or_partial_overflow_mutation() {
    // Synthetic conservative numeric boundary, not an invented public bootstrap draw.
    let maximum = 262144u64.pow(2);
    let group = GroupBin {
        group_index: 0,
        bin: 3,
        count: 262144,
        positive: 65536,
        sum_units: 262144 * 333333333333,
    };
    let mut wide = WideBin::default();
    wide.add(&group, 262144, maximum).unwrap();
    assert_eq!(wide.count, 68719476736);
    assert_eq!(wide.positive, 17179869184);
    assert_eq!(wide.sum_units, 22906492245310426841088);
    assert!(wide.sum_units > u128::from(u64::MAX));
    assert_eq!(exact(wide.sum_units), "22906492245.310426841088");
    assert_eq!(
        ratio(wide.sum_units, u128::from(wide.count) * UNIT)
            .unwrap()
            .as_deref(),
        Some("0.333333333333")
    );
    let deviation = wide.sum_units.abs_diff(u128::from(wide.positive) * UNIT);
    assert_eq!(
        ratio(deviation, u128::from(wide.count) * UNIT)
            .unwrap()
            .as_deref(),
        Some("0.083333333333")
    );
    let before = (wide.count, wide.positive, wide.sum_units);
    assert!(wide.add(&group, 1, maximum).is_err());
    assert_eq!(before, (wide.count, wide.positive, wide.sum_units));
    let invalid = GroupBin {
        group_index: 0,
        bin: 0,
        count: 1,
        positive: 0,
        sum_units: u64::MAX,
    };
    let mut empty = WideBin::default();
    assert!(empty.add(&invalid, 1, maximum).is_err());
    assert_eq!((empty.count, empty.positive, empty.sum_units), (0, 0, 0));
}

#[test]
fn full_original_population_uses_sparse_bins_and_same_draw_keeps_all_counts() {
    let f = frame(&vec![4; 65536]);
    let input: Vec<_> = (0..262144)
        .map(|ordinal| ValidationWeightedReliabilityRow {
            ordinal,
            group_index: ordinal / 4,
            probability: ["0.05", "0.15", "0.25", "1"][ordinal % 4],
            positive: ordinal % 4 >= 2,
        })
        .collect();
    let p = prepare(&f, true, &input);
    assert_eq!(p.original_samples(), 262144);
    assert_eq!(p.occupied_group_bins(), 262144);
    assert!(p.retained_bytes() < 12 * 1024 * 1024);
    let original = point(&p);
    assert_eq!(original.ece.as_deref(), Some("0.2375"));
    let d = draw_bootstrap_replicate(
        &f,
        u64::MAX,
        31,
        p.reference_visits(),
        p.retained_bytes(),
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    let out = calculate_validation_weighted_reliability(
        &p,
        Some(&d),
        d.cumulative_visits(),
        f.retained_bytes(),
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    assert_eq!(out.eligible_samples, 262144);
    assert_eq!(out.positive_samples, 131072);
    assert_eq!(
        serde_json::to_value(&out.bins).unwrap(),
        serde_json::to_value(&original.bins).unwrap()
    );
    assert_eq!(out.ece, original.ece);
    let repeat = calculate_validation_weighted_reliability(
        &p,
        Some(&d),
        out.reference_visits(),
        out.retained_bytes(),
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    assert_eq!(out.content_hash(), repeat.content_hash());
}

#[test]
fn malformed_probabilities_incomplete_groups_wrong_identity_and_reset_visits_are_rejected() {
    let f = frame(&[1, 1]);
    for probability in ["-0.1", "1.000000000001", "0.1000000000001", "NaN", "1e-1"] {
        let values = [(probability, true, 0), ("1", false, 1)];
        let r = rows(&values);
        assert!(
            prepare_validation_weighted_reliability(
                &f,
                true,
                &r,
                f.reference_visits(),
                0,
                &|| Ok::<_, DomainError>(())
            )
            .is_err()
        );
    }
    let r = rows(&[("0.1", true, 0), ("1", false, 1)]);
    for mutation in 0..7 {
        let mut changed = rows(&[("0.1", true, 0), ("1", false, 1)]);
        match mutation {
            0 => {
                changed[1].ordinal = 0;
            }
            1 => {
                changed[0].ordinal = 2;
            }
            2 => {
                changed[1].ordinal = 262144;
            }
            3 => {
                changed[1].group_index = 0;
            }
            4 => {
                changed[1].group_index = 2;
            }
            5 => {
                changed.pop();
            }
            _ => {}
        }
        assert!(
            prepare_validation_weighted_reliability(
                &f,
                mutation != 6,
                &changed,
                f.reference_visits(),
                0,
                &|| Ok::<_, DomainError>(())
            )
            .is_err()
        );
    }
    let p = prepare(&f, true, &r);
    let other = frame(&[1, 2]);
    let wrong = draw_bootstrap_replicate(&other, 0, 0, p.reference_visits() + 100, 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap();
    assert!(
        calculate_validation_weighted_reliability(
            &p,
            Some(&wrong),
            wrong.cumulative_visits(),
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    let d = draw_with(&f, p.reference_visits(), &[1, 1]);
    assert!(
        calculate_validation_weighted_reliability(&p, Some(&d), p.reference_visits(), 0, &|| Ok::<
            _,
            DomainError,
        >(
            ()
        ))
        .is_err()
    );
    assert!(
        prepare_validation_weighted_reliability(
            &f,
            true,
            &r,
            f.reference_visits() - 1,
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
}

#[test]
fn all_cancellation_points_and_shared_byte_visit_boundaries_preserve_original_inputs() {
    let f = frame(&[1, 2]);
    let input = rows(&[("0.5", true, 0), ("0.3", false, 1), ("1", true, 1)]);
    let frame_root = content_hash(&f).unwrap();
    let calls = AtomicUsize::new(0);
    let p =
        prepare_validation_weighted_reliability(&f, true, &input, f.reference_visits(), 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, DomainError>(())
        })
        .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        let error = prepare_validation_weighted_reliability(
            &f,
            true,
            &input,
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
    let frozen = content_hash(&p).unwrap();
    let d = draw_with(&f, p.reference_visits(), &[2, 0]);
    calls.store(0, Ordering::SeqCst);
    let out =
        calculate_validation_weighted_reliability(&p, Some(&d), d.cumulative_visits(), 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, DomainError>(())
        })
        .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            calculate_validation_weighted_reliability(
                &p,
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
    let rules = ValidationRules::baseline();
    let used = p.reference_visits() - f.reference_visits();
    let at_limit = prepare_validation_weighted_reliability(
        &f,
        true,
        &input,
        rules.maximum_visits - used,
        0,
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    assert_eq!(at_limit.reference_visits(), rules.maximum_visits);
    assert_eq!(at_limit.content_hash(), p.content_hash());
    assert!(
        prepare_validation_weighted_reliability(
            &f,
            true,
            &input,
            rules.maximum_visits - used + 1,
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    let used = out.reference_visits() - d.cumulative_visits();
    let at_limit = calculate_validation_weighted_reliability(
        &p,
        Some(&d),
        rules.maximum_visits - used,
        0,
        &|| Ok::<_, DomainError>(()),
    )
    .unwrap();
    assert_eq!(at_limit.content_hash(), out.content_hash());
    assert!(
        calculate_validation_weighted_reliability(
            &p,
            Some(&d),
            rules.maximum_visits - used + 1,
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    for reserved in [rules.maximum_frozen_bytes, usize::MAX] {
        assert!(
            prepare_validation_weighted_reliability(
                &f,
                true,
                &input,
                f.reference_visits(),
                reserved,
                &|| Ok::<_, DomainError>(())
            )
            .is_err()
        );
        assert!(
            calculate_validation_weighted_reliability(
                &p,
                Some(&d),
                d.cumulative_visits(),
                reserved,
                &|| Ok::<_, DomainError>(())
            )
            .is_err()
        );
    }
    assert_eq!(content_hash(&f).unwrap(), frame_root);
    assert_eq!(content_hash(&p).unwrap(), frozen);
}
