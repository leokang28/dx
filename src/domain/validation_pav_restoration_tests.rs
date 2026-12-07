use super::*;
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
    validation_mapping::ValidationPavMap,
};
use std::cell::Cell;

fn policy(event: Option<ResearchComparison>) -> ComparisonTriggerPolicy {
    let threshold = ComparisonThreshold {
        comparison: ResearchComparison::Ge,
        threshold: "0.5".into(),
    };
    ComparisonTriggerPolicy::new(
        &ResearchTarget {
            horizon: 3,
            metric: ResearchMetric::Outcome {
                target: OutcomeTarget::AnalysisPriceReturn,
            },
            response: ResearchResponse::Continuous {},
        },
        &threshold,
        event
            .map(|comparison| ComparisonThreshold {
                comparison,
                threshold: "0.5".into(),
            })
            .as_ref(),
        &ComparisonRules::baseline(),
    )
    .unwrap()
}
fn fit(groups: &[(usize, usize)], p: &ComparisonTriggerPolicy) -> ValidationPavFit {
    let values: Vec<_> = groups
        .iter()
        .enumerate()
        .flat_map(|(i, (positive, n))| (0..*n).map(move |j| (i.to_string(), j < *positive)))
        .enumerate()
        .map(|(ordinal, (score, positive))| (format!("{ordinal:064x}"), score, positive))
        .collect();
    let rows: Vec<_> = values
        .iter()
        .enumerate()
        .map(
            |(ordinal, (sample, score, positive))| ValidationPavObservation {
                ordinal,
                sample_id: sample,
                score,
                positive: *positive,
            },
        )
        .collect();
    fit_validation_pav(p, &rows, &ValidationRules::baseline(), 0, &|| {
        Ok::<(), DomainError>(())
    })
    .unwrap()
}
fn restore(body: &Value, p: &ComparisonTriggerPolicy) -> Result<ValidationPavFit> {
    restore_validation_pav(body, p, &ValidationRules::baseline(), 0, &|| Ok(()))
}

#[test]
fn stored_exact_blocks_match_the_existing_independent_exhaustive_reference() {
    #[derive(Deserialize)]
    struct Case {
        groups: Vec<(usize, usize)>,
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
    let p = policy(Some(ResearchComparison::Ge));
    for case in reference.cases {
        let original = fit(&case.groups, &p);
        let body = serde_json::to_value(&original).unwrap();
        let restored = restore(&body, &p).unwrap();
        assert_eq!(serde_json::to_value(&restored).unwrap(), body);
        assert_eq!(
            restored
                .blocks()
                .iter()
                .map(|b| [b.first_group, b.through_group, b.positive, b.samples])
                .collect::<Vec<_>>(),
            case.blocks
        );
    }
}

#[test]
fn original_status_direction_and_mapping_remain_exact_after_restoration() {
    for (groups, event, status) in [
        (vec![], None, ValidationPavStatus::NotApplicable),
        (
            vec![],
            Some(ResearchComparison::Ge),
            ValidationPavStatus::NoEligibleSamples,
        ),
        (
            vec![(2, 2)],
            Some(ResearchComparison::Ge),
            ValidationPavStatus::PositiveOnly,
        ),
        (
            vec![(0, 2)],
            Some(ResearchComparison::Ge),
            ValidationPavStatus::NegativeOnly,
        ),
        (
            vec![(2, 3), (0, 1), (1, 1)],
            Some(ResearchComparison::Ge),
            ValidationPavStatus::Fitted,
        ),
        (
            vec![(2, 3), (0, 1), (1, 1)],
            Some(ResearchComparison::Le),
            ValidationPavStatus::Fitted,
        ),
    ] {
        let p = policy(event);
        let original = fit(&groups, &p);
        let body = serde_json::to_value(&original).unwrap();
        let restored = restore(&body, &p).unwrap();
        assert_eq!(restored.status(), status);
        let rules = ValidationRules::baseline();
        let a = ValidationPavMap::new(&original, &rules, 0, &|| Ok::<(), DomainError>(())).unwrap();
        let b = ValidationPavMap::new(&restored, &rules, 0, &|| Ok::<(), DomainError>(())).unwrap();
        for score in ["-1", "0", "0.0000000000000000000000000001", "1", "2", "3"] {
            assert_eq!(
                a.map(score, 0, &|| Ok::<(), DomainError>(())).unwrap(),
                b.map(score, 0, &|| Ok::<(), DomainError>(())).unwrap()
            );
        }
        assert_eq!(serde_json::to_value(restored).unwrap(), body);
    }
}

#[test]
fn malformed_or_same_root_changed_numeric_facts_are_rejected() {
    let p = policy(Some(ResearchComparison::Ge));
    let body = serde_json::to_value(fit(&[(1, 2), (1, 2)], &p)).unwrap();
    for fault in 0..13 {
        let mut b = body.clone();
        match fault {
            0 => b["version"] = "m4-validation-pav-numeric-v9".into(),
            1 => b["calibration_policy"] = "other".into(),
            2 => b["original_policy"]["content_hash"] = "0".repeat(64).into(),
            3 => b["direction"] = "lower_positive".into(),
            4 => b["status"] = "positive_only".into(),
            5 => b["negative_samples"] = 0.into(),
            6 => b["groups"][0]["samples"] = 0.into(),
            7 => b["groups"][0]["oriented_score"] = "1".into(),
            8 => b["groups"][0]["original_score"] = "0.0".into(),
            9 => b["groups"][0]["hidden"] = true.into(),
            10 => b["blocks"][0]["through_group"] = 0.into(),
            11 => b["input_hash"] = "e".repeat(64).into(),
            _ => b["content_hash"] = "f".repeat(64).into(),
        }
        assert!(restore(&b, &p).is_err(), "fault {fault}");
    }
    assert_eq!(
        serde_json::to_value(restore(&body, &p).unwrap()).unwrap(),
        body
    );
}

#[test]
fn exact_prefix_certificate_rejects_equal_ratio_merge_and_nonoptimal_pooling() {
    let p = policy(Some(ResearchComparison::Ge));
    for (groups, positive, samples) in [(vec![(1, 2), (1, 2)], 2, 4), (vec![(0, 1), (1, 1)], 1, 2)]
    {
        let mut body = serde_json::to_value(fit(&groups, &p)).unwrap();
        body["blocks"] = serde_json::json!([{"first_group":0,"through_group":2,"samples":samples,"positive":positive}]);
        // The structural certificate must reject before relying on a stale root.
        assert_eq!(
            restore(&body, &p).unwrap_err().field,
            "validation_pav_saved_block_prefix"
        );
    }
    let mut body = serde_json::to_value(fit(&[(2, 3), (0, 1)], &p)).unwrap();
    body["blocks"] = serde_json::json!([{"first_group":0,"through_group":1,"samples":3,"positive":2},{"first_group":1,"through_group":2,"samples":1,"positive":0}]);
    assert_eq!(
        restore(&body, &p).unwrap_err().field,
        "validation_pav_saved_block"
    );
}

#[test]
fn workspace_and_final_cancellation_return_no_partial_restored_fit() {
    let p = policy(Some(ResearchComparison::Ge));
    let body = serde_json::to_value(fit(&[(2, 3), (0, 1)], &p)).unwrap();
    let rules = ValidationRules::baseline();
    assert_eq!(
        restore_validation_pav(&body, &p, &rules, usize::MAX, &|| Ok::<(), DomainError>(()))
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    let count = Cell::new(0usize);
    let count_check = || {
        count.set(count.get() + 1);
        Ok::<(), DomainError>(())
    };
    restore_validation_pav(&body, &p, &rules, 0, &count_check).unwrap();
    let final_call = count.get();
    count.set(0);
    let cancel = || {
        count.set(count.get() + 1);
        if count.get() == final_call {
            Err(DomainError::new("cancelled", "synthetic", "last check"))
        } else {
            Ok(())
        }
    };
    assert_eq!(
        restore_validation_pav(&body, &p, &rules, 0, &cancel)
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert_eq!(
        serde_json::to_value(restore(&body, &p).unwrap()).unwrap(),
        body
    );
}

#[test]
fn large_restored_vectors_cannot_exceed_the_admitted_output_workspace() {
    // Pinned serde initially caps Vec allocation at 1 MiB, then grows. This size crosses
    // that boundary while the original numeric experiment remains within 65536 samples.
    let count = 1024 * 1024 / std::mem::size_of::<ValidationPavGroup>() + 1;
    let p = policy(Some(ResearchComparison::Ge));
    let original = fit(&vec![(1, 2); count], &p);
    let body = serde_json::to_value(&original).unwrap();
    let rules = ValidationRules::baseline();
    let bytes = encoded_size(&body, rules.maximum_frozen_bytes).unwrap();
    let admitted = 2 * bytes + SCRATCH_BYTES + count * GROUP_BYTES + count * BLOCK_BYTES;
    let reserved = rules.maximum_frozen_bytes - admitted;
    let restored =
        restore_validation_pav(&body, &p, &rules, reserved, &|| Ok::<(), DomainError>(())).unwrap();
    assert!(
        reserved + restored.retained_bytes() <= rules.maximum_frozen_bytes,
        "restored vectors exceed joint admitted workspace: reserved={reserved}, retained={}, maximum={}",
        restored.retained_bytes(),
        rules.maximum_frozen_bytes
    );
}
