//! Fixed conclusion rules, never a physical publication permission. Actual scope binding is separate.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    research_lineage::capacity,
    state_inputs::{conflict, encoded_size},
    validation_calibration_rule::ValidationCalibrationRule,
    validation_calibration_support::{ValidationCalibrationSupport, assess_calibration_support},
    validation_holdout::{ValidationFirstUseRuleStatus, ValidationHoldoutRuleAssessment},
    validation_hypotheses::ValidationPrimaryLoss,
    validation_pav::ValidationPavFit,
    validation_release::{ValidationEventDefinition, ValidationReleaseConditions},
    validation_release_inference::{ValidationInferenceGap, ValidationReleaseInference},
    validation_release_quantities::{
        ValidationEceGate, ValidationEvaluationQuantityAssessment, ValidationQuantityGateStatus,
        assess_validation_ece_gate, assess_validation_evaluation_quantities,
    },
    validation_rules::ValidationRules,
    validation_scope::validate_id,
};
use serde::Serialize;
use std::collections::BTreeSet;

const VERSION: &str = "m4-validation-conclusion-rules-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a, E> = &'a (dyn Fn() -> std::result::Result<(), E> + Sync);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationConclusionGateKind {
    EvaluationQuantity,
    EvaluationComputation,
    CalibrationSupport,
    ProbabilityQuantity,
    ProbabilityComputation,
    TestReliability,
    Inference,
    SourceEligibility,
    ModelReadiness,
    CommonPair,
    FirstUse,
    RollingIsolation,
    RequiredScenarios,
    RequiredStrata,
    SensitivityCoverage,
}
impl ValidationConclusionGateKind {
    const ALL: [Self; 15] = [
        Self::EvaluationQuantity,
        Self::EvaluationComputation,
        Self::CalibrationSupport,
        Self::ProbabilityQuantity,
        Self::ProbabilityComputation,
        Self::TestReliability,
        Self::Inference,
        Self::SourceEligibility,
        Self::ModelReadiness,
        Self::CommonPair,
        Self::FirstUse,
        Self::RollingIsolation,
        Self::RequiredScenarios,
        Self::RequiredStrata,
        Self::SensitivityCoverage,
    ];
    fn context(self) -> bool {
        !matches!(
            self,
            Self::EvaluationQuantity
                | Self::CalibrationSupport
                | Self::ProbabilityQuantity
                | Self::TestReliability
                | Self::Inference
                | Self::FirstUse
        )
    }
    fn used_by(self, conclusion: usize, probability_loss: bool) -> bool {
        use ValidationConclusionGateKind::*;
        match conclusion {
            0 => matches!(self, EvaluationQuantity | EvaluationComputation),
            1 => self == CalibrationSupport,
            2 => match self {
                TestReliability => false,
                CalibrationSupport | ProbabilityQuantity | ProbabilityComputation => {
                    probability_loss
                }
                _ => true,
            },
            3 => true,
            _ => unreachable!(),
        }
    }
}

/// Distinct original conditions: none of these non-Met states can be replaced by zero or success.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationContextCondition {
    Met,
    Unknown,
    Insufficient,
    Failed,
    Cancelled,
    Unsupported,
    NotMet,
    Unselected,
    Exploratory,
    DetectorConditional,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ValidationEngineeringRule<'a> {
    Complete,
    Incomplete { original: &'a DomainError },
    Failed { original: &'a DomainError },
    Cancelled { original: &'a DomainError },
}

/// Context is a rule fact, not an authenticated receipt. d2 must map the complete actual inventory.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationConclusionEvidence<'a> {
    Context {
        state: ValidationContextCondition,
        original_hash: &'a str,
        reasons: &'a [DomainError],
    },
    /// A missing numerical/original result cannot be replaced by a Context(Met).
    Unavailable {
        state: ValidationContextCondition,
        original_hash: &'a str,
        reasons: &'a [DomainError],
    },
    Quantities {
        original: &'a ValidationEvaluationQuantityAssessment,
    },
    Calibration {
        fit: &'a ValidationPavFit,
        original: &'a ValidationCalibrationSupport,
    },
    /// Same original support contract, captured before releasing the large numeric fit.
    CapturedCalibration {
        original: &'a ValidationCalibrationRule,
    },
    Reliability {
        original: &'a ValidationEceGate<'a>,
    },
    Inference {
        original: &'a ValidationReleaseInference<'a>,
    },
    FirstUse {
        original: &'a ValidationHoldoutRuleAssessment,
    },
}

#[derive(Debug, Serialize)]
pub struct ValidationConclusionGate<'a> {
    pub kind: ValidationConclusionGateKind,
    /// Stable original inventory key; the application separately binds its full identity/context.
    pub scope_id: &'a str,
    pub required: bool,
    pub evidence: ValidationConclusionEvidence<'a>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ValidationConclusionReason {
    Context {
        state: ValidationContextCondition,
    },
    Quantity {
        check_index: usize,
        status: ValidationQuantityGateStatus,
    },
    CalibrationUnsupported,
    Reliability {
        status: ValidationQuantityGateStatus,
    },
    FirstUse {
        status: ValidationFirstUseRuleStatus,
    },
    Inference {
        hypothesis_index: usize,
        required: bool,
        gap: ValidationInferenceGap,
    },
}
impl ValidationConclusionReason {
    fn blocks(&self) -> bool {
        !matches!(
            self,
            Self::Inference {
                required: false,
                ..
            }
        )
    }
}
#[derive(Debug, Serialize)]
pub struct ValidationConclusionGateAssessment {
    pub gate_index: usize,
    /// Includes optional failures. Original full reasons/counts remain in the corresponding gate.
    pub reasons: Vec<ValidationConclusionReason>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationConclusionStatus {
    ConditionsMet,
    Blocked,
    NotApplicable,
}
#[derive(Debug, Serialize)]
pub struct ValidationRuleConclusion {
    pub status: ValidationConclusionStatus,
    pub engineering_blocked: bool,
    pub required_gate_indices: Vec<usize>,
    pub blocking_gate_indices: Vec<usize>,
    pub missing_required_kinds: Vec<ValidationConclusionGateKind>,
}

/// All original gate scopes and diagnostics survive. ConditionsMet is only a rule conclusion.
/// ```compile_fail
/// let _: dx::domain::validation_conclusions::ValidationConclusions<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn hide(p: &mut dx::domain::validation_conclusions::ValidationConclusions<'_>) { p.gates().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationConclusions<'a> {
    version: &'static str,
    conditions: ValidationReleaseConditions,
    engineering: ValidationEngineeringRule<'a>,
    engineering_complete: bool,
    gates: &'a [ValidationConclusionGate<'a>],
    assessments: Vec<ValidationConclusionGateAssessment>,
    evaluation_status: ValidationRuleConclusion,
    calibration_status: ValidationRuleConclusion,
    incremental_validation_status: ValidationRuleConclusion,
    probability_release_status: ValidationRuleConclusion,
    physical_evidence_required: bool,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationConclusions<'a> {
    pub fn conditions(&self) -> &ValidationReleaseConditions {
        &self.conditions
    }
    pub fn engineering_complete(&self) -> bool {
        self.engineering_complete
    }
    pub fn gates(&self) -> &'a [ValidationConclusionGate<'a>] {
        self.gates
    }
    pub fn assessments(&self) -> &[ValidationConclusionGateAssessment] {
        &self.assessments
    }
    pub fn evaluation(&self) -> &ValidationRuleConclusion {
        &self.evaluation_status
    }
    pub fn calibration(&self) -> &ValidationRuleConclusion {
        &self.calibration_status
    }
    pub fn incremental(&self) -> &ValidationRuleConclusion {
        &self.incremental_validation_status
    }
    pub fn probability(&self) -> &ValidationRuleConclusion {
        &self.probability_release_status
    }
    pub fn physical_evidence_required(&self) -> bool {
        self.physical_evidence_required
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

fn space(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, part| {
        n.checked_add(*part)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_conclusions_bytes"))
    })
}
fn tick<E: From<DomainError>>(
    visits: &mut usize,
    check: Check<'_, E>,
) -> std::result::Result<(), E> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_conclusions_visits"))?;
    Ok(())
}

#[path = "validation_conclusion_evidence.rs"]
mod evidence;

/// Fixed rule composition. Required annotations/scope keys are checked against actual originals in d2.
pub fn assess_validation_conclusions<'a, E: From<DomainError>>(
    conditions: &ValidationReleaseConditions,
    engineering: ValidationEngineeringRule<'a>,
    gates: &'a [ValidationConclusionGate<'a>],
    previous_visits: usize,
    reserved: usize,
    check: Check<'_, E>,
) -> std::result::Result<ValidationConclusions<'a>, E> {
    let rules = ValidationRules::baseline();
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    let n = encoded_size(
        &(conditions, engineering, gates),
        rules.maximum_frozen_bytes,
    )?;
    let index_space = gates
        .len()
        .checked_mul(512)
        .ok_or_else(|| capacity("validation_conclusions_index"))?;
    let mut held = space(&[reserved, n, n, n, n, index_space, SCRATCH])?;
    let conditions = conditions.normalized(&rules)?;
    let mut seen = BTreeSet::new();
    for gate in gates {
        tick(&mut visits, check)?;
        validate_id(gate.scope_id, "validation_conclusion_scope")?;
        if !seen.insert((gate.kind, gate.scope_id)) {
            return Err(conflict("validation_conclusion_duplicate_gate").into());
        }
        held = space(&[held, evidence::retained(&gate.evidence)])?;
        if previous_visits < evidence::visits(&gate.evidence) {
            return Err(conflict("validation_conclusion_reset_visits").into());
        }
    }
    let event = !matches!(
        conditions.event,
        ValidationEventDefinition::NotApplicable {}
    );
    let probability_loss = matches!(
        conditions.primary_loss,
        ValidationPrimaryLoss::Brier | ValidationPrimaryLoss::LogLoss
    );
    if probability_loss && !event {
        return Err(conflict("validation_conclusion_event_loss").into());
    }
    let mut assessments = Vec::with_capacity(gates.len());
    for (gate_index, gate) in gates.iter().enumerate() {
        let reasons = evidence::assess(gate, &conditions, &mut visits, held, check)?;
        assessments.push(ValidationConclusionGateAssessment {
            gate_index,
            reasons,
        });
    }
    let complete = matches!(engineering, ValidationEngineeringRule::Complete);
    let mut conclusions = Vec::with_capacity(4);
    for index in 0..4 {
        tick(&mut visits, check)?;
        let applicable = event || !matches!(index, 1 | 3);
        let mut conclusion = ValidationRuleConclusion {
            status: ValidationConclusionStatus::NotApplicable,
            engineering_blocked: applicable && !complete,
            required_gate_indices: vec![],
            blocking_gate_indices: vec![],
            missing_required_kinds: vec![],
        };
        if applicable {
            for kind in ValidationConclusionGateKind::ALL {
                tick(&mut visits, check)?;
                if !kind.used_by(index, probability_loss) {
                    continue;
                }
                let mut present = false;
                for (i, gate) in gates.iter().enumerate() {
                    tick(&mut visits, check)?;
                    if gate.kind == kind && gate.required {
                        present = true;
                        conclusion.required_gate_indices.push(i);
                        if assessments[i]
                            .reasons
                            .iter()
                            .any(ValidationConclusionReason::blocks)
                        {
                            conclusion.blocking_gate_indices.push(i);
                        }
                    }
                }
                if !present {
                    conclusion.missing_required_kinds.push(kind);
                }
            }
            conclusion.status = if complete
                && conclusion.blocking_gate_indices.is_empty()
                && conclusion.missing_required_kinds.is_empty()
            {
                ValidationConclusionStatus::ConditionsMet
            } else {
                ValidationConclusionStatus::Blocked
            };
        }
        conclusions.push(conclusion);
    }
    let [
        evaluation_status,
        calibration_status,
        incremental_validation_status,
        probability_release_status,
    ] = <[_; 4]>::try_from(conclusions).map_err(|_| conflict("validation_conclusion_count"))?;
    let mut result = ValidationConclusions {
        version: VERSION,
        conditions,
        engineering,
        engineering_complete: complete,
        gates,
        assessments,
        evaluation_status,
        calibration_status,
        incremental_validation_status,
        probability_release_status,
        physical_evidence_required: true,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let output = encoded_size(&result, rules.maximum_frozen_bytes)?;
    space(&[held, output, output, output, SCRATCH])?;
    tick(&mut visits, check)?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = space(&[held - reserved, output, SCRATCH])?;
    space(&[reserved, result.retained])?;
    result.visits = visits;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_conclusions_tests.rs"]
mod tests;
