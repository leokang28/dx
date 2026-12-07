use super::*;
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
};
use std::cell::Cell;

fn policy(lower: bool) -> ComparisonTriggerPolicy {
    ComparisonTriggerPolicy::new(
        &ResearchTarget {
            horizon: 3,
            metric: ResearchMetric::Outcome {
                target: OutcomeTarget::AnalysisPriceReturn,
            },
            response: ResearchResponse::Continuous {},
        },
        &ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: "0".into(),
        },
        Some(&ComparisonThreshold {
            comparison: if lower {
                ResearchComparison::Le
            } else {
                ResearchComparison::Ge
            },
            threshold: "1".into(),
        }),
        &ComparisonRules::baseline(),
    )
    .unwrap()
}
fn values() -> Vec<(String, String, bool)> {
    [
        ("-1", true),
        ("-1", false),
        ("0", false),
        ("0.0000000000000000000000000001", true),
        ("2", false),
        ("3", true),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (s, p))| (format!("{i:064x}"), s.into(), p))
    .collect()
}
fn rows(v: &[(String, String, bool)]) -> Vec<ValidationPavObservation<'_>> {
    v.iter()
        .enumerate()
        .map(
            |(ordinal, (sample_id, score, positive))| ValidationPavObservation {
                ordinal,
                sample_id,
                score,
                positive: *positive,
            },
        )
        .collect()
}
#[test]
fn frozen_fit_matches_original_identities_precise_ties_and_both_directions_without_replacement() {
    for lower in [false, true] {
        let p = policy(lower);
        let values = values();
        let mut rows = rows(&values);
        let rules = ValidationRules::baseline();
        let original =
            fit_validation_pav(&p, &rows, &rules, 0, &|| Ok::<(), DomainError>(())).unwrap();
        let body = serde_json::to_value(&original).unwrap();
        let frozen =
            restore_validation_pav(&body, &p, &rules, 0, &|| Ok::<(), DomainError>(())).unwrap();
        let pointer = frozen.blocks().as_ptr();
        rows.reverse();
        rows.iter_mut().find(|r| r.ordinal == 2).unwrap().score = "0.0";
        verify_validation_pav_observations(&frozen, &p, &rows, &rules, 0, &|| {
            Ok::<(), DomainError>(())
        })
        .unwrap();
        assert_eq!(serde_json::to_value(&frozen).unwrap(), body);
        assert_eq!(frozen.blocks().as_ptr(), pointer);
    }
}
#[test]
fn same_groups_cannot_hide_changed_observation_identity_or_label() {
    let p = policy(false);
    let values = values();
    let rules = ValidationRules::baseline();
    let original =
        fit_validation_pav(&p, &rows(&values), &rules, 0, &|| Ok::<(), DomainError>(())).unwrap();
    let other_id = "f".repeat(64);
    for fault in 0..6 {
        let mut input = rows(&values);
        match fault {
            0 => input[0].ordinal = 50,
            1 => input[0].sample_id = &other_id,
            2 => {
                input[0].positive = false;
                input[1].positive = true;
            }
            3 => input[2].score = "-0.0000000000000000000000000001",
            4 => {
                input.pop();
            }
            _ => input[1].sample_id = input[0].sample_id,
        }
        assert!(
            verify_validation_pav_observations(&original, &p, &input, &rules, 0, &|| Ok::<
                (),
                DomainError,
            >(
                ()
            ))
            .is_err(),
            "fault{fault}"
        );
    }
    assert!(
        verify_validation_pav_observations(
            &original,
            &policy(true),
            &rows(&values),
            &rules,
            0,
            &|| Ok::<(), DomainError>(())
        )
        .is_err()
    );
}
#[test]
fn original_observation_check_keeps_shared_exact_capacity_and_last_cancellation() {
    let p = policy(false);
    let values = values();
    let input = rows(&values);
    let rules = ValidationRules::baseline();
    let frozen = fit_validation_pav(&p, &input, &rules, 0, &|| Ok::<(), DomainError>(())).unwrap();
    let (mut low, mut high) = (0, rules.maximum_frozen_bytes);
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        if verify_validation_pav_observations(&frozen, &p, &input, &rules, mid, &|| {
            Ok::<(), DomainError>(())
        })
        .is_ok()
        {
            low = mid;
        } else {
            high = mid;
        }
    }
    verify_validation_pav_observations(&frozen, &p, &input, &rules, low, &|| {
        Ok::<(), DomainError>(())
    })
    .unwrap();
    for n in [high, usize::MAX] {
        assert_eq!(
            verify_validation_pav_observations(&frozen, &p, &input, &rules, n, &|| Ok::<
                (),
                DomainError,
            >(
                ()
            ))
            .unwrap_err()
            .code,
            "capacity_exceeded"
        );
    }
    let calls = Cell::new(0);
    let check = || {
        calls.set(calls.get() + 1);
        Ok::<(), DomainError>(())
    };
    verify_validation_pav_observations(&frozen, &p, &input, &rules, 0, &check).unwrap();
    let last = calls.get();
    calls.set(0);
    let check = || {
        calls.set(calls.get() + 1);
        if calls.get() == last {
            Err(DomainError::new("cancelled", "synthetic", "last check"))
        } else {
            Ok(())
        }
    };
    assert_eq!(
        verify_validation_pav_observations(&frozen, &p, &input, &rules, 0, &check)
            .unwrap_err()
            .code,
        "cancelled"
    );
    verify_validation_pav_observations(&frozen, &p, &input, &rules, 0, &|| {
        Ok::<(), DomainError>(())
    })
    .unwrap();
}
