//! Complete actual context gates. Missing statistical/physical evidence is never fabricated here.
use super::{
    comparison_samples::size, comparison_summary_preparation::budget, error::Result,
    history_inputs::capacity, validation_release_requirements::ValidationReleaseRequirements,
};
use crate::domain::{
    error::DomainError,
    policy::content_hash,
    state_inputs::conflict,
    validation_calibration_rule::ValidationCalibrationRule,
    validation_conclusions::{
        ValidationConclusionEvidence as Evidence, ValidationConclusionGate as Gate,
        ValidationConclusionGateKind as Kind, ValidationContextCondition as State,
    },
    validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-release-context-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_release_context_visits"))?;
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationContextGateEvidence<'a> {
    Context {
        state: State,
        original_hash: &'a str,
        reasons: Vec<DomainError>,
    },
    Unavailable {
        state: State,
        original_hash: &'a str,
        reasons: Vec<DomainError>,
    },
    Calibration {
        original: &'a ValidationCalibrationRule,
    },
}
#[derive(Debug, Serialize)]
pub struct ValidationContextGate<'a> {
    pub kind: Kind,
    pub scope_id: String,
    pub required: bool,
    pub evidence: ValidationContextGateEvidence<'a>,
}

/// Complete immutable actual context. All original failures and extra diagnostics remain borrowed.
/// ```compile_fail
/// let _: dx::application::validation_release_context::ValidationReleaseContext<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(c: &mut dx::application::validation_release_context::ValidationReleaseContext<'_>) { c.gates().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationReleaseContext<'a> {
    version: &'static str,
    original: &'a ValidationReleaseRequirements<'a>,
    gates: Vec<ValidationContextGate<'a>>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationReleaseContext<'a> {
    pub fn original(&self) -> &'a ValidationReleaseRequirements<'a> {
        self.original
    }
    pub fn gates(&self) -> &[ValidationContextGate<'a>] {
        &self.gates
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

    /// Charge the complete borrowed context and complete rule projection together.
    pub fn conclusion_gates<'s>(
        &'s self,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationReleaseConclusionGates<'s>> {
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        if previous_visits < self.reference_visits() {
            return Err(conflict("validation_release_context_reset_visits").into());
        }
        let index = self
            .gates
            .len()
            .checked_mul(std::mem::size_of::<Gate<'_>>())
            .ok_or_else(|| capacity("validation_release_context_index"))?;
        let held = space(&[reserved, self.retained_bytes(), index, SCRATCH])?;
        let mut gates = Vec::with_capacity(self.gates.len());
        for value in &self.gates {
            tick(&mut visits, check)?;
            let evidence = match &value.evidence {
                ValidationContextGateEvidence::Context {
                    state,
                    original_hash,
                    reasons,
                } => Evidence::Context {
                    state: *state,
                    original_hash,
                    reasons,
                },
                ValidationContextGateEvidence::Unavailable {
                    state,
                    original_hash,
                    reasons,
                } => Evidence::Unavailable {
                    state: *state,
                    original_hash,
                    reasons,
                },
                ValidationContextGateEvidence::Calibration { original } => {
                    Evidence::CapturedCalibration { original }
                }
            };
            gates.push(Gate {
                kind: value.kind,
                scope_id: &value.scope_id,
                required: value.required,
                evidence,
            });
        }
        let n = size(&gates, ValidationRules::baseline().maximum_frozen_bytes)?;
        space(&[held, n, n, SCRATCH])?;
        check()?;
        Ok(ValidationReleaseConclusionGates {
            context: self,
            gates,
            retained: space(&[held - reserved, n])?,
            visits,
        })
    }
}

/// Exact ordered projection, with no independently supplied requirement or success flags.
/// ```compile_fail
/// fn hide(p: &mut dx::application::validation_release_context::ValidationReleaseConclusionGates<'_>) { p.gates()[0].required = false; }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationReleaseConclusionGates<'a> {
    context: &'a ValidationReleaseContext<'a>,
    gates: Vec<Gate<'a>>,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationReleaseConclusionGates<'a> {
    pub fn context(&self) -> &'a ValidationReleaseContext<'a> {
        self.context
    }
    pub fn gates(&self) -> &[Gate<'a>] {
        &self.gates
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

struct Builder<'a, 'c> {
    gates: Vec<ValidationContextGate<'a>>,
    held: usize,
    bytes: usize,
    visits: usize,
    check: Check<'c>,
}
impl<'a> Builder<'a, '_> {
    fn put(&mut self, gate: ValidationContextGate<'a>) -> Result<()> {
        tick(&mut self.visits, self.check)?;
        let n = size(&gate, ValidationRules::baseline().maximum_frozen_bytes)?;
        self.bytes = space(&[
            self.bytes,
            n,
            std::mem::size_of::<ValidationContextGate<'_>>(),
        ])?;
        space(&[self.held, self.bytes, self.bytes, SCRATCH])?;
        self.gates.push(gate);
        Ok(())
    }
    fn fact(
        &mut self,
        kind: Kind,
        key: String,
        required: bool,
        hash: &'a str,
        facts: (State, Vec<DomainError>),
        unavailable: bool,
    ) -> Result<()> {
        let (state, reasons) = facts;
        if (state == State::Met) != reasons.is_empty() || unavailable && state == State::Met {
            return Err(conflict("validation_release_context_state").into());
        }
        let evidence = if unavailable {
            ValidationContextGateEvidence::Unavailable {
                state,
                original_hash: hash,
                reasons,
            }
        } else {
            ValidationContextGateEvidence::Context {
                state,
                original_hash: hash,
                reasons,
            }
        };
        self.put(ValidationContextGate {
            kind,
            scope_id: key,
            required,
            evidence,
        })
    }
}

pub fn prepare_validation_release_context<'a>(
    original: &'a ValidationReleaseRequirements<'a>,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationReleaseContext<'a>> {
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    if previous_visits < original.reference_visits() {
        return Err(conflict("validation_release_context_reset_visits").into());
    }
    let held = space(&[reserved, original.retained_bytes(), SCRATCH])?;
    let mut b = Builder {
        gates: vec![],
        held,
        bytes: 0,
        visits,
        check,
    };
    projection::sources(original, &mut b)?;
    projection::scopes(original, &mut b)?;
    projection::protocol(original, &mut b)?;
    let mut result = ValidationReleaseContext {
        version: VERSION,
        original,
        gates: b.gates,
        content_hash: String::new(),
        retained: 0,
        visits: b.visits,
    };
    let n = size(&result, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[held, b.bytes, n, n, n, SCRATCH])?;
    tick(&mut result.visits, check)?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = space(&[held - reserved, b.bytes, n, SCRATCH])?;
    check()?;
    Ok(result)
}

#[path = "validation_release_context_projection.rs"]
mod projection;
#[path = "validation_release_context_rules.rs"]
mod rules;
#[cfg(test)]
#[path = "validation_release_context_tests.rs"]
mod tests;
