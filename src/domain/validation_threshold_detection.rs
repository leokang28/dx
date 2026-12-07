//! Complete declared threshold detection. Actual original-page authority belongs to the application.
use super::{
    comparison_detection::{
        ComparisonDetectionBuilder, ComparisonDetectionContext, ComparisonDetectionSummary,
    },
    comparison_rules::ComparisonRules,
    comparison_trigger::{ComparisonTriggerModel, ComparisonTriggerRow, ComparisonTriggerState},
    error::{DomainError, Result},
    policy::content_hash,
    research_capabilities::ResearchBaseline,
    research_rules::ResearchRules,
    state_inputs::{conflict, encoded_size},
    validation_rules::ValidationRules,
    validation_threshold::ValidationThresholdRule,
};
use serde::Serialize;
use std::cell::Cell;

const VERSION: &str = "m4-validation-threshold-detection-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a, E = DomainError> = &'a (dyn Fn() -> std::result::Result<(), E> + Sync);

fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "validation_threshold_detection_budget",
        "complete threshold detection exceeds the shared workspace or cumulative reference budget",
    )
}
fn space(parts: &[usize]) -> Result<usize> {
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    parts.iter().try_fold(0usize, |used, part| {
        used.checked_add(*part)
            .filter(|n| *n <= maximum)
            .ok_or_else(capacity)
    })
}
fn size(value: &impl Serialize) -> Result<usize> {
    encoded_size(value, ValidationRules::baseline().maximum_frozen_bytes)
}
fn tick<E: From<DomainError>>(
    visits: &Cell<usize>,
    check: Check<'_, E>,
) -> std::result::Result<(), E> {
    check()?;
    visits.set(
        visits
            .get()
            .checked_add(1)
            .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
            .ok_or_else(capacity)?,
    );
    Ok(())
}

pub(super) fn threshold_plan_hash(rule: &ValidationThresholdRule, plan: &str) -> Result<String> {
    content_hash(&(VERSION, rule.content_hash(), plan))
}
/// Shared with the second delay pass: original roots and new decisions, never altered trigger rows.
pub(super) fn threshold_input_hash(
    previous: &str,
    ordinal: usize,
    rows: &[ComparisonTriggerRow],
    rule: &ValidationThresholdRule,
    states: &[Vec<ComparisonTriggerState>],
) -> Result<String> {
    content_hash(&(
        VERSION,
        previous,
        ordinal,
        rule.content_hash(),
        rows.iter()
            .map(ComparisonTriggerRow::content_hash)
            .collect::<Vec<_>>(),
        states,
    ))
}

/// A complete declared numerical result, not proof of published pages or research eligibility.
/// ```compile_fail
/// let _: dx::domain::validation_threshold_detection::ValidationThresholdDetection = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationThresholdDetection {
    version: &'static str,
    rule: ValidationThresholdRule,
    detection: ComparisonDetectionSummary,
    content_hash: String,
    #[serde(skip)]
    visits: usize,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    batch_roots: Vec<String>,
}
impl ValidationThresholdDetection {
    pub fn rule(&self) -> &ValidationThresholdRule {
        &self.rule
    }
    pub fn detection(&self) -> &ComparisonDetectionSummary {
        &self.detection
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub(super) fn batch_roots(&self) -> &[String] {
        &self.batch_roots
    }
}

#[derive(Serialize)]
pub struct ValidationThresholdDetectionBuilder {
    rule: ValidationThresholdRule,
    detection: ComparisonDetectionBuilder,
    original_bytes: usize,
    retained: usize,
    visits: usize,
    batch_roots: Vec<String>,
}
impl ValidationThresholdDetectionBuilder {
    pub fn new<E: From<DomainError>>(
        context: ComparisonDetectionContext<'_>,
        models: &[ComparisonTriggerModel<'_>],
        rule: &ValidationThresholdRule,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_, E>,
    ) -> std::result::Result<Self, E> {
        let visits = Cell::new(previous_visits);
        tick(&visits, check)?;
        space(&[reserved, SCRATCH])?;
        context.rules.validate()?;
        if context.samples.len() > context.rules.maximum_samples
            || context.source_dates.len() > ResearchRules::baseline().maximum_sessions
        {
            return Err(capacity().into());
        }
        if models.len() != ResearchBaseline::ALL.len() {
            return Err(conflict("validation_threshold_detection_models").into());
        }
        if context.policy != rule.original_policy() {
            return Err(conflict("validation_threshold_detection_policy").into());
        }
        // All borrowed original declarations and complete frozen models count while constructing.
        let mut originals = size(&(
            context.policy,
            context.schema,
            context.track,
            context.samples,
            context.source_dates,
            context.rules,
            rule,
        ))?;
        for model in models {
            tick(&visits, check)?;
            let bytes = match model {
                ComparisonTriggerModel::B0(model) => size(model)?,
                ComparisonTriggerModel::Linear { model, selection } => size(&(model, selection))?,
                ComparisonTriggerModel::PreparationFailure(failure) => size(&(
                    failure.target,
                    failure.baseline,
                    failure.track,
                    failure.registered_samples,
                    failure.schema_hash,
                    failure.model_hash,
                    failure.tuning_hash,
                    failure.failure,
                ))?,
            };
            originals = space(&[originals, bytes])?;
        }
        for _ in context.samples {
            tick(&visits, check)?;
        }
        for _ in context.source_dates {
            tick(&visits, check)?;
        }
        // Native values and their serialization/hash workspaces share the same ceiling.
        let original_bytes = space(&[originals, originals, originals, SCRATCH])?;
        let detection = ComparisonDetectionBuilder::new_threshold_reserved(
            context,
            models,
            rule,
            space(&[reserved, original_bytes, SCRATCH])?,
        )?;
        let retained = retained(&detection, rule)?;
        space(&[reserved, original_bytes, retained, SCRATCH])?;
        tick(&visits, check)?;
        check()?;
        Ok(Self {
            rule: rule.clone(),
            detection,
            original_bytes,
            retained,
            visits: visits.get(),
            batch_roots: Vec::new(),
        })
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }

    /// Complete logical prefix; execution costs are stored separately from result identity.
    pub(crate) fn prepared_prefix(&self) -> impl Serialize + '_ {
        (&self.rule, &self.detection, &self.batch_roots)
    }

    /// Carry actual work performed between pages without changing the numerical prefix.
    pub(crate) fn carry_reference_visits(&mut self, previous_visits: usize) -> Result<()> {
        self.prefix(previous_visits)?;
        self.visits = previous_visits;
        Ok(())
    }

    /// Failures leave both the accepted prefix and its cumulative reference count unchanged.
    pub fn accept_rows<E: From<DomainError>>(
        &mut self,
        rows: &[&[ComparisonTriggerRow]],
        previous_visits: usize,
        reserved: usize,
        check: Check<'_, E>,
    ) -> std::result::Result<(), E> {
        check()?;
        self.prefix(previous_visits)?;
        if rows.len() > ComparisonRules::baseline().batch_size {
            return Err(capacity().into());
        }
        space(&[reserved, SCRATCH])?;
        let input = size(&rows)?;
        let base = space(&[reserved, self.original_bytes, input, input, input, SCRATCH])?;
        space(&[base, self.retained, self.retained])?;
        // Stage the small complete counters/metadata, not the original predictions or models.
        let mut next = self.detection.clone();
        let visits = Cell::new(previous_visits);
        next.accept_threshold_rows(rows, &self.rule, &|| tick(&visits, check))?;
        let mut roots = self.batch_roots.clone();
        roots.push(next.prefix_hash().into());
        let proof_bytes = size(&roots)?;
        let retained = space(&[
            retained(&next, &self.rule)?,
            proof_bytes,
            proof_bytes,
            proof_bytes,
        ])?;
        space(&[base, self.retained, retained])?;
        tick(&visits, check)?;
        check()?;
        self.detection = next;
        self.retained = retained;
        self.visits = visits.get();
        self.batch_roots = roots;
        Ok(())
    }
    pub fn finish<E: From<DomainError>>(
        &self,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_, E>,
    ) -> std::result::Result<ValidationThresholdDetection, E> {
        check()?;
        self.prefix(previous_visits)?;
        let visits = Cell::new(previous_visits);
        tick(&visits, check)?;
        // Own state, staged final counters, ratio fields and the full JSON hash tree coexist.
        let held = space(&[
            reserved,
            self.original_bytes,
            self.retained,
            self.retained,
            self.retained,
            self.retained,
            SCRATCH,
        ])?;
        let detection = self.detection.clone().finish()?;
        let mut out = ValidationThresholdDetection {
            version: VERSION,
            rule: self.rule.clone(),
            detection,
            content_hash: String::new(),
            visits: 0,
            retained: 0,
            batch_roots: self.batch_roots.clone(),
        };
        let encoded = space(&[size(&out)?, size(&out.batch_roots)?])?;
        space(&[held, encoded, encoded, encoded, SCRATCH])?;
        out.content_hash = content_hash(&(
            VERSION,
            out.rule.content_hash(),
            out.detection.content_hash(),
        ))?;
        out.retained = space(&[encoded, encoded, encoded, SCRATCH])?;
        tick(&visits, check)?;
        check()?;
        out.visits = visits.get();
        Ok(out)
    }
    fn prefix(&self, previous: usize) -> Result<()> {
        if previous < self.visits {
            return Err(conflict("validation_threshold_detection_visit_prefix"));
        }
        if previous > ValidationRules::baseline().maximum_visits {
            return Err(capacity());
        }
        Ok(())
    }
}
fn retained(builder: &ComparisonDetectionBuilder, rule: &ValidationThresholdRule) -> Result<usize> {
    let metadata = space(&[
        builder.retained_bytes(ValidationRules::baseline().maximum_frozen_bytes)?,
        size(rule)?,
    ])?;
    space(&[metadata, metadata, metadata, SCRATCH])
}

#[cfg(test)]
#[path = "validation_threshold_detection_tests.rs"]
pub(crate) mod tests;
