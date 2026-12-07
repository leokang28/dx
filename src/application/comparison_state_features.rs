//! B6 state features require an original-source proof, independent of optional current members.
pub use super::comparison_state_proof::{
    ComparisonStateProof, ComparisonStateVerification, verify_state_feature_source,
};
use crate::domain::{
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureContext, ComparisonFeatureCoverage,
        ComparisonFeatureDefinition, ComparisonFeatureValue, ComparisonSourceReference,
    },
    comparison_rules::ComparisonRules,
    comparison_state_features::{StateCellInput, project_state_cells, state_feature_definitions},
    episode_contract::{EpisodeRules, EpisodeSnapshot},
    error::Result,
    policy::content_hash,
    research_capabilities::{
        ResearchCapabilities, ResearchCapabilityDay, ResearchCapabilityEvidence,
        ResearchFeatureFamily, derive_capabilities,
    },
    research_rules::ResearchRules,
    research_state_qualification::{ResearchStateRunEvidence, informative_metric},
    state_inputs::{bounded_encoding, conflict},
    state_tracking::StateSnapshot,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize)]
pub struct ComparisonStateSchema {
    original_capabilities_hash: String,
    days: Vec<ResearchCapabilityDay>,
    definitions: Vec<ComparisonFeatureDefinition>,
    content_hash: String,
}
impl ComparisonStateSchema {
    pub fn definitions(&self) -> &[ComparisonFeatureDefinition] {
        &self.definitions
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}
pub fn state_feature_schema(
    original: &ResearchCapabilities,
    rules: &ComparisonRules,
) -> Result<ComparisonStateSchema> {
    rules.validate()?;
    bounded_encoding(original, rules.maximum_frozen_bytes)?;
    if original
        != &derive_capabilities(
            original.sources.clone(),
            &original.response,
            &original.random_seed,
            &ResearchRules::baseline(),
        )?
    {
        return Err(conflict("comparison_state_capability_matrix"));
    }
    let mut schema = ComparisonStateSchema {
        original_capabilities_hash: original.content_hash.clone(),
        days: original.sources.clone(),
        definitions: state_feature_definitions(),
        content_hash: String::new(),
    };
    schema.content_hash = content_hash(&("comparison-state-schema-v1", &schema))?;
    bounded_encoding(&schema, rules.maximum_frozen_bytes)?;
    Ok(schema)
}

pub struct ComparisonStateSelection<'a> {
    pub proof: &'a ComparisonStateProof,
    pub source: &'a str,
}
pub struct ComparisonStateInput<'a> {
    pub context: &'a ComparisonFeatureContext,
    pub candidate: &'a EpisodeSnapshot,
    pub selected: Option<ComparisonStateSelection<'a>>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonStateAudit {
    pub run_id: Uuid,
    pub original_run_hash: String,
    pub original_input_hash: String,
    pub original_build: String,
    pub original_rule_version: String,
    pub window_start: DateTime<Utc>,
    pub window_sessions: usize,
    pub result_hash: String,
    pub material_hash: String,
    pub latest_supplied_receipt: Option<DateTime<Utc>>,
    /// All original metrics, counts, status and evidence remain available, including unused columns.
    pub snapshot: StateSnapshot,
    pub qualification: ResearchStateRunEvidence,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonStateFeatures {
    pub schema_hash: String,
    pub candidate_hash: String,
    pub original_observation_members: usize,
    pub selected: Option<ComparisonStateAudit>,
    pub cells: Vec<ComparisonFeatureCell>,
    pub limitations: Vec<String>,
    pub content_hash: String,
}

pub fn state_features(
    schema: &ComparisonStateSchema,
    input: ComparisonStateInput<'_>,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ComparisonStateFeatures> {
    rules.validate()?;
    input.context.validate()?;
    input.candidate.validate(&EpisodeRules::baseline())?;
    bounded_encoding(&(input.candidate, inventory), rules.maximum_batch_bytes)?;
    let day = schema
        .days
        .iter()
        .find(|d| d.as_of == input.context.trigger_at)
        .ok_or_else(|| conflict("comparison_state_source_day"))?;
    if day.mode != input.context.mode
        || day.provenance != input.context.provenance
        || input.candidate.context.as_of != input.context.trigger_at
        || input.candidate.context.mode != day.mode
        || input.candidate.observation.provenance != day.provenance
    {
        return Err(conflict("comparison_state_context"));
    }
    let available = matches!(
        day.families[&ResearchFeatureFamily::States],
        ResearchCapabilityEvidence::Available { .. }
    );
    let mut audit = None;
    let cells = if let Some(selected) = input.selected {
        let proof = selected.proof;
        let candidate = proof
            .candidate
            .as_ref()
            .ok_or_else(|| conflict("comparison_state_candidate"))?;
        if proof.snapshot.frame.as_of != input.context.trigger_at
            || proof.snapshot.mode != input.context.mode
            || proof.snapshot.provenance != input.context.provenance
            || proof.snapshot.episode_id != input.candidate.episode_id
            || content_hash(candidate)? != content_hash(input.candidate)?
        {
            return Err(conflict("comparison_state_candidate"));
        }
        let source = inventory
            .get(selected.source)
            .ok_or_else(|| conflict("comparison_state_reference"))?;
        source.validate_for(input.context)?;
        if source.fingerprint()? != selected.source
            || source.family != ResearchFeatureFamily::States
            || source.source_as_of != proof.snapshot.frame.as_of
            || source
                .known_at
                .at()
                .is_some_and(|at| at < proof.snapshot.frame.as_of)
            || source.root_hash != proof.result_hash
            || source.content_hash != proof.material_hash
            || proof
                .latest_supplied_receipt
                .is_some_and(|at| at > source.received_at)
        {
            return Err(conflict("comparison_state_reference"));
        }
        if !available
            && proof
                .qualification
                .qualified_metrics
                .iter()
                .any(|m| informative_metric(*m))
        {
            return Err(conflict("comparison_state_original_capability"));
        }
        let missing = if source.known_at.at().is_none() {
            Some("state_source_time_unknown")
        } else if !available {
            Some("original_state_capability_unavailable")
        } else {
            None
        };
        let cells = project_state_cells(
            StateCellInput {
                snapshot: &proof.snapshot,
                qualification: &proof.qualification,
                missing,
                source: selected.source,
            },
            input.context,
            inventory,
            rules,
        )?;
        audit = Some(ComparisonStateAudit {
            run_id: proof.run_id,
            original_run_hash: proof.original_run_hash.clone(),
            original_input_hash: proof.original_input_hash.clone(),
            original_build: proof.original_build.clone(),
            original_rule_version: proof.original_rule_version.clone(),
            window_start: proof.window_start,
            window_sessions: proof.window_sessions,
            result_hash: proof.result_hash.clone(),
            material_hash: proof.material_hash.clone(),
            latest_supplied_receipt: proof.latest_supplied_receipt,
            snapshot: proof.snapshot.clone(),
            qualification: proof.qualification.clone(),
        });
        cells
    } else {
        let mut cells = Vec::with_capacity(schema.definitions.len());
        for def in &schema.definitions {
            let cell = ComparisonFeatureCell {
                key: def.key.clone(),
                value: ComparisonFeatureValue::Missing {
                    reason: "no_selected_original_state_run".into(),
                },
                coverage: ComparisonFeatureCoverage {
                    covered: 0,
                    expected: None,
                },
                sources: vec![],
            };
            cell.validate(def, inventory, input.context, rules)?;
            cells.push(cell);
        }
        cells
    };
    let mut result = ComparisonStateFeatures {
        schema_hash: schema.content_hash.clone(),
        candidate_hash: content_hash(input.candidate)?,
        original_observation_members: input.candidate.observation.members.len(),
        selected: audit,
        cells,
        limitations: vec![
            "fixed_state_pool_is_distinct_from_current_candidate_members".into(),
            "source_qualified_continuous_metrics_do_not_grant_state_label_qualification".into(),
            "original_state_status_and_all_metrics_retained_without_predictive_validation".into(),
        ],
        content_hash: String::new(),
    };
    bounded_encoding(&result, rules.maximum_sample_bytes)?;
    result.content_hash = content_hash(&("comparison-state-features-v1", &result))?;
    bounded_encoding(&result, rules.maximum_sample_bytes)?;
    Ok(result)
}

#[cfg(test)]
#[path = "comparison_state_features_tests.rs"]
mod tests;
