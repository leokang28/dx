//! Cohort input selection only. Fitted-model availability and full-population binding are separate.
use super::{
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureContext, ComparisonSourceReference,
        feature_conflict,
    },
    comparison_models::ComparisonModelSchema,
    comparison_rules::ComparisonRules,
    episode_contract::digest,
    error::Result,
    policy::content_hash,
    research_capabilities::{ResearchBaseline, ResearchCapabilityStatus},
    research_isolation::ResearchIsolatedSample,
    research_labels::ResearchLabel,
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
    state_inputs::bounded_encoding,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const COMPARISON_COHORT_VERSION: &str = "m4-baseline-cohort-v1";

/// Application binding must prove these are the original row/label/isolation and feature cells.
pub struct ComparisonCohortInput<'a> {
    pub context: &'a ComparisonFeatureContext,
    pub cells: &'a [ComparisonFeatureCell],
    pub isolation: &'a ResearchIsolatedSample,
    pub label: Option<&'a ResearchLabel>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonCohortExclusion {
    ModelUnsupported,
    MissingFeatures,
    CommonIntersectionMissing,
    OutsidePopulation,
    OutsidePartitions,
    UnknownLabel,
    OriginalIsolationExcluded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonModelCohort {
    /// Numeric availability only, independent of original model support and training sufficiency.
    pub features_available: bool,
    pub missing_columns: Vec<String>,
    /// This is not a prediction: fitting and parameter selection still have to succeed.
    pub prediction_input_eligible: bool,
    pub prediction_exclusions: Vec<ComparisonCohortExclusion>,
    pub label_use_eligible: bool,
    pub label_exclusions: Vec<ComparisonCohortExclusion>,
    pub in_sample: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonSampleCohort {
    pub version: String,
    pub schema_hash: String,
    pub track: ResearchTrack,
    pub sample_id: String,
    pub original_isolation: ResearchIsolatedSample,
    pub original_label_hash: Option<String>,
    pub label_known: bool,
    /// No label, isolation or dependency data enters this root.
    pub feature_selection_hash: String,
    pub common_features_available: bool,
    pub common_blockers: Vec<ResearchBaseline>,
    /// All seven entries remain, including Unsupported and rows outside the declared scope.
    pub models: BTreeMap<ResearchBaseline, ComparisonModelCohort>,
    pub content_hash: String,
}

impl ComparisonSampleCohort {
    /// Recheck a decoded original body without recomputing selection from later feature inputs.
    pub fn fingerprint(&self) -> Result<String> {
        bounded_encoding(self, ComparisonRules::baseline().maximum_sample_bytes)?;
        let mut body = self.clone();
        body.content_hash.clear();
        content_hash(&(COMPARISON_COHORT_VERSION, &body))
    }
}

fn validate_binding(input: &ComparisonCohortInput<'_>) -> Result<()> {
    input.context.validate()?;
    let isolation = input.isolation;
    let interval = &isolation.interval;
    if !digest(&interval.sample_id)
        || interval.trigger_at != input.context.trigger_at
        || isolation.partition_eligible != isolation.reasons.is_empty()
        || (isolation.partition_eligible
            && (!interval.population_member || isolation.stage.is_none()))
    {
        return Err(feature_conflict("comparison_cohort_isolation"));
    }
    match (isolation.stage, input.label) {
        (Some(_), Some(label)) => {
            label.selection.validate()?;
            if label.content_hash != label.fingerprint()?
                || interval.label_hash.as_deref() != Some(label.content_hash.as_str())
                || interval.label_read_as_of != Some(label.selection.label_read_as_of)
                || interval.actual_label_end != label.actual_label_end
                || interval.temporal_eligible != label.temporal_eligible
                || label.selection.coordinate.trigger_at != input.context.trigger_at
            {
                return Err(feature_conflict("comparison_cohort_label_binding"));
            }
        }
        (None, None)
            if interval.label_hash.is_none()
                && interval.label_read_as_of.is_none()
                && interval.actual_label_end.is_none()
                && !interval.temporal_eligible => {}
        _ => return Err(feature_conflict("comparison_cohort_label_presence")),
    }
    Ok(())
}

pub fn select_comparison_sample(
    schema: &ComparisonModelSchema,
    track: ResearchTrack,
    input: ComparisonCohortInput<'_>,
    sources: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ComparisonSampleCohort> {
    rules.validate()?;
    bounded_encoding(
        &(input.context, input.cells, input.isolation, input.label),
        rules.maximum_sample_bytes,
    )?;
    validate_binding(&input)?;
    if input.cells.len() != schema.definitions().len() {
        return Err(feature_conflict("comparison_cohort_fields"));
    }
    let mut available = Vec::with_capacity(input.cells.len());
    for (cell, definition) in input.cells.iter().zip(schema.definitions()) {
        cell.validate(definition, sources, input.context, rules)?;
        available.push(cell.encoded_value(definition)?.is_some());
    }
    let model_missing: BTreeMap<_, Vec<_>> = ResearchBaseline::ALL
        .into_iter()
        .map(|baseline| {
            let columns = schema
                .model(baseline)
                .columns()
                .iter()
                .filter(|&&column| !available[column])
                .map(|&column| schema.definitions()[column].key.clone())
                .collect();
            (baseline, columns)
        })
        .collect();
    let common_blockers: Vec<_> = ResearchBaseline::ALL
        .into_iter()
        .filter(|&baseline| {
            schema.model(baseline).capability().status != ResearchCapabilityStatus::Unsupported
                && !model_missing[&baseline].is_empty()
        })
        .collect();
    let common_features_available = common_blockers.is_empty();
    let label_known = input.label.is_some_and(|label| label.value.is_some());
    let mut models = BTreeMap::new();
    for (baseline, missing_columns) in model_missing {
        use ComparisonCohortExclusion::*;
        let unsupported =
            schema.model(baseline).capability().status == ResearchCapabilityStatus::Unsupported;
        let features_available = missing_columns.is_empty();
        let mut prediction_exclusions = Vec::new();
        if unsupported {
            prediction_exclusions.push(ModelUnsupported);
        }
        if !features_available {
            prediction_exclusions.push(MissingFeatures);
        }
        if !unsupported && track == ResearchTrack::Common && !common_features_available {
            prediction_exclusions.push(CommonIntersectionMissing);
        }
        if !input.isolation.interval.population_member {
            prediction_exclusions.push(OutsidePopulation);
        }
        if input.isolation.stage.is_none() {
            prediction_exclusions.push(OutsidePartitions);
        }
        let prediction_input_eligible = prediction_exclusions.is_empty();
        let mut label_exclusions = prediction_exclusions.clone();
        if !label_known {
            label_exclusions.push(UnknownLabel);
        }
        if !input.isolation.partition_eligible {
            label_exclusions.push(OriginalIsolationExcluded);
        }
        models.insert(
            baseline,
            ComparisonModelCohort {
                features_available,
                missing_columns,
                prediction_input_eligible,
                prediction_exclusions,
                label_use_eligible: label_exclusions.is_empty(),
                label_exclusions,
                in_sample: prediction_input_eligible
                    && input.isolation.stage == Some(ResearchStage::Train),
            },
        );
    }
    let mut result = ComparisonSampleCohort {
        version: COMPARISON_COHORT_VERSION.into(),
        schema_hash: schema.content_hash().into(),
        track,
        sample_id: input.isolation.interval.sample_id.clone(),
        original_isolation: input.isolation.clone(),
        original_label_hash: input.label.map(|label| label.content_hash.clone()),
        label_known,
        feature_selection_hash: content_hash(&(
            COMPARISON_COHORT_VERSION,
            schema.content_hash(),
            track,
            &input.isolation.interval.sample_id,
            input.context,
            input.cells,
        ))?,
        common_features_available,
        common_blockers,
        models,
        content_hash: String::new(),
    };
    bounded_encoding(&result, rules.maximum_sample_bytes)?;
    result.content_hash = content_hash(&(COMPARISON_COHORT_VERSION, &result))?;
    bounded_encoding(&result, rules.maximum_sample_bytes)?;
    Ok(result)
}

#[cfg(test)]
#[path = "comparison_cohorts_tests.rs"]
pub(crate) mod tests;
