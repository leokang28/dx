//! Scalar support proof only. Physical source/combined-group binding uses the existing PG consumers.
use super::*;
use crate::domain::{
    validation_calibration_support::{ValidationCalibrationSupportDimension, tests::fit},
    validation_pav::{ValidationPavObservation, fit_validation_pav},
    validation_release::ValidationSupportThresholds,
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn ok() -> Result<()> {
    Ok(())
}
fn support(fit: &ValidationPavFit) -> ValidationCalibrationSupport {
    assess_calibration_support(
        fit,
        fit.eligible_samples().min(20),
        &ValidationSupportThresholds {
            minimum_samples: 64,
            minimum_groups: 20,
            minimum_positive_samples: 16,
            minimum_negative_samples: 16,
        },
        &ValidationRules::baseline(),
    )
    .unwrap()
}

#[test]
fn captured_rule_owns_original_policy_fit_root_all_counts_status_and_shortfalls() {
    for (samples, positive, event) in [
        (80, 40, true),
        (0, 0, true),
        (3, 3, true),
        (3, 0, true),
        (3, 1, true),
        (0, 0, false),
    ] {
        let (proof, expected, policy, root) = {
            let fit = fit(samples, positive, event);
            let expected = support(&fit);
            let proof = ValidationCalibrationRule::capture(&fit, &expected, 10, 0, &ok).unwrap();
            (
                proof,
                expected,
                fit.original_policy().clone(),
                fit.content_hash().to_owned(),
            )
        }; // Full fit has been released before any consumer below.
        assert_eq!(proof.assessment(), &expected);
        assert_eq!(proof.original_policy(), &policy);
        assert_eq!(proof.numeric_fit_hash(), root);
        assert_eq!(proof.reference_visits(), 13);
        assert_eq!(
            proof.assessment().positive_samples + proof.assessment().negative_samples,
            samples
        );
    }
}

#[test]
fn forged_scalar_support_or_hidden_shortfall_cannot_be_captured() {
    let original = fit(3, 1, true);
    let expected = support(&original);
    assert_eq!(expected.shortfalls.len(), 4);
    for index in 0..8 {
        let mut bad = expected.clone();
        match index {
            0 => bad.eligible_samples += 1,
            1 => bad.positive_samples += 1,
            2 => bad.negative_samples += 1,
            3 => bad.combined_groups -= 1,
            4 => bad.status = ValidationCalibrationSupportStatus::Supported,
            5 => {
                bad.shortfalls.pop();
            }
            6 => {
                bad.shortfalls[0].dimension = ValidationCalibrationSupportDimension::CombinedGroups
            }
            7 => bad.shortfalls[0].actual += 1,
            _ => unreachable!(),
        }
        let error = ValidationCalibrationRule::capture(&original, &bad, 0, 0, &ok).unwrap_err();
        assert_eq!(error.field, "validation_calibration_rule_original_support");
    }
    assert_eq!(support(&original), expected);
}

#[test]
fn capture_is_repeatable_and_every_cancel_and_joint_limit_returns_no_proof() {
    let fit = fit(80, 40, true);
    let expected = support(&fit);
    let before = content_hash(&(&fit, &expected)).unwrap();
    let calls = AtomicUsize::new(0);
    let proof = ValidationCalibrationRule::capture(&fit, &expected, 0, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<(), DomainError>(())
    })
    .unwrap();
    let again =
        ValidationCalibrationRule::capture(&fit, &expected, 20, proof.retained_bytes(), &ok)
            .unwrap();
    assert_eq!(
        serde_json::to_vec(&proof).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    for limit in 0..calls.load(Ordering::SeqCst) {
        let calls = AtomicUsize::new(0);
        let error = ValidationCalibrationRule::capture(&fit, &expected, 0, 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == limit {
                Err(DomainError::new("cancelled", "rule", "cancelled"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.code, "cancelled");
    }
    let max = ValidationRules::baseline().maximum_frozen_bytes;
    let (mut low, mut high) = (0, max);
    while low + 1 < high {
        let middle = low + (high - low) / 2;
        if ValidationCalibrationRule::capture(&fit, &expected, 0, middle, &ok).is_ok() {
            low = middle;
        } else {
            high = middle;
        }
    }
    assert_eq!(
        ValidationCalibrationRule::capture(&fit, &expected, 0, low, &ok)
            .unwrap()
            .content_hash(),
        proof.content_hash()
    );
    for reserved in [high, usize::MAX] {
        assert_eq!(
            ValidationCalibrationRule::capture(&fit, &expected, 0, reserved, &ok)
                .unwrap_err()
                .code,
            "capacity_exceeded"
        );
    }
    assert_eq!(
        ValidationCalibrationRule::capture(
            &fit,
            &expected,
            ValidationRules::baseline().maximum_visits - 2,
            0,
            &ok
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    assert_eq!(content_hash(&(&fit, &expected)).unwrap(), before);
}

#[test]
fn eight_large_original_fits_can_be_released_before_complete_rule_composition() {
    use crate::domain::validation_conclusions::{
        ValidationConclusionEvidence as Evidence, ValidationConclusionGate as Gate,
        ValidationConclusionGateKind as Kind, ValidationConclusionStatus as Status,
        ValidationEngineeringRule, assess_validation_conclusions,
    };
    let policy = fit(0, 0, true).original_policy().clone();
    let rules = ValidationRules::baseline();
    let mut compact = Vec::new();
    let mut compact_bytes = 0;
    let mut full_bytes = 0;
    let mut visits = 0;
    for component in 0..8 {
        let values = (0..16384)
            .map(|i| (format!("{:064x}", component * 16384 + i), i.to_string()))
            .collect::<Vec<_>>();
        let rows = values
            .iter()
            .enumerate()
            .map(|(i, (id, score))| ValidationPavObservation {
                ordinal: i,
                sample_id: id,
                score,
                positive: i >= 8192,
            })
            .collect::<Vec<_>>();
        let original = fit_validation_pav(&policy, &rows, &rules, compact_bytes, &ok).unwrap();
        assert_eq!(original.groups().len(), 16384);
        assert_eq!(original.blocks().len(), 16384);
        full_bytes += original.retained_bytes();
        let proof = ValidationCalibrationRule::capture(
            &original,
            &support(&original),
            visits,
            compact_bytes,
            &ok,
        )
        .unwrap();
        assert_eq!(proof.numeric_fit_hash(), original.content_hash());
        visits = proof.reference_visits();
        compact_bytes += proof.retained_bytes();
        compact.push(proof);
    }
    assert!(full_bytes > rules.maximum_frozen_bytes);
    assert!(compact_bytes < rules.maximum_frozen_bytes / 128);
    let mut hashes = std::collections::BTreeSet::new();
    for proof in &compact {
        assert!(hashes.insert(proof.numeric_fit_hash()));
        assert_eq!(proof.assessment().eligible_samples, 16384);
        assert_eq!(
            proof.assessment().status,
            ValidationCalibrationSupportStatus::Supported
        );
    }
    let ids = (0..8).map(|i| format!("component-{i}")).collect::<Vec<_>>();
    let gates = compact
        .iter()
        .zip(&ids)
        .map(|(original, scope_id)| Gate {
            kind: Kind::CalibrationSupport,
            scope_id,
            required: true,
            evidence: Evidence::CapturedCalibration { original },
        })
        .collect::<Vec<_>>();
    let mut conditions = crate::application::validation_release_binding::tests::fixture().0;
    conditions.event = ValidationEventDefinition::ContinuousEvent {
        threshold: policy.outcome_event().unwrap().clone(),
    };
    let result = assess_validation_conclusions(
        &conditions,
        ValidationEngineeringRule::Complete,
        &gates,
        visits,
        0,
        &ok,
    )
    .unwrap();
    assert_eq!(result.calibration().status, Status::ConditionsMet);
    assert_eq!(
        result.calibration().required_gate_indices,
        (0..8).collect::<Vec<_>>()
    );
    assert_eq!(result.incremental().status, Status::Blocked);
    assert_eq!(result.probability().status, Status::Blocked);
    assert!(result.physical_evidence_required());
}
