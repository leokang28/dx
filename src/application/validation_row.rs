//! Complete original row relationships. Physical publications and page completeness are separate.
use super::{
    comparison_cohorts::ComparisonCohortRow,
    comparison_detection::ComparisonBoundTriggerSample,
    comparison_samples::{ComparisonSampleBinding, size},
    comparison_summary_preparation::budget,
    error::Result,
};
use crate::domain::{
    comparison_cohorts::{COMPARISON_COHORT_VERSION, ComparisonSampleCohort},
    comparison_rules::ComparisonRules,
    comparison_trigger::{
        ComparisonTriggerComponent, ComparisonTriggerPolicy, ComparisonTriggerRow,
    },
    episode_contract::digest,
    policy::content_hash,
    research_capabilities::ResearchBaseline,
    research_dependencies::ResearchDependencyKind,
    research_isolation::ResearchInformationInterval,
    research_partitions::ResearchPartitionMembership,
    research_request::ResearchTrack,
    state_inputs::conflict,
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;

pub const VALIDATION_ROW_VERSION: &str = "m4-validation-evaluation-row-v1";

/// Borrowed original declarations, not proof of database provenance.
pub struct ValidationRowInput<'a> {
    pub original: &'a ComparisonSampleBinding,
    pub cohort: &'a ComparisonCohortRow,
    pub prediction: &'a ComparisonBoundTriggerSample,
}

/// Immutable facts from all seven original models, including both B0 controls.
/// Binding one row cannot establish complete population or physical source authority.
///
/// ```compile_fail
/// let _: dx::application::validation_row::ValidationEvaluationRow = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn remove_failed_model(row: &mut dx::application::validation_row::ValidationEvaluationRow) {
///     row.model_rows().remove(0);
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationEvaluationRow {
    version: String,
    original: ComparisonSampleBinding,
    feature_row_hash: String,
    selection: ComparisonSampleCohort,
    policy: ComparisonTriggerPolicy,
    model_rows: Vec<ComparisonTriggerRow>,
    content_hash: String,
}

/// A view into a retained original model, never a newly calibrated probability.
#[derive(Debug)]
pub struct ValidationEvaluationComponent<'a> {
    component: ValidationComponent,
    model: &'a ComparisonTriggerRow,
    score: &'a ComparisonTriggerComponent,
}
impl ValidationEvaluationComponent<'_> {
    pub fn component(&self) -> ValidationComponent {
        self.component
    }
    pub fn model(&self) -> &ComparisonTriggerRow {
        self.model
    }
    pub fn score(&self) -> &ComparisonTriggerComponent {
        self.score
    }
}

fn validate_original(
    original: &ComparisonSampleBinding,
    policy: &ComparisonTriggerPolicy,
) -> Result<()> {
    original.context.validate()?;
    original.outcome.coordinate.validate()?;
    let label = original.outcome.label.as_ref();
    let stage = match &original.partition.membership {
        ResearchPartitionMembership::Assigned { stage, .. } => Some(*stage),
        ResearchPartitionMembership::OutsideRegisteredIntervals {} => None,
    };
    if original.partition.trigger.sample_id != original.sample_id
        || original.partition.trigger.trigger_at != original.context.trigger_at
        || original.outcome.coordinate.trigger_at != original.context.trigger_at
        || original.outcome.coordinate.snapshot_id != original.snapshot_id
        || original.outcome.coordinate.episode_id != original.episode_id
        || original.outcome.stage != stage
        || original.isolation.stage != stage
        || original.isolation.interval
            != ResearchInformationInterval::from_label(
                &original.partition,
                original.population_member,
                label,
            )?
        || label.is_some_and(|l| {
            l.selection.coordinate != original.outcome.coordinate || l.target != *policy.target()
        })
        || original.dependency.input.sample_id != original.sample_id
        || original.dependency.input.snapshot_id != original.snapshot_id
        || original.dependency.partition_eligible != original.isolation.partition_eligible
        || original
            .dependency
            .groups
            .keys()
            .copied()
            .collect::<Vec<_>>()
            != [
                ResearchDependencyKind::Lineage,
                ResearchDependencyKind::Security,
                ResearchDependencyKind::TimeBlock,
            ]
        || original.dependency.groups.values().any(|h| !digest(h))
        || [
            &original.sample_id,
            &original.original_sample_hash,
            &original.snapshot_id,
            &original.episode_id,
            &original.members_hash,
            &original.dependency.combined_group_id,
        ]
        .iter()
        .any(|h| !digest(h))
    {
        return Err(conflict("validation_row_original").into());
    }
    Ok(())
}

impl ValidationEvaluationRow {
    /// Reuses original computed triggers. The complete page binder must prove their actual inputs,
    /// model publications, global order and population; this function does not grant those facts.
    pub fn bind(
        input: ValidationRowInput<'_>,
        policy: &ComparisonTriggerPolicy,
        track: ResearchTrack,
        rules: &ValidationRules,
        reserved_bytes: usize,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Self> {
        check()?;
        rules.validate()?;
        let (original, cohort, prediction) = (input.original, input.cohort, input.prediction);
        let maximum = rules.maximum_frozen_bytes;
        let bytes = size(&(original, cohort, prediction, policy), maximum)?;
        // Input, owned output and identity encoding coexist; no per-row reset of caller capacity.
        budget(maximum, &[reserved_bytes, bytes, bytes, bytes, 4096])?;
        let comparison_rules = ComparisonRules::baseline();
        size(original, comparison_rules.maximum_sample_bytes)?;
        size(cohort, comparison_rules.maximum_sample_bytes)?;
        if original.ordinal >= rules.maximum_samples {
            return Err(conflict("validation_row_ordinal").into());
        }
        validate_original(original, policy)?;
        let selection = &cohort.selection;
        if cohort.ordinal != original.ordinal
            || cohort.original_sample_hash != original.original_sample_hash
            || cohort.original_dependency != original.dependency
            || prediction.ordinal != original.ordinal
            || prediction.original_sample_hash != original.original_sample_hash
            || prediction.feature_row_hash != cohort.feature_row_hash
            || prediction.snapshot_id != original.snapshot_id
            || prediction.episode_id != original.episode_id
            || selection.version != COMPARISON_COHORT_VERSION
            || selection.track != track
            || selection.sample_id != original.sample_id
            || selection.original_isolation != original.isolation
            || selection.original_label_hash.as_deref()
                != original
                    .outcome
                    .label
                    .as_ref()
                    .map(|l| l.content_hash.as_str())
            || selection.label_known
                != original
                    .outcome
                    .label
                    .as_ref()
                    .is_some_and(|l| l.value.is_some())
            || selection.models.keys().copied().collect::<Vec<_>>() != ResearchBaseline::ALL
            || prediction
                .triggers
                .iter()
                .map(ComparisonTriggerRow::baseline)
                .collect::<Vec<_>>()
                != ResearchBaseline::ALL
            || [
                &cohort.feature_row_hash,
                &selection.schema_hash,
                &selection.feature_selection_hash,
                &selection.content_hash,
            ]
            .iter()
            .any(|h| !digest(h))
        {
            return Err(conflict("validation_row_binding").into());
        }
        if selection.content_hash != selection.fingerprint()? {
            return Err(conflict("validation_row_cohort_root").into());
        }
        for row in &prediction.triggers {
            check()?;
            if row.sample_id() != original.sample_id
                || row.context() != &original.context
                || row.track() != track
                || row.policy_hash() != policy.content_hash()
                || row.original_isolation() != &original.isolation
                || row.original_label() != original.outcome.label.as_ref()
                || selection.models.get(&row.baseline()) != Some(row.cohort())
                || row.outcome() != prediction.triggers[0].outcome()
            {
                return Err(conflict("validation_row_model").into());
            }
            let expected: Vec<_> = ValidationComponent::ALL
                .into_iter()
                .filter(|c| c.baseline() == row.baseline())
                .map(|c| c.original_kind(&policy.target().response))
                .collect();
            if row.components().iter().map(|c| c.kind).collect::<Vec<_>>() != expected {
                return Err(conflict("validation_row_components").into());
            }
        }
        let content_hash = content_hash(&(
            VALIDATION_ROW_VERSION,
            original,
            &cohort.feature_row_hash,
            selection,
            policy,
            &prediction.triggers,
        ))?;
        check()?;
        Ok(Self {
            version: VALIDATION_ROW_VERSION.into(),
            original: original.clone(),
            feature_row_hash: cohort.feature_row_hash.clone(),
            selection: selection.clone(),
            policy: policy.clone(),
            model_rows: prediction.triggers.clone(),
            content_hash,
        })
    }

    pub fn original(&self) -> &ComparisonSampleBinding {
        &self.original
    }
    pub fn feature_row_hash(&self) -> &str {
        &self.feature_row_hash
    }
    pub fn selection(&self) -> &ComparisonSampleCohort {
        &self.selection
    }
    pub fn policy(&self) -> &ComparisonTriggerPolicy {
        &self.policy
    }
    pub fn model_rows(&self) -> &[ComparisonTriggerRow] {
        &self.model_rows
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn component(&self, component: ValidationComponent) -> ValidationEvaluationComponent<'_> {
        let model = self
            .model_rows
            .iter()
            .find(|r| r.baseline() == component.baseline())
            .expect("immutable complete model inventory");
        let score = model
            .components()
            .iter()
            .find(|c| c.kind == component.original_kind(&self.policy.target().response))
            .expect("immutable original control kind");
        ValidationEvaluationComponent {
            component,
            model,
            score,
        }
    }
}

#[cfg(test)]
#[path = "validation_row_tests.rs"]
pub(crate) mod tests;
