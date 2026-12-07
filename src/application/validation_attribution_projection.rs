//! Candidate diagnostics from an actual evaluation page and one verified original day.
use super::{
    comparison_link_sources::{ComparisonLinkCandidate, ComparisonLinkDay},
    comparison_member_sources::ComparisonMemberDay,
    comparison_samples::{ComparisonSampleBinding, size},
    comparison_summary_preparation::budget,
    error::Result,
    research_members::ResearchMemberRun,
    validation_attribution::ValidationAttributionDay,
    validation_cohorts::{ValidationEvaluationPurpose, ValidationEvaluationScope},
    validation_evaluation_pages::ValidationEvaluationPage,
    validation_evaluation_source::ValidationEvaluationSource,
};
use crate::domain::{
    comparison_features::ComparisonFeatureContext,
    comparison_link_features::{ComparisonLinkFeatures, PreparedLinkWindow},
    comparison_member_features::{
        ComparisonMemberFeatures, ComparisonMemberInput, ComparisonMemberSelection, member_features,
    },
    policy::content_hash,
    state_inputs::conflict,
    validation_attribution::{AttributionMemberRates, attribution_member_rates},
};
use serde::Serialize;
use std::{borrow::Cow, collections::BTreeMap};

#[path = "validation_attribution_index.rs"]
mod index;
use index::{CandidateEntry, candidate_index, selected_runs};

const VERSION: &str = "m4-validation-attribution-candidate-v1";

pub struct ValidationAttributionProjector<'s, 'a> {
    source: &'s ValidationEvaluationSource<'a>,
    day: ValidationAttributionDay<'s>,
    members: &'s ComparisonMemberDay,
    links: Option<PreparedLinkWindow<'s>>,
    candidates: BTreeMap<&'s str, CandidateEntry<'s>>,
    selected: BTreeMap<String, &'s ResearchMemberRun>,
    retained: usize,
    held: usize,
    workspace: usize,
}

/// One checked page owner; a standalone, caller-bound evaluation row is not physical authority.
pub struct ValidationAttributionPage<'p, 's, 'a> {
    projector: &'p ValidationAttributionProjector<'s, 'a>,
    page: &'p ValidationEvaluationPage,
    held: usize,
}

/// Complete diagnostic, including unknowns; no new prediction or causality qualification.
/// ```compile_fail
/// let _: dx::application::validation_attribution_projection::ValidationAttributionRow<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationAttributionRow<'a> {
    version: &'static str,
    source_hash: Cow<'a, str>,
    original_page_hash: Cow<'a, str>,
    original_row_hash: Cow<'a, str>,
    original_day_hash: Cow<'a, str>,
    original: Cow<'a, ComparisonSampleBinding>,
    purpose: ValidationEvaluationPurpose,
    scope: ValidationEvaluationScope,
    links: ComparisonLinkFeatures,
    members: ComparisonMemberFeatures,
    member_rates: AttributionMemberRates,
    content_hash: String,
}

fn check_candidate(
    original: &ComparisonSampleBinding,
    context: &ComparisonFeatureContext,
    entry: &CandidateEntry<'_>,
) -> Result<()> {
    let candidate = entry.candidate;
    if original.sample_id != candidate.sample_id
        || original.snapshot_id != candidate.snapshot_id
        || original.context != *context
        || original.member_count != candidate.observation.members.len()
        || original.members_hash != entry.members_hash
        || original.population_member != candidate.population_member
    {
        return Err(conflict("validation_attribution_candidate").into());
    }
    Ok(())
}

impl<'s, 'a> ValidationAttributionProjector<'s, 'a> {
    pub fn new(
        source: &'s ValidationEvaluationSource<'a>,
        links: &'s ComparisonLinkDay,
        members: &'s ComparisonMemberDay,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<Self> {
        let day = ValidationAttributionDay::bind(source, links, members, reserved, check)?;
        let rules = &source.origin.registration().request().rules;
        let maximum = source.rules.maximum_frozen_bytes;
        // Original projection hashes may encode a complete matching window. Reserve its
        // material size as well as both bounded feature results, not just the small outputs.
        let base = budget(
            maximum,
            &[
                source.reserved,
                source.retained,
                reserved,
                day.retained_bytes(),
                16384,
            ],
        )?;
        let workspace = budget(
            maximum,
            &[
                day.retained_bytes(),
                rules.maximum_sample_bytes,
                rules.maximum_sample_bytes,
            ],
        )?;
        let remaining = maximum - budget(maximum, &[base, workspace])?;
        let prepared = if links.candidates().is_empty() {
            None
        } else {
            Some(PreparedLinkWindow::prepare_checked(
                links.context(),
                links.window(),
                links.sources(),
                rules,
                remaining,
                check,
            )?)
        };
        let memo_bytes = prepared
            .as_ref()
            .map_or(0, PreparedLinkWindow::retained_bytes);
        let mut index_bytes = memo_bytes;
        let candidates = candidate_index(
            links.candidates(),
            members.candidates(),
            &mut index_bytes,
            remaining,
            check,
        )?;
        let selected = selected_runs(
            &members.material().inventory,
            &mut index_bytes,
            remaining,
            check,
        )?;
        let retained = budget(maximum, &[day.retained_bytes(), index_bytes, 16384])?;
        let held = budget(
            maximum,
            &[source.reserved, source.retained, reserved, retained],
        )?;
        check()?;
        Ok(Self {
            source,
            day,
            members,
            links: prepared,
            candidates,
            selected,
            retained,
            held,
            workspace,
        })
    }
    pub fn original_day(&self) -> &ValidationAttributionDay<'s> {
        &self.day
    }
    /// Borrowed original materials and owned indexes; source and caller space remain separate.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    pub fn bind_page<'p>(
        &'p self,
        page: &'p ValidationEvaluationPage,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<ValidationAttributionPage<'p, 's, 'a>> {
        check()?;
        if page.source_hash() != self.source.content_hash() {
            return Err(conflict("validation_attribution_page_source").into());
        }
        let maximum = self.source.rules.maximum_frozen_bytes;
        let held = budget(maximum, &[self.held, reserved, size(page, maximum)?])?;
        check()?;
        Ok(ValidationAttributionPage {
            projector: self,
            page,
            held,
        })
    }
}

impl<'p> ValidationAttributionPage<'p, '_, '_> {
    pub fn project(
        &self,
        index: usize,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<ValidationAttributionRow<'p>> {
        check()?;
        let owner = self.projector;
        let row = self
            .page
            .rows()
            .get(index)
            .ok_or_else(|| conflict("validation_attribution_page_index"))?;
        let original = row.original();
        let candidate = owner
            .candidates
            .get(original.sample_id.as_str())
            .ok_or_else(|| conflict("validation_attribution_candidate_day"))?;
        check_candidate(original, &owner.day.original_day().context, candidate)?;
        let maximum = owner.source.rules.maximum_frozen_bytes;
        let rules = &owner.source.origin.registration().request().rules;
        let held = budget(maximum, &[self.held, reserved, 16384])?;
        budget(maximum, &[held, owner.workspace])?;
        let links = owner
            .links
            .as_ref()
            .ok_or_else(|| conflict("validation_attribution_empty_day"))?
            .features(&candidate.candidate.observation)?;
        check()?;
        let selected = owner
            .selected
            .get(&candidate.candidate.observation.origin.theme_id()?)
            .map(|item| {
                let proof = owner
                    .members
                    .proofs()
                    .get(&item.run.id)
                    .ok_or_else(|| conflict("validation_attribution_member_proof"))?;
                let source = owner
                    .members
                    .source_by_run()
                    .get(&item.run.id)
                    .ok_or_else(|| conflict("validation_attribution_member_source"))?;
                Ok::<_, super::error::AppError>(ComparisonMemberSelection {
                    run: &item.run,
                    proof,
                    source,
                })
            })
            .transpose()?;
        let members = member_features(
            owner.members.schema(),
            ComparisonMemberInput {
                context: &owner.day.original_day().context,
                observation: &candidate.candidate.observation,
                selected,
            },
            owner.members.sources(),
            rules,
        )?;
        if links.observation_hash != candidate.observation_hash
            || members.observation_hash != candidate.observation_hash
        {
            return Err(conflict("validation_attribution_observation").into());
        }
        let member_rates = attribution_member_rates(&members.counts, members.selected.is_some())?;
        let mut result = ValidationAttributionRow {
            version: VERSION,
            source_hash: Cow::Borrowed(owner.source.content_hash()),
            original_page_hash: Cow::Borrowed(self.page.content_hash()),
            original_row_hash: Cow::Borrowed(row.content_hash()),
            original_day_hash: Cow::Borrowed(owner.day.content_hash()),
            original: Cow::Borrowed(original),
            purpose: ValidationEvaluationPurpose::from_stage(original.isolation.stage),
            scope: row.selection().track.into(),
            links,
            members,
            member_rates,
            content_hash: String::new(),
        };
        let output_bytes = size(&result, maximum)?;
        // Output and one encoding coexist with both original computations and the current page.
        budget(maximum, &[held, output_bytes, output_bytes, 128])?;
        result.content_hash = content_hash(&(
            VERSION,
            &result.source_hash,
            &result.original_page_hash,
            &result.original_row_hash,
            &result.original_day_hash,
            result.purpose,
            result.scope,
            &result.links.content_hash,
            &result.members.content_hash,
            &result.member_rates,
        ))?;
        check()?;
        Ok(result)
    }
}
impl ValidationAttributionRow<'_> {
    /// The page assembler admits this small row copy before releasing the complete day graph.
    /// Cow serialization preserves the original borrowed row's exact body and hash.
    pub(super) fn into_owned(self) -> ValidationAttributionRow<'static> {
        ValidationAttributionRow {
            version: self.version,
            source_hash: Cow::Owned(self.source_hash.into_owned()),
            original_page_hash: Cow::Owned(self.original_page_hash.into_owned()),
            original_row_hash: Cow::Owned(self.original_row_hash.into_owned()),
            original_day_hash: Cow::Owned(self.original_day_hash.into_owned()),
            original: Cow::Owned(self.original.into_owned()),
            purpose: self.purpose,
            scope: self.scope,
            links: self.links,
            members: self.members,
            member_rates: self.member_rates,
            content_hash: self.content_hash,
        }
    }
    pub fn original(&self) -> &ComparisonSampleBinding {
        &self.original
    }
    pub fn purpose(&self) -> ValidationEvaluationPurpose {
        self.purpose
    }
    pub fn scope(&self) -> ValidationEvaluationScope {
        self.scope
    }
    pub fn links(&self) -> &ComparisonLinkFeatures {
        &self.links
    }
    pub fn members(&self) -> &ComparisonMemberFeatures {
        &self.members
    }
    pub fn member_rates(&self) -> &AttributionMemberRates {
        &self.member_rates
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

#[cfg(test)]
#[path = "validation_attribution_projection_tests.rs"]
mod tests;
