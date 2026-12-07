//! Original day evidence has its own denominator, independent of candidate multiplicity.
use super::{
    comparison_feature_range::ComparisonFeatureDayReceipt,
    comparison_feature_sources::ComparisonMaterialKind, comparison_link_sources::ComparisonLinkDay,
    comparison_member_sources::ComparisonMemberDay, comparison_queries::ComparisonReadContext,
    comparison_samples::size, comparison_summary_preparation::budget, error::Result,
    research_links::ResearchLinkEvidence, research_member_evidence::ResearchMemberEvidence,
    research_queries::ResearchReadContext,
    validation_evaluation_source::ValidationEvaluationSource,
};
use crate::domain::{
    comparison_features::ComparisonFeatureContext, policy::content_hash, state_inputs::conflict,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-attribution-day-v1";

/// Values extracted from opaque material tokens; this private check alone grants no authority.
struct MaterialIdentity<'a> {
    original: &'a ResearchReadContext,
    ordinal: usize,
    candidate_day_hash: &'a str,
    context: &'a ComparisonFeatureContext,
    candidates: usize,
    content_hash: &'a str,
}
fn check_material(
    original: &ResearchReadContext,
    expected: &ComparisonFeatureDayReceipt,
    kind: ComparisonMaterialKind,
    actual: MaterialIdentity<'_>,
) -> Result<()> {
    if actual.original != original
        || actual.ordinal != expected.ordinal
        || actual.candidate_day_hash != expected.candidate_day_hash
        || actual.context != &expected.context
        || actual.candidates != expected.candidates
        || expected
            .source_material_hashes
            .get(&kind)
            .map(String::as_str)
            != Some(actual.content_hash)
    {
        return Err(conflict("validation_attribution_original_day").into());
    }
    Ok(())
}

/// Actual complete original evidence, including source limitations and confirmation ancestry.
/// Counts refer to this day's original source; candidate diagnostics are a separate projection.
/// ```compile_fail
/// let _: dx::application::validation_attribution::ValidationAttributionDay<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationAttributionDay<'a> {
    version: &'static str,
    source_hash: &'a str,
    scenario_id: &'a str,
    source_scenario_id: &'a str,
    comparison_context: &'a ComparisonReadContext,
    research_context: &'a ResearchReadContext,
    original_day: &'a ComparisonFeatureDayReceipt,
    original_links: &'a ResearchLinkEvidence,
    original_members: &'a ResearchMemberEvidence,
    #[serde(skip)]
    retained: usize,
    content_hash: String,
}
impl<'a> ValidationAttributionDay<'a> {
    pub fn bind(
        source: &'a ValidationEvaluationSource<'_>,
        links: &'a ComparisonLinkDay,
        members: &'a ComparisonMemberDay,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<Self> {
        check()?;
        let maximum = source.rules.maximum_frozen_bytes;
        let original = &source.view().original.context;
        let expected = source
            .origin
            .registration()
            .header()
            .days
            .get(links.ordinal())
            .ok_or_else(|| conflict("validation_attribution_day_ordinal"))?;
        check_material(
            original,
            expected,
            ComparisonMaterialKind::Links,
            MaterialIdentity {
                original: links.original(),
                ordinal: links.ordinal(),
                candidate_day_hash: links.candidate_day_hash(),
                context: links.context(),
                candidates: links.candidates().len(),
                content_hash: links.content_hash(),
            },
        )?;
        check_material(
            original,
            expected,
            ComparisonMaterialKind::Members,
            MaterialIdentity {
                original: members.original(),
                ordinal: members.ordinal(),
                candidate_day_hash: members.candidate_day_hash(),
                context: members.context(),
                candidates: members.candidates().len(),
                content_hash: members.content_hash(),
            },
        )?;
        // Both complete material tokens remain live; projections below borrow their evidence.
        // The caller reserves any other held pages/material, including read-port workspaces.
        let retained = budget(maximum, &[size(&(links, members), maximum)?, 8192])?;
        let held = budget(
            maximum,
            &[source.reserved, source.retained, reserved, retained],
        )?;
        check()?;
        let mut result = Self {
            version: VERSION,
            source_hash: source.content_hash(),
            scenario_id: source.scenario_id(),
            source_scenario_id: source.source_scenario_id(),
            comparison_context: &source.view().context,
            research_context: original,
            original_day: expected,
            original_links: links.evidence(),
            original_members: &members.material().evidence,
            retained,
            content_hash: String::new(),
        };
        // One bounded output encoding, rather than cloning the complete link/proof graph.
        budget(maximum, &[held, size(&result, maximum)?, 64])?;
        result.content_hash = content_hash(&(
            VERSION,
            result.source_hash,
            result.scenario_id,
            result.source_scenario_id,
            result.comparison_context,
            result.research_context,
            result.original_day,
            &result.original_links.content_hash,
            &result.original_members.content_hash,
        ))?;
        check()?;
        Ok(result)
    }
    pub fn original_day(&self) -> &ComparisonFeatureDayReceipt {
        self.original_day
    }
    pub fn original_links(&self) -> &ResearchLinkEvidence {
        self.original_links
    }
    pub fn original_members(&self) -> &ResearchMemberEvidence {
        self.original_members
    }
    pub fn source_hash(&self) -> &str {
        self.source_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Includes both borrowed material tokens; the original source and caller remain separate.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

#[cfg(test)]
#[path = "validation_attribution_tests.rs"]
mod tests;
