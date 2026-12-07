//! Synthetic mathematical families plus the real public paired-result projection.
use super::*;
use crate::domain::{
    validation_bootstrap::{ValidationBootstrapGroup, prepare_bootstrap_groups},
    validation_hypotheses::{ValidationHypothesisScope, ValidationPrimaryLoss, tests::fixture},
    validation_interval::{
        ValidationIntervalAccumulator, ValidationIntervalSelection, ValidationIntervalSpec,
    },
    validation_resampling_batch::{ValidationResamplingInput, prepare_validation_resampling_batch},
    validation_weighted_additive::{
        ValidationAdditiveKind, ValidationAdditiveRow, ValidationAdditiveSpec,
        ValidationAdditiveValue, prepare_validation_additive,
    },
};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};
fn ok() -> Result<()> {
    Ok(())
}
fn declared(count: usize) -> ValidationHypothesisPlan {
    let mut p = fixture(count);
    for h in &mut p.families[0].hypotheses {
        h.minimum_improvement = "0".into();
    }
    p
}
fn oracle() -> Value {
    serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_holm_reference.json"
    ))
    .unwrap()
}
fn unavailable() -> DomainError {
    DomainError::new(
        "unsupported_source",
        "synthetic_baseline",
        "original baseline is unsupported",
    )
}
/// Test-only scalar inputs isolate the Holm algorithm; no public constructor accepts p values.
fn synthetic_observations(
    p: &ValidationHypothesisPlan,
    raw: &[Option<usize>],
) -> Vec<ValidationHolmObservation> {
    let normalized = p.normalized(&ValidationRules::baseline()).unwrap();
    let hash = content_hash(&(VERSION, "declared_plan", &normalized)).unwrap();
    normalized
        .families
        .iter()
        .flat_map(|f| &f.hypotheses)
        .zip(raw)
        .map(|(h, raw)| {
            let mut observation = ValidationHolmObservation {
                version: VERSION,
                plan_hash: hash.clone(),
                hypothesis_id: h.hypothesis_id.clone(),
                evidence: if raw.is_some() {
                    ValidationHolmEvidenceSummary::Paired {
                        paired_test_hash: "a".repeat(64),
                        status: ValidationIntervalStatus::Computed,
                        support: ValidationIntervalSupport {
                            eligible_samples: 80,
                            groups: 20,
                            minimum_samples: 64,
                            minimum_groups: 20,
                            sample_minimum_met: true,
                            group_minimum_met: true,
                        },
                        counts: ValidationIntervalCounts {
                            finite: 1024,
                            ..Default::default()
                        },
                        first_error: None,
                    }
                } else {
                    ValidationHolmEvidenceSummary::Unavailable {
                        error: unavailable(),
                    }
                },
                raw_p: raw.map(|n| ValidationHolmRatio::new(n).unwrap()),
                content_hash: String::new(),
                retained: SCRATCH,
                reference_visits: 0,
            };
            observation.content_hash =
                content_hash(&(VERSION, "observation", &observation)).unwrap();
            observation
        })
        .collect()
}
fn actual_paired(groups: usize, minimum: &str) -> ValidationPairedTestResult {
    let group_rows: Vec<_> = (0..groups)
        .map(|i| ValidationBootstrapGroup {
            group_id: format!("{:064x}", i + 1),
            selected_rows: 80 / groups,
        })
        .collect();
    let f = prepare_bootstrap_groups(&"c".repeat(64), &group_rows, 0, 0, &ok).unwrap();
    let rows: Vec<_> = (0..80)
        .map(|ordinal| ValidationAdditiveRow {
            ordinal,
            group_index: ordinal / (80 / groups),
            candidate: ValidationAdditiveValue::Finite { value: "0" },
            baseline: Some(ValidationAdditiveValue::Finite { value: "1" }),
        })
        .collect();
    let p = prepare_validation_additive(
        &f,
        ValidationAdditiveSpec {
            kind: ValidationAdditiveKind::SquaredError,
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
    let mut a = ValidationIntervalAccumulator::new(
        &f,
        input,
        ValidationIntervalSpec {
            confidence_level: "0.95",
            seed: 42,
            selection: ValidationIntervalSelection::PairedImprovement,
        },
        p.reference_visits(),
        0,
        &ok,
    )
    .unwrap();
    for index in 0..32 {
        let b = prepare_validation_resampling_batch(
            &f,
            input,
            42,
            index,
            a.reference_visits(),
            a.retained_bytes(),
            &ok,
        )
        .unwrap();
        a.accept_batch(
            &b,
            b.reference_visits(),
            f.retained_bytes() + p.retained_bytes(),
            &ok,
        )
        .unwrap();
    }
    a.finish_paired_test(
        ValidationPrimaryLoss::MeanSquaredError,
        minimum,
        a.reference_visits(),
        f.retained_bytes() + p.retained_bytes(),
        &ok,
    )
    .unwrap()
}

#[test]
fn complete_families_match_independent_fraction_prefix_oracle_without_dropping_missing_p() {
    let reference = oracle();
    assert_eq!(reference["synthetic"], true);
    for c in reference["cases"].as_array().unwrap() {
        let raw: Vec<_> = c["raw"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_u64().map(|v| v as usize))
            .collect();
        let mut p = declared(raw.len());
        p.families[0].alpha = c["alpha"].as_str().unwrap().into();
        let obs = synthetic_observations(&p, &raw);
        let out = calculate_validation_holm(&p, &obs, 0, 0, &ok).unwrap();
        let f = &out.families()[0];
        assert_eq!(f.family_size, raw.len());
        assert_eq!(f.hypotheses.len(), raw.len());
        assert_eq!(f.computed, raw.iter().filter(|v| v.is_some()).count());
        assert_eq!(f.not_computable, raw.iter().filter(|v| v.is_none()).count());
        assert_eq!(
            f.resolution.status() == ValidationResolutionStatus::PermitsRejection,
            c["resolution"].as_bool().unwrap()
        );
        let mut rejected = 0;
        for (actual, expected) in f.hypotheses.iter().zip(c["expected"].as_array().unwrap()) {
            assert_eq!(
                actual.hypothesis.hypothesis_id,
                expected["id"].as_str().unwrap()
            );
            assert_eq!(
                actual.raw_p.as_ref().map(|v| v.numerator()),
                expected["raw"].as_u64().map(|v| v as usize)
            );
            assert_eq!(
                actual.work_p.numerator(),
                expected["work"].as_u64().unwrap() as usize
            );
            assert_eq!(
                actual.adjusted_p.numerator(),
                expected["adjusted"].as_u64().unwrap() as usize
            );
            assert_eq!(actual.adjusted_p.denominator(), 1025);
            assert_eq!(actual.work_p.denominator(), 1025);
            assert_eq!(
                actual.adjusted_p.display(),
                expected["display"].as_str().unwrap()
            );
            assert_eq!(actual.rank, expected["rank"].as_u64().unwrap() as usize);
            assert_eq!(
                actual.multiplier,
                expected["multiplier"].as_u64().unwrap() as usize
            );
            assert_eq!(actual.reject_null, expected["reject"].as_bool().unwrap());
            rejected += usize::from(actual.reject_null);
            assert_eq!(
                serde_json::to_value(actual.conclusion).unwrap(),
                expected["conclusion"]
            );
            if actual.raw_p.is_none() {
                assert_eq!(actual.work_p.numerator(), 1025);
                assert_eq!(actual.conclusion, ValidationHolmConclusion::NotComputable);
            }
        }
        assert_eq!(f.rejected, rejected);
        assert!(
            f.hypotheses
                .windows(2)
                .all(|w| w[0].adjusted_p.numerator() <= w[1].adjusted_p.numerator())
        );
        assert_eq!(serde_json::to_value(&out).unwrap()["approximate"], true);
    }
}

#[test]
fn exact_alpha_and_resolution_boundaries_do_not_use_equal_display_values() {
    for (size, alpha, expected) in [
        (1, "0.000975609756", false),
        (64, "0.062439024390", false),
        (41, "0.04", true),
        (64, "0.05", false),
    ] {
        let mut p = declared(size);
        p.families[0].alpha = alpha.into();
        let obs = synthetic_observations(&p, &vec![Some(1); size]);
        let out = calculate_validation_holm(&p, &obs, 0, 0, &ok).unwrap();
        let f = &out.families()[0];
        assert_eq!(f.rejected, if expected { size } else { 0 });
        for row in &f.hypotheses {
            assert_eq!(row.adjusted_p.numerator(), size);
            assert_eq!(row.reject_null, expected);
        }
        if size == 1 || alpha == "0.062439024390" {
            assert_eq!(
                f.hypotheses[0].adjusted_p.display(),
                number(alpha).unwrap().normalize().to_string()
            );
        }
        if !expected {
            assert!(f.hypotheses.iter().all(
                |h| h.conclusion == ValidationHolmConclusion::InsufficientMonteCarloResolution
            ));
        }
    }
}

#[test]
fn family_alpha_membership_and_stable_ties_are_canonical_but_never_pooled() {
    let mut p = declared(4);
    let second = p.families[0].hypotheses.split_off(2);
    p.families[0].alpha = "0.000975609756".into();
    p.families.push(
        crate::domain::validation_hypotheses::ValidationHypothesisFamily {
            family_id: "secondary".into(),
            alpha: "0.05".into(),
            hypotheses: second,
        },
    );
    let mut obs = synthetic_observations(&p, &[Some(1), Some(1), Some(1), Some(1)]);
    let out = calculate_validation_holm(&p, &obs, 0, 0, &ok).unwrap();
    assert_eq!(out.families()[0].rejected, 0);
    assert_eq!(out.families()[1].rejected, 2);
    assert!(
        out.families()
            .iter()
            .all(|f| f.family_size == 2
                && f.hypotheses.iter().all(|h| h.adjusted_p.numerator() == 2))
    );
    p.families.reverse();
    for f in &mut p.families {
        f.hypotheses.reverse();
        f.alpha.push('0');
        for h in &mut f.hypotheses {
            h.minimum_improvement = "-0.000".into();
        }
    }
    p.confidence_level = "0.950000".into();
    obs.reverse();
    let repeated =
        calculate_validation_holm(&p, &obs, out.reference_visits(), out.retained_bytes(), &ok)
            .unwrap();
    assert_eq!(
        serde_json::to_value(out).unwrap(),
        serde_json::to_value(repeated).unwrap()
    );
}

#[test]
fn public_projection_preserves_actual_paired_support_and_explicit_unavailability() {
    let supported = actual_paired(20, "0");
    let few = actual_paired(1, "0");
    let p = declared(3);
    let mut error = unavailable();
    let mut visits = supported.reference_visits().max(few.reference_visits());
    let mut obs = Vec::new();
    for (id, evidence) in [
        ("hypothesis-00", ValidationHolmEvidence::Paired(&supported)),
        ("hypothesis-01", ValidationHolmEvidence::Paired(&few)),
        ("hypothesis-02", ValidationHolmEvidence::Unavailable(&error)),
    ] {
        let o = prepare_validation_holm_observation(
            &p,
            id,
            evidence,
            visits,
            supported.retained_bytes()
                + few.retained_bytes()
                + obs
                    .iter()
                    .map(ValidationHolmObservation::retained_bytes)
                    .sum::<usize>(),
            &ok,
        )
        .unwrap();
        visits = o.reference_visits();
        obs.push(o);
    }
    let error_before = error.clone();
    error.reason = "changed after original projection".into();
    let out = calculate_validation_holm(&p, &obs, visits, 0, &ok).unwrap();
    let f = &out.families()[0];
    assert_eq!(
        (f.family_size, f.computed, f.not_computable, f.rejected),
        (3, 1, 2, 1)
    );
    let first = &f.hypotheses[0];
    assert_eq!(first.raw_p.as_ref().unwrap().numerator(), 1);
    assert_eq!(first.adjusted_p.numerator(), 3);
    assert_eq!(first.observation_hash, obs[0].content_hash());
    match &first.evidence {
        ValidationHolmEvidenceSummary::Paired {
            paired_test_hash,
            status,
            support,
            counts,
            ..
        } => {
            assert_eq!(paired_test_hash, supported.content_hash());
            assert_eq!(*status, ValidationIntervalStatus::Computed);
            assert_eq!(
                (support.eligible_samples, support.groups, counts.finite),
                (80, 20, 1024)
            );
        }
        _ => panic!("original paired proof missing"),
    };
    match &f.hypotheses[1].evidence {
        ValidationHolmEvidenceSummary::Paired {
            status, support, ..
        } => {
            assert_eq!(*status, ValidationIntervalStatus::InsufficientData);
            assert_eq!(support.groups, 1);
        }
        _ => panic!("few groups disappeared"),
    };
    match &f.hypotheses[2].evidence {
        ValidationHolmEvidenceSummary::Unavailable { error } => assert_eq!(error, &error_before),
        _ => panic!("original reason disappeared"),
    };
    for row in &f.hypotheses[1..] {
        assert!(row.raw_p.is_none());
        assert_eq!(
            (row.work_p.numerator(), row.work_p.denominator()),
            (1025, 1025)
        );
        assert!(!row.reject_null);
    }
    assert!(obs[0].retained_bytes() < supported.retained_bytes()); // no duplicate1024-row body
}

#[test]
fn projection_rejects_wrong_original_loss_threshold_confidence_and_missing_reason() {
    let paired = actual_paired(20, "0");
    let p = declared(1);
    for field in 0..3 {
        let mut wrong = p.clone();
        match field {
            0 => wrong.families[0].hypotheses[0].loss = ValidationPrimaryLoss::Brier,
            1 => {
                wrong.families[0].hypotheses[0].minimum_improvement =
                    "0.0000000000000000000000000001".into()
            }
            _ => wrong.confidence_level = "0.9".into(),
        };
        assert_eq!(
            prepare_validation_holm_observation(
                &wrong,
                "hypothesis-00",
                ValidationHolmEvidence::Paired(&paired),
                paired.reference_visits(),
                0,
                &ok
            )
            .unwrap_err()
            .field,
            "validation_holm_paired_contract"
        );
    }
    assert_eq!(
        prepare_validation_holm_observation(
            &p,
            "unknown",
            ValidationHolmEvidence::Paired(&paired),
            paired.reference_visits(),
            0,
            &ok
        )
        .unwrap_err()
        .field,
        "validation_holm_hypothesis"
    );
    for error in [
        DomainError::new("", "field", "reason"),
        DomainError::new("code", " ", "reason"),
        DomainError::new("code", "field", ""),
    ] {
        assert_eq!(
            prepare_validation_holm_observation(
                &p,
                "hypothesis-00",
                ValidationHolmEvidence::Unavailable(&error),
                0,
                0,
                &ok
            )
            .unwrap_err()
            .field,
            "validation_holm_unavailable"
        );
    }
    assert_eq!(
        prepare_validation_holm_observation(
            &p,
            "hypothesis-00",
            ValidationHolmEvidence::Paired(&paired),
            paired.reference_visits() - 1,
            0,
            &ok
        )
        .unwrap_err()
        .field,
        "validation_holm_visit_prefix"
    );
}

#[test]
fn absent_extra_duplicate_and_changed_plan_members_cannot_shrink_or_replace_the_family() {
    let p = declared(3);
    let mut obs = synthetic_observations(&p, &[Some(1), None, Some(2)]);
    assert_eq!(
        calculate_validation_holm(&p, &obs[..2], 0, 0, &ok)
            .unwrap_err()
            .field,
        "validation_holm_complete_family"
    );
    obs[2].hypothesis_id = obs[1].hypothesis_id.clone();
    assert_eq!(
        calculate_validation_holm(&p, &obs, 0, 0, &ok)
            .unwrap_err()
            .field,
        "validation_holm_observation_identity"
    );
    obs[2].hypothesis_id = "other-id".into();
    assert_eq!(
        calculate_validation_holm(&p, &obs, 0, 0, &ok)
            .unwrap_err()
            .field,
        "validation_holm_complete_family"
    );
    let obs = synthetic_observations(&p, &[Some(1), None, Some(2)]);
    for field in 0..4 {
        let mut changed = p.clone();
        match field {
            0 => changed.families[0].alpha = "0.06".into(),
            1 => {
                changed.families[0].hypotheses[0].scope = ValidationHypothesisScope::ScenarioTest {
                    scenario_id: "other-scope".into(),
                }
            }
            2 => changed.families[0].hypotheses.swap(0, 1),
            _ => changed.families[0].hypotheses[0].minimum_improvement = "0.1".into(),
        };
        let result = calculate_validation_holm(&changed, &obs, 0, 0, &ok);
        if field == 2 {
            assert!(result.is_ok());
        } else {
            assert_eq!(
                result.unwrap_err().field,
                "validation_holm_observation_identity"
            );
        }
    }
    let too_many = declared(65);
    let error = unavailable();
    assert_eq!(
        prepare_validation_holm_observation(
            &too_many,
            "hypothesis-00",
            ValidationHolmEvidence::Unavailable(&error),
            0,
            0,
            &ok
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    assert!(calculate_validation_holm(&declared(0), &[], 0, 0, &ok).is_err());
}

#[test]
fn cancellation_of_projection_and_whole_family_keeps_original_input_and_repeats_identically() {
    let p = declared(3);
    let error = unavailable();
    let p_before = serde_json::to_value(&p).unwrap();
    let calls = AtomicUsize::new(0);
    let observation = prepare_validation_holm_observation(
        &p,
        "hypothesis-00",
        ValidationHolmEvidence::Unavailable(&error),
        0,
        0,
        &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            ok()
        },
    )
    .unwrap();
    for failure in 0..calls.load(Ordering::SeqCst) {
        let seen = AtomicUsize::new(0);
        let result = prepare_validation_holm_observation(
            &p,
            "hypothesis-00",
            ValidationHolmEvidence::Unavailable(&error),
            0,
            0,
            &|| {
                if seen.fetch_add(1, Ordering::SeqCst) == failure {
                    Err(DomainError::new("cancelled", "check", "synthetic"))
                } else {
                    ok()
                }
            },
        );
        assert_eq!(result.unwrap_err().code, "cancelled");
        assert_eq!(serde_json::to_value(&p).unwrap(), p_before);
    }
    let obs = synthetic_observations(&p, &[Some(1), None, Some(1025)]);
    let obs_before = serde_json::to_value(&obs).unwrap();
    let calls = AtomicUsize::new(0);
    let out = calculate_validation_holm(&p, &obs, 0, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        ok()
    })
    .unwrap();
    for failure in 0..calls.load(Ordering::SeqCst) {
        let seen = AtomicUsize::new(0);
        let result = calculate_validation_holm(&p, &obs, 0, 0, &|| {
            if seen.fetch_add(1, Ordering::SeqCst) == failure {
                Err(DomainError::new("cancelled", "check", "synthetic"))
            } else {
                ok()
            }
        });
        assert_eq!(result.unwrap_err().code, "cancelled");
        assert_eq!(serde_json::to_value(&obs).unwrap(), obs_before);
    }
    let repeat = calculate_validation_holm(
        &p,
        &obs,
        out.reference_visits(),
        observation.retained_bytes() + out.retained_bytes(),
        &ok,
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&out).unwrap(),
        serde_json::to_value(repeat).unwrap()
    );
}

#[test]
fn shared_budget_counts_original_large_reasons_and_cumulative_work_without_resetting() {
    let p = declared(1);
    let error = DomainError::new("source_failure", "original", &"x".repeat(256 * 1024));
    let o = prepare_validation_holm_observation(
        &p,
        "hypothesis-00",
        ValidationHolmEvidence::Unavailable(&error),
        0,
        0,
        &ok,
    )
    .unwrap();
    let maximum = ValidationRules::baseline().maximum_visits;
    let exact = prepare_validation_holm_observation(
        &p,
        "hypothesis-00",
        ValidationHolmEvidence::Unavailable(&error),
        maximum - o.reference_visits(),
        0,
        &ok,
    )
    .unwrap();
    assert_eq!(exact.reference_visits(), maximum);
    assert_eq!(exact.content_hash(), o.content_hash());
    assert_eq!(
        prepare_validation_holm_observation(
            &p,
            "hypothesis-00",
            ValidationHolmEvidence::Unavailable(&error),
            maximum - o.reference_visits() + 1,
            0,
            &ok
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    assert_eq!(
        prepare_validation_holm_observation(
            &p,
            "hypothesis-00",
            ValidationHolmEvidence::Unavailable(&error),
            0,
            usize::MAX,
            &ok
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    let previous = o.reference_visits();
    let obs = [o];
    let before = serde_json::to_value(&obs).unwrap();
    let out = calculate_validation_holm(&p, &obs, previous, 0, &ok).unwrap();
    let cost = out.reference_visits() - previous;
    let exact = calculate_validation_holm(&p, &obs, maximum - cost, 0, &ok).unwrap();
    assert_eq!(exact.reference_visits(), maximum);
    assert_eq!(exact.content_hash(), out.content_hash());
    assert_eq!(
        calculate_validation_holm(&p, &obs, maximum - cost + 1, 0, &ok)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert_eq!(
        calculate_validation_holm(&p, &obs, previous - 1, 0, &ok)
            .unwrap_err()
            .code,
        "context_conflict"
    );
    for projection in [false, true] {
        let mut low = 0;
        let mut high = ValidationRules::baseline().maximum_frozen_bytes;
        while low < high {
            let mid = low + (high - low).div_ceil(2);
            let result = if projection {
                prepare_validation_holm_observation(
                    &p,
                    "hypothesis-00",
                    ValidationHolmEvidence::Unavailable(&error),
                    0,
                    mid,
                    &ok,
                )
                .map(|_| ())
            } else {
                calculate_validation_holm(&p, &obs, previous, mid, &ok).map(|_| ())
            };
            match result {
                Ok(()) => low = mid,
                Err(e) => {
                    assert_eq!(e.code, "capacity_exceeded");
                    high = mid - 1;
                }
            }
        }
        assert!(low > 0);
        let at = if projection {
            prepare_validation_holm_observation(
                &p,
                "hypothesis-00",
                ValidationHolmEvidence::Unavailable(&error),
                0,
                low,
                &ok,
            )
            .map(|_| ())
        } else {
            calculate_validation_holm(&p, &obs, previous, low, &ok).map(|_| ())
        };
        assert!(at.is_ok());
        let over = if projection {
            prepare_validation_holm_observation(
                &p,
                "hypothesis-00",
                ValidationHolmEvidence::Unavailable(&error),
                0,
                low + 1,
                &ok,
            )
            .map(|_| ())
        } else {
            calculate_validation_holm(&p, &obs, previous, low + 1, &ok).map(|_| ())
        };
        assert_eq!(over.unwrap_err().code, "capacity_exceeded");
    }
    assert_eq!(serde_json::to_value(obs).unwrap(), before);
}
