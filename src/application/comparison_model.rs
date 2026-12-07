//! Freeze complete already-verified model inputs; this does not publish a model.
use super::{
    comparison_b0_preparation::PreparedComparisonB0,
    comparison_linear_preparation::PreparedComparisonCandidates,
    comparison_runs::ComparisonRegistration,
    comparison_samples::size,
    comparison_training::ComparisonTraining,
    comparison_tuning_preparation::PreparedComparisonTuning,
    comparison_work_plan::{ComparisonWorkKind, ComparisonWorkUnit},
    error::Result,
    history_inputs::capacity,
};
use crate::domain::{
    policy::content_hash, research_capabilities::ResearchBaseline, state_inputs::conflict,
};
use serde::Serialize;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComparisonModelInput<'a> {
    B0 {
        prepared: &'a PreparedComparisonB0,
    },
    Linear {
        candidates: &'a PreparedComparisonCandidates,
        tuning: &'a PreparedComparisonTuning,
    },
}
impl ComparisonModelInput<'_> {
    pub(super) fn unit(&self) -> &ComparisonWorkUnit {
        match self {
            Self::B0 { prepared } => prepared.unit(),
            Self::Linear { candidates, .. } => candidates.unit(),
        }
    }
    pub(super) fn validate(
        &self,
        reg: &ComparisonRegistration,
        training: &ComparisonTraining,
    ) -> Result<()> {
        match self {
            Self::B0 { prepared } => {
                prepared.validate_registration(reg)?;
                if prepared.model().registered_samples() != reg.header().plan().registered_samples()
                {
                    return Err(conflict("comparison_model_samples").into());
                }
            }
            Self::Linear { candidates, tuning } => {
                tuning.validate_context(reg, candidates)?;
                if candidates.training_hash() != training.content_hash()
                    || candidates.registered_samples() != reg.header().plan().registered_samples()
                {
                    return Err(conflict("comparison_model_training").into());
                }
            }
        }
        Ok(())
    }
}

/// Borrow the authoritative original preparations, including every failed model.
/// No deserialization shortcut can manufacture a publishable model.
/// ```compile_fail
/// let _: dx::application::comparison_model::PreparedComparisonModel<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedComparisonModel<'a> {
    version: String,
    job_id: Uuid,
    header_hash: String,
    training_hash: String,
    unit: ComparisonWorkUnit,
    baseline: ResearchBaseline,
    registered_samples: usize,
    model: ComparisonModelInput<'a>,
    content_hash: String,
}
impl PreparedComparisonModel<'_> {
    pub fn unit(&self) -> &ComparisonWorkUnit {
        &self.unit
    }
    pub fn baseline(&self) -> ResearchBaseline {
        self.baseline
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn model(&self) -> ComparisonModelInput<'_> {
        self.model
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn validate_context(
        &self,
        reg: &ComparisonRegistration,
        training: &ComparisonTraining,
    ) -> Result<()> {
        training.validate_registration(reg)?;
        self.model.validate(reg, training)?;
        if self.job_id != reg.job_id()
            || self.header_hash != reg.header().content_hash()
            || self.training_hash != training.content_hash()
            || self.registered_samples != training.registered_samples()
            || self.registered_samples != reg.header().plan().registered_samples()
            || self.model.unit() != &self.unit
            || reg.header().plan().units().get(self.unit.ordinal) != Some(&self.unit)
        {
            return Err(conflict("comparison_model_context").into());
        }
        Ok(())
    }
}

pub fn freeze_comparison_model<'a>(
    reg: &ComparisonRegistration,
    training: &ComparisonTraining,
    input: ComparisonModelInput<'a>,
    reserved_bytes: usize,
    check: &dyn Fn() -> Result<()>,
) -> Result<PreparedComparisonModel<'a>> {
    check()?;
    training.validate_registration(reg)?;
    input.validate(reg, training)?;
    let ComparisonWorkKind::Model { baseline, .. } = input.unit().work else {
        return Err(conflict("comparison_model_unit").into());
    };
    if (baseline == ResearchBaseline::B0) != matches!(input, ComparisonModelInput::B0 { .. }) {
        return Err(conflict("comparison_model_kind").into());
    }
    let maximum = reg
        .request()
        .rules
        .maximum_frozen_bytes
        .checked_sub(reserved_bytes)
        .ok_or_else(|| capacity("comparison_model_workspace"))?;
    let held = size(&(reg, training), maximum)?;
    let mut result = PreparedComparisonModel {
        version: "m4-comparison-model-v1".into(),
        job_id: reg.job_id(),
        header_hash: reg.header().content_hash().into(),
        training_hash: training.content_hash().into(),
        unit: input.unit().clone(),
        baseline,
        registered_samples: reg.header().plan().registered_samples(),
        model: input,
        content_hash: String::new(),
    };
    // The model borrows its original inputs: count those once, plus canonical
    // encoding and hash temporaries. This allowance is not a process-RSS claim.
    if size(&result, maximum)?
        .checked_mul(3)
        .and_then(|n| n.checked_add(held + 256))
        .is_none_or(|n| n > maximum)
    {
        return Err(capacity("comparison_model_workspace").into());
    }
    check()?;
    result.content_hash = content_hash(&result)?;
    result.validate_context(reg, training)?;
    check()?;
    Ok(result)
}
