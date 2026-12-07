//! Translate existing rule results without replacing their full original failures or scope.
use super::super::validation_calibration_support::ValidationCalibrationSupportStatus;
use super::super::{
    state_numeric::number, validation_calibration_rule::validate_calibration_conditions,
    validation_release_quantities::ValidationQuantityCheck,
};
use super::*;

pub(super) fn retained(e: &ValidationConclusionEvidence<'_>) -> usize {
    match e {
        ValidationConclusionEvidence::Quantities { original } => original.retained_bytes(),
        ValidationConclusionEvidence::Calibration { fit, .. } => fit.retained_bytes(),
        ValidationConclusionEvidence::CapturedCalibration { original } => original.retained_bytes(),
        ValidationConclusionEvidence::Reliability { original } => original.retained_bytes(),
        ValidationConclusionEvidence::Inference { original } => original.retained_bytes(),
        _ => 0,
    }
}
pub(super) fn visits(e: &ValidationConclusionEvidence<'_>) -> usize {
    match e {
        ValidationConclusionEvidence::Quantities { original } => original.reference_visits(),
        ValidationConclusionEvidence::Reliability { original } => original.reference_visits(),
        ValidationConclusionEvidence::Inference { original } => original.reference_visits(),
        ValidationConclusionEvidence::FirstUse { original } => original.reference_visits,
        ValidationConclusionEvidence::CapturedCalibration { original } => {
            original.reference_visits()
        }
        _ => 0,
    }
}

pub(super) fn assess<E: From<DomainError>>(
    gate: &ValidationConclusionGate<'_>,
    conditions: &ValidationReleaseConditions,
    visits: &mut usize,
    held: usize,
    check: Check<'_, E>,
) -> std::result::Result<Vec<ValidationConclusionReason>, E> {
    use ValidationConclusionEvidence as Evidence;
    use ValidationConclusionGateKind as Kind;
    use ValidationConclusionReason as Reason;
    use ValidationContextCondition::Met;
    let rules = ValidationRules::baseline();
    let mut reasons = Vec::new();
    tick(visits, check)?;
    match &gate.evidence {
        Evidence::Context {
            state,
            original_hash,
            reasons: original,
        }
        | Evidence::Unavailable {
            state,
            original_hash,
            reasons: original,
        } => {
            let unavailable = matches!(&gate.evidence, Evidence::Unavailable { .. });
            if (!unavailable && !gate.kind.context())
                || (unavailable && *state == Met)
                || original_hash.len() != 64
                || !original_hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                || ((*state == Met) != original.is_empty())
            {
                return Err(conflict("validation_conclusion_context").into());
            }
            for reason in *original {
                tick(visits, check)?;
                if reason.code.is_empty() || reason.field.is_empty() || reason.reason.is_empty() {
                    return Err(conflict("validation_conclusion_reason").into());
                }
            }
            if *state != Met {
                reasons.push(Reason::Context { state: *state });
            }
        }
        Evidence::Quantities { original }
            if matches!(
                gate.kind,
                Kind::EvaluationQuantity | Kind::ProbabilityQuantity
            ) =>
        {
            let again = assess_validation_evaluation_quantities(
                original.original(),
                conditions,
                &rules,
                *visits,
                held,
                check,
            )?;
            *visits = again.reference_visits();
            if again.checks().len() != original.checks().len()
                || again.conditions_met() != original.conditions_met()
            {
                return Err(conflict("validation_conclusion_quantity_conditions").into());
            }
            for (check_index, value) in original.checks().iter().enumerate() {
                tick(visits, check)?;
                // Original decimal spelling remains evidence; insignificant zeroes are not a rule change.
                let same = match (value, &again.checks()[check_index]) {
                    (
                        ValidationQuantityCheck::MaximumRatio {
                            dimension: a,
                            numerator: an,
                            denominator: ad,
                            maximum: am,
                            status: ast,
                        },
                        ValidationQuantityCheck::MaximumRatio {
                            dimension: b,
                            numerator: bn,
                            denominator: bd,
                            maximum: bm,
                            status: bst,
                        },
                    ) => (a, an, ad, ast) == (b, bn, bd, bst) && number(am)? == number(bm)?,
                    (a, b) => a == b,
                };
                if !same {
                    return Err(conflict("validation_conclusion_quantity_conditions").into());
                }
                if !matches!(
                    value.status(),
                    ValidationQuantityGateStatus::Met | ValidationQuantityGateStatus::NotApplicable
                ) {
                    reasons.push(Reason::Quantity {
                        check_index,
                        status: value.status(),
                    });
                }
            }
        }
        Evidence::Calibration { fit, original } if gate.kind == Kind::CalibrationSupport => {
            validate_calibration_conditions(fit.original_policy(), original, conditions)?;
            let again = assess_calibration_support(
                fit,
                original.combined_groups,
                &conditions.calibration,
                &rules,
            )?;
            if &again != *original {
                return Err(conflict("validation_conclusion_calibration_conditions").into());
            }
            if original.status == ValidationCalibrationSupportStatus::Insufficient {
                reasons.push(Reason::CalibrationUnsupported);
            }
        }
        Evidence::CapturedCalibration { original } if gate.kind == Kind::CalibrationSupport => {
            validate_calibration_conditions(
                original.original_policy(),
                original.assessment(),
                conditions,
            )?;
            if original.assessment().status == ValidationCalibrationSupportStatus::Insufficient {
                reasons.push(Reason::CalibrationUnsupported);
            }
        }
        Evidence::Reliability { original } if gate.kind == Kind::TestReliability => {
            let again = assess_validation_ece_gate(
                original.original(),
                conditions,
                &rules,
                *visits,
                held,
                check,
            )?;
            *visits = again.reference_visits();
            if number(original.maximum())? != number(conditions.maximum_calibration_error.as_str())?
                || original.status() != again.status()
                || original.exact_ratio() != again.exact_ratio()
            {
                return Err(conflict("validation_conclusion_reliability_conditions").into());
            }
            if !matches!(
                original.status(),
                ValidationQuantityGateStatus::Met | ValidationQuantityGateStatus::NotApplicable
            ) {
                reasons.push(Reason::Reliability {
                    status: original.status(),
                });
            }
        }
        Evidence::Inference { original } if gate.kind == Kind::Inference => {
            if original.conditions() != conditions {
                return Err(conflict("validation_conclusion_inference_conditions").into());
            }
            for (hypothesis_index, hypothesis) in original.hypotheses().iter().enumerate() {
                tick(visits, check)?;
                for gap in &hypothesis.gaps {
                    tick(visits, check)?;
                    reasons.push(Reason::Inference {
                        hypothesis_index,
                        required: hypothesis.required,
                        gap: *gap,
                    });
                }
            }
        }
        Evidence::FirstUse { original } if gate.kind == Kind::FirstUse => {
            if original.first_use != ValidationFirstUseRuleStatus::ConditionsMet {
                reasons.push(Reason::FirstUse {
                    status: original.first_use,
                });
            }
        }
        _ => return Err(conflict("validation_conclusion_evidence_kind").into()),
    }
    Ok(reasons)
}
