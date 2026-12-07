//! B6 optional member features use the whole original validation pool and verified ancestry.
pub use super::comparison_member_proof::{
    ComparisonMemberProof, ComparisonMemberVerification, verify_member_feature_source,
};
use super::{
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureContext, ComparisonFeatureCoverage,
        ComparisonFeatureDefinition, ComparisonFeatureUnit, ComparisonFeatureValue,
        ComparisonSourceReference, feature_conflict,
    },
    comparison_rules::ComparisonRules,
    episode_contract::{EpisodeObservation, EpisodeRules},
    error::Result,
    member_result::{MemberRun, MemberSummary},
    policy::content_hash,
    research_capabilities::{
        ResearchBaseline, ResearchBaselineCapability, ResearchCapabilities, ResearchCapabilityDay,
        ResearchCapabilityEvidence, ResearchFeatureFamily, derive_capabilities,
    },
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    state_numeric as n,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

pub fn member_feature_definitions() -> Vec<ComparisonFeatureDefinition> {
    vec![ComparisonFeatureDefinition {
        key: "member_independent_fraction".into(),
        family: ResearchFeatureFamily::ValidatedMembers,
        unit: ComparisonFeatureUnit::Fraction,
        formula: "independent_members_over_complete_original_validation_pool_v1".into(),
        known_absence_encoding: None,
        not_applicable_encoding: None,
    }]
}

/// Construct once from the complete original matrix, never from a row's available columns.
#[derive(Clone, Debug, Serialize)]
pub struct ComparisonMemberSchema {
    original_capabilities_hash: String,
    original_b6: ResearchBaselineCapability,
    days: Vec<ResearchCapabilityDay>,
    definitions: Vec<ComparisonFeatureDefinition>,
    content_hash: String,
}
impl ComparisonMemberSchema {
    pub fn definitions(&self) -> &[ComparisonFeatureDefinition] {
        &self.definitions
    }
    pub fn original_b6(&self) -> &ResearchBaselineCapability {
        &self.original_b6
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

pub fn member_feature_schema(
    original: &ResearchCapabilities,
    rules: &ComparisonRules,
) -> Result<ComparisonMemberSchema> {
    rules.validate()?;
    bounded_encoding(original, rules.maximum_frozen_bytes)?;
    let recomputed = derive_capabilities(
        original.sources.clone(),
        &original.response,
        &original.random_seed,
        &ResearchRules::baseline(),
    )?;
    if original != &recomputed {
        return Err(feature_conflict("comparison_member_capability_matrix"));
    }
    let b6 = &original.baselines[&ResearchBaseline::B6];
    let included = b6
        .actual_feature_families
        .contains(&ResearchFeatureFamily::ValidatedMembers);
    let definitions = if included {
        member_feature_definitions()
    } else {
        vec![]
    };
    let mut schema = ComparisonMemberSchema {
        original_capabilities_hash: original.content_hash.clone(),
        original_b6: b6.clone(),
        days: original.sources.clone(),
        definitions,
        content_hash: String::new(),
    };
    schema.content_hash = content_hash(&("comparison-member-schema-v1", &schema))?;
    bounded_encoding(&schema, rules.maximum_frozen_bytes)?;
    Ok(schema)
}

pub struct ComparisonMemberSelection<'a> {
    /// Selected by the original history source. No latest or other-theme fallback.
    pub run: &'a MemberRun,
    pub proof: &'a ComparisonMemberProof,
    pub source: &'a str,
}
pub struct ComparisonMemberInput<'a> {
    pub context: &'a ComparisonFeatureContext,
    pub observation: &'a EpisodeObservation,
    pub selected: Option<ComparisonMemberSelection<'a>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonMemberCounts {
    pub original_pool: usize,
    pub independently_confirmed: usize,
    pub independently_failed: usize,
    pub unknown: usize,
    pub response_passed: usize,
    pub response_failed: usize,
    pub response_unknown: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonMemberAudit {
    pub run_id: Uuid,
    pub original_root_hash: String,
    pub original_rows_hash: String,
    pub proof_hash: String,
    pub material_hash: String,
    pub latest_supplied_receipt: Option<chrono::DateTime<chrono::Utc>>,
    pub original_summary: MemberSummary,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonMemberFeatures {
    pub schema_hash: String,
    pub observation_hash: String,
    pub original_observation_members: usize,
    pub selected: Option<ComparisonMemberAudit>,
    pub counts: ComparisonMemberCounts,
    pub coverage: ComparisonFeatureCoverage,
    pub cells: Vec<ComparisonFeatureCell>,
    pub limitations: Vec<String>,
    pub content_hash: String,
}

pub fn member_features(
    schema: &ComparisonMemberSchema,
    input: ComparisonMemberInput<'_>,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<ComparisonMemberFeatures> {
    rules.validate()?;
    input.context.validate()?;
    input.observation.validate(&EpisodeRules::baseline())?;
    bounded_encoding(&(input.observation, inventory), rules.maximum_batch_bytes)?;
    let day = schema
        .days
        .iter()
        .find(|d| d.as_of == input.context.trigger_at)
        .ok_or_else(|| feature_conflict("comparison_member_source_day"))?;
    if input.context.mode != day.mode
        || input.context.provenance != day.provenance
        || input.observation.provenance != day.provenance
    {
        return Err(feature_conflict("comparison_member_context"));
    }
    let available = matches!(
        day.families[&ResearchFeatureFamily::ValidatedMembers],
        ResearchCapabilityEvidence::Available { .. }
    );
    let mut counts = ComparisonMemberCounts::default();
    let mut coverage = ComparisonFeatureCoverage {
        covered: 0,
        expected: None,
    };
    let mut references = Vec::new();
    let mut audit = None;
    let mut missing = Some("no_selected_member_validation_run");
    if let Some(selected) = input.selected {
        let run = selected.run;
        let proof = selected.proof.independence();
        if content_hash(run)? != selected.proof.run_hash()
            || run.context.as_of != input.context.trigger_at
            || run.context.mode != input.context.mode
            || run.frozen_context.origin != input.observation.origin
        {
            return Err(feature_conflict("comparison_member_selection"));
        }
        let source = inventory
            .get(selected.source)
            .ok_or_else(|| feature_conflict("comparison_member_reference"))?;
        source.validate_for(input.context)?;
        if source.fingerprint()? != selected.source
            || source.family != ResearchFeatureFamily::ValidatedMembers
            || source.source_as_of != run.context.as_of
            || source
                .known_at
                .at()
                .is_some_and(|at| at < run.context.as_of)
            || source.root_hash != run.prepared_hash
            || source.content_hash != selected.proof.material_hash()
            || selected
                .proof
                .latest_supplied_receipt()
                .is_some_and(|at| at > source.received_at)
        {
            return Err(feature_conflict("comparison_member_reference"));
        }
        references.push(selected.source.to_owned());
        counts.original_pool = proof.members.len();
        for member in &proof.members {
            match member.independently_confirmed {
                Some(true) => counts.independently_confirmed += 1,
                Some(false) => counts.independently_failed += 1,
                None => counts.unknown += 1,
            }
            match member.independent_response_passed {
                Some(true) => counts.response_passed += 1,
                Some(false) => counts.response_failed += 1,
                None => counts.response_unknown += 1,
            }
        }
        if !available
            && (counts.independently_confirmed > 0
                || counts.response_passed > 0
                || counts.response_failed > 0)
        {
            return Err(feature_conflict("comparison_member_original_capability"));
        }
        coverage = ComparisonFeatureCoverage {
            covered: counts.original_pool - counts.unknown,
            expected: Some(counts.original_pool),
        };
        missing = if source.known_at.at().is_none() {
            Some("member_source_time_unknown")
        } else if !available {
            Some("original_member_capability_unavailable")
        } else if counts.original_pool == 0 {
            Some("original_member_pool_empty")
        } else if counts.unknown > 0 {
            Some("original_member_independence_incomplete")
        } else {
            None
        };
        audit = Some(ComparisonMemberAudit {
            run_id: run.id,
            original_root_hash: run.prepared_hash.clone(),
            original_rows_hash: selected.proof.rows_hash().to_owned(),
            proof_hash: proof.content_hash.clone(),
            material_hash: selected.proof.material_hash().into(),
            latest_supplied_receipt: selected.proof.latest_supplied_receipt(),
            original_summary: run.summary.clone().expect("verified original summary"),
        });
    }
    let mut cells = Vec::new();
    for definition in schema.definitions() {
        let value = if let Some(reason) = missing {
            ComparisonFeatureValue::Missing {
                reason: reason.into(),
            }
        } else {
            ComparisonFeatureValue::Observed {
                value: n::store(n::divide(
                    Decimal::from(counts.independently_confirmed),
                    Decimal::from(counts.original_pool),
                )?),
            }
        };
        let cell = ComparisonFeatureCell {
            key: definition.key.clone(),
            value,
            coverage: coverage.clone(),
            sources: references.clone(),
        };
        cell.validate(definition, inventory, input.context, rules)?;
        cells.push(cell);
    }
    let mut out = ComparisonMemberFeatures {
        schema_hash: schema.content_hash.clone(),
        observation_hash: content_hash(input.observation)?,
        original_observation_members: input.observation.members.len(),
        selected: audit,
        counts,
        coverage,
        cells,
        limitations: vec![
            "denominator_is_full_original_member_validation_pool_not_current_discovery".into(),
            "current_members_do_not_backfill_an_earlier_frozen_state_pool".into(),
            "independent_confirmation_is_not_causality_or_predictive_validity".into(),
            "original_b6_capability_and_required_state_ancestry_unchanged".into(),
        ],
        content_hash: String::new(),
    };
    bounded_encoding(&out, rules.maximum_sample_bytes)?;
    out.content_hash = content_hash(&("comparison-member-features-v1", &out))?;
    bounded_encoding(&out, rules.maximum_sample_bytes)?;
    Ok(out)
}

#[cfg(test)]
#[path = "comparison_member_features_tests.rs"]
pub(crate) mod tests;
