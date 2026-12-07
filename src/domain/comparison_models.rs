//! Fixed baseline subsets of one complete inventory, independent of row availability.
use super::{
    comparison_concept_features::concept_feature_definitions,
    comparison_features::{
        COMPARISON_FEATURE_VERSION, ComparisonFeatureDefinition, feature_conflict,
        validate_feature_definitions, validate_model_feature_definitions,
    },
    comparison_group_features::group_feature_definitions,
    comparison_link_features::link_feature_definitions,
    comparison_market_features::market_feature_definitions,
    comparison_member_features::member_feature_definitions,
    comparison_news_features::news_feature_definitions,
    comparison_price_features::price_feature_definitions,
    comparison_rules::ComparisonRules,
    comparison_state_features::state_feature_definitions,
    error::{DomainError, Result},
    policy::content_hash,
    research_capabilities::{
        ResearchBaseline, ResearchBaselineCapability, ResearchCapabilities,
        ResearchCapabilityEvidence, ResearchFeatureFamily, derive_capabilities,
    },
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
};
use serde::Serialize;
use std::collections::BTreeMap;

pub const COMPARISON_MODEL_VERSION: &str = "m4-baseline-model-fields-v1";

/// The original capability describes source support, never fitted or predictive validity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonModelDefinition {
    original_capability: ResearchBaselineCapability,
    columns: Vec<usize>,
    definitions: Vec<ComparisonFeatureDefinition>,
}
impl ComparisonModelDefinition {
    pub fn capability(&self) -> &ResearchBaselineCapability {
        &self.original_capability
    }
    pub fn columns(&self) -> &[usize] {
        &self.columns
    }
    pub fn definitions(&self) -> &[ComparisonFeatureDefinition] {
        &self.definitions
    }
}

/// Reconstruct from the verified original matrix, not from a serialized claim or sample row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonModelSchema {
    version: String,
    original_capabilities_hash: String,
    rules_hash: String,
    feature_version: String,
    definitions: Vec<ComparisonFeatureDefinition>,
    feature_schema_hash: String,
    models: BTreeMap<ResearchBaseline, ComparisonModelDefinition>,
    content_hash: String,
}
impl ComparisonModelSchema {
    pub fn model_fields_version(&self) -> &str {
        &self.version
    }
    pub fn feature_version(&self) -> &str {
        &self.feature_version
    }
    pub fn original_capabilities_hash(&self) -> &str {
        &self.original_capabilities_hash
    }
    pub fn definitions(&self) -> &[ComparisonFeatureDefinition] {
        &self.definitions
    }
    pub fn feature_schema_hash(&self) -> &str {
        &self.feature_schema_hash
    }
    pub fn model(&self, baseline: ResearchBaseline) -> &ComparisonModelDefinition {
        &self.models[&baseline]
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }

    /// Shape-valid caller fields do not authorize altered formulas, encodings or ordering.
    pub fn validate_inventory(&self, definitions: &[ComparisonFeatureDefinition]) -> Result<()> {
        if definitions != self.definitions {
            return Err(feature_conflict("comparison_model_inventory"));
        }
        Ok(())
    }
    pub fn validate_model_fields(
        &self,
        baseline: ResearchBaseline,
        definitions: &[ComparisonFeatureDefinition],
    ) -> Result<()> {
        if definitions != self.model(baseline).definitions {
            return Err(feature_conflict("comparison_model_fields"));
        }
        Ok(())
    }
}

fn selected(baseline: ResearchBaseline, family: ResearchFeatureFamily) -> bool {
    use ResearchBaseline::*;
    use ResearchFeatureFamily::*;
    if baseline == B0 {
        return false;
    }
    match family {
        PriceHistory | TurnoverHistory => true,
        MarketProxy => baseline != B1,
        HistoricalConcept => baseline == B3,
        News => matches!(baseline, B4 | B6),
        AbnormalGroups => matches!(baseline, B5 | B6),
        DynamicLinks | ValidatedMembers | States => baseline == B6,
        HistoricalIndustry | HistoricalStyle => false, // No registered fields in this version.
    }
}

pub fn comparison_model_schema(
    original: &ResearchCapabilities,
    rules: &ComparisonRules,
) -> Result<ComparisonModelSchema> {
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
        return Err(feature_conflict("comparison_model_capability_matrix"));
    }
    // Even partial evidence would change original actual names. Never silently omit factors
    // while inheriting a name that claims them; a future implementation must register columns.
    if original.sources.iter().any(|day| {
        [
            ResearchFeatureFamily::HistoricalIndustry,
            ResearchFeatureFamily::HistoricalStyle,
        ]
        .iter()
        .any(|family| {
            matches!(
                day.families[family],
                ResearchCapabilityEvidence::Available { .. }
            )
        })
    }) {
        return Err(DomainError::new(
            "capability_missing",
            "comparison_model_factor_definitions",
            "historical industry/style columns require a new registered model version",
        ));
    }
    let include_members = original.baselines[&ResearchBaseline::B6]
        .actual_feature_families
        .contains(&ResearchFeatureFamily::ValidatedMembers);
    let definitions: Vec<_> = [
        price_feature_definitions(),
        market_feature_definitions(),
        concept_feature_definitions(),
        news_feature_definitions(),
        group_feature_definitions(),
        link_feature_definitions(),
        if include_members {
            member_feature_definitions()
        } else {
            vec![]
        },
        state_feature_definitions(),
    ]
    .into_iter()
    .flatten()
    .collect();
    validate_feature_definitions(&definitions, rules)?;
    let mut models = BTreeMap::new();
    for baseline in ResearchBaseline::ALL {
        let columns: Vec<_> = definitions
            .iter()
            .enumerate()
            .filter_map(|(index, field)| selected(baseline, field.family).then_some(index))
            .collect();
        let fields: Vec<_> = columns.iter().map(|&i| definitions[i].clone()).collect();
        validate_model_feature_definitions(&fields, rules)?;
        models.insert(
            baseline,
            ComparisonModelDefinition {
                original_capability: original.baselines[&baseline].clone(),
                columns,
                definitions: fields,
            },
        );
    }
    let mut schema = ComparisonModelSchema {
        version: COMPARISON_MODEL_VERSION.into(),
        original_capabilities_hash: original.content_hash.clone(),
        rules_hash: rules.content_hash()?,
        feature_version: COMPARISON_FEATURE_VERSION.into(),
        feature_schema_hash: content_hash(&(COMPARISON_FEATURE_VERSION, &definitions))?,
        definitions,
        models,
        content_hash: String::new(),
    };
    bounded_encoding(&schema, rules.maximum_frozen_bytes)?;
    schema.content_hash = content_hash(&(COMPARISON_MODEL_VERSION, &schema))?;
    bounded_encoding(&schema, rules.maximum_frozen_bytes)?;
    Ok(schema)
}

#[cfg(test)]
#[path = "comparison_models_tests.rs"]
mod tests;
