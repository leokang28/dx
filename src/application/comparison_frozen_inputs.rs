//! Actual-source preparation and untrusted, page-oriented storage records.
use super::{
    comparison_cohorts::ComparisonCohortSummary,
    comparison_feature_range::{ComparisonFeatureDayReceipt, ComparisonFeatureRange},
    comparison_feature_sources::ComparisonMaterialKind,
    comparison_request::ComparisonRequest,
    comparison_samples::size,
    comparison_work_plan::{ComparisonWorkPlan, ComparisonWorkPlanRecord},
    error::Result,
    research_queries::ResearchView,
};
use crate::domain::{
    comparison_features::{
        ComparisonFeatureContext, ComparisonFeatureDefinition, ComparisonSourceReference,
    },
    comparison_models::{ComparisonModelSchema, comparison_model_schema},
    comparison_rules::ComparisonRules,
    episode_contract::digest,
    policy::content_hash,
    research_capabilities::ResearchBaseline,
    state_inputs::conflict,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[path = "comparison_frozen_pages.rs"]
mod pages;
pub use pages::{ComparisonFrozenPage, ComparisonFrozenProgress, ValidatedComparisonPage};

pub const COMPARISON_FROZEN_VERSION: &str = "m4-comparison-frozen-input-v1";

/// Storage data, not a new source-reading authority. Restore requires the stored root and origin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonFrozenHeader {
    pub(crate) version: String,
    pub(crate) original: ResearchView,
    pub(crate) definitions: Vec<ComparisonFeatureDefinition>,
    pub(crate) sources: BTreeMap<String, ComparisonSourceReference>,
    pub(crate) cohort_summary: ComparisonCohortSummary,
    pub(crate) days: Vec<ComparisonFeatureDayReceipt>,
    pub(crate) plan: ComparisonWorkPlanRecord,
    pub(crate) content_hash: String,
}

/// First registration can only consume a preparation produced from the actual source range.
///
/// ```compile_fail
/// let _: dx::application::comparison_frozen_inputs::PreparedComparison =
///     serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct PreparedComparison {
    header: ComparisonFrozenHeader,
    pages: Vec<ComparisonFrozenPage>,
}
impl PreparedComparison {
    pub fn new(
        request: &ComparisonRequest,
        original: ResearchView,
        range: ComparisonFeatureRange,
        build: &str,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Self> {
        check()?;
        request.validate_original(&original)?;
        let maximum = request.rules.maximum_frozen_bytes;
        let reserved = size(&(request, &original), maximum)? + 3;
        let plan = ComparisonWorkPlan::new_reserved(request, &range, build, reserved, check)?;
        let parts = range.into_frozen_parts();
        let mut header = ComparisonFrozenHeader {
            version: COMPARISON_FROZEN_VERSION.into(),
            original,
            definitions: parts.features.definitions,
            sources: parts.features.sources,
            cohort_summary: parts.cohorts.summary,
            days: parts.days,
            plan: plan.into(),
            content_hash: "0".repeat(64),
        };
        // Consume actual rows without retaining a second complete numeric ledger.
        let mut features = parts.features.samples.into_iter();
        let mut cohorts = parts.cohorts.samples.into_iter();
        let held = size(&(&header, features.as_slice(), cohorts.as_slice()), maximum)?;
        let temporary = maximum.checked_sub(held + 3).ok_or_else(capacity)?;
        header.plan.validate(&request.rules, temporary, check)?;
        header.content_hash = header.fingerprint()?;
        let empty: Vec<_> = header
            .plan
            .input_pages
            .iter()
            .map(|p| ComparisonFrozenPage {
                version: COMPARISON_FROZEN_VERSION.into(),
                header_hash: header.content_hash.clone(),
                ordinal: p.ordinal,
                original_page_hash: header.original.batches[p.ordinal].plan.content_hash.clone(),
                features: vec![],
                cohorts: vec![],
                content_hash: "0".repeat(64),
            })
            .collect();
        // Reserve every page envelope up front. Splitting arrays removes commas;
        // 16 extra bytes conservatively cover the temporary iterator/current-page wrappers.
        size(
            &(&header, features.as_slice(), cohorts.as_slice(), &empty),
            maximum.saturating_sub(16),
        )?;
        let mut result = Self {
            header,
            pages: Vec::with_capacity(empty.len()),
        };
        for mut page in empty {
            check()?;
            let count = result.header.plan.input_pages[page.ordinal].samples;
            page.features = features.by_ref().take(count).collect();
            page.cohorts = cohorts.by_ref().take(count).collect();
            if page.features.len() != count || page.cohorts.len() != count {
                return Err(conflict("comparison_freeze_rows").into());
            }
            page.content_hash = page.fingerprint(&request.rules)?;
            result.pages.push(page);
        }
        if features.next().is_some() || cohorts.next().is_some() {
            return Err(conflict("comparison_freeze_rows").into());
        }
        size(&result, maximum)?;
        check()?;
        Ok(result)
    }
    pub fn header(&self) -> &ComparisonFrozenHeader {
        &self.header
    }
    pub fn pages(&self) -> &[ComparisonFrozenPage] {
        &self.pages
    }
    pub(crate) fn into_parts(self) -> (ComparisonFrozenHeader, Vec<ComparisonFrozenPage>) {
        (self.header, self.pages)
    }
}

pub struct ValidatedComparisonHeader<'a> {
    header: &'a ComparisonFrozenHeader,
    schema: ComparisonModelSchema,
}
impl ComparisonFrozenHeader {
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn original(&self) -> &ResearchView {
        &self.original
    }
    pub fn plan(&self) -> &ComparisonWorkPlanRecord {
        &self.plan
    }
    pub fn fingerprint(&self) -> Result<String> {
        size(self, ComparisonRules::baseline().maximum_frozen_bytes)?;
        Ok(content_hash(&(
            &self.version,
            &self.original,
            &self.definitions,
            &self.sources,
            &self.cohort_summary,
            &self.days,
            &self.plan,
        ))?)
    }

    /// The repository must bind expected_hash and the physically verified original view.
    /// A caller's self-consistent JSON is not proof of an existing database registration.
    pub fn validate<'a>(
        &'a self,
        request: &ComparisonRequest,
        original: &ResearchView,
        expected_hash: &str,
        build: &str,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<ValidatedComparisonHeader<'a>> {
        check()?;
        request.validate_original(original)?;
        let rules = &request.rules;
        size(&(self, request, original), rules.maximum_frozen_bytes)?;
        if self.version != COMPARISON_FROZEN_VERSION
            || !digest(expected_hash)
            || self.content_hash != expected_hash
            || self.fingerprint()? != expected_hash
            || &self.original != original
            || self.plan.request_hash != request.business_hash(build)?
            || self.plan.build_fingerprint != build
            || self.plan.registered_samples != original.counts.registered
        {
            return Err(conflict("comparison_frozen_header").into());
        }
        let schema = comparison_model_schema(&original.capabilities, rules)?;
        schema.validate_inventory(&self.definitions)?;
        let summary = &self.cohort_summary;
        if self.plan.model_schema_hash != schema.content_hash()
            || summary.original != original.context
            || summary.request_hash != self.plan.request_hash
            || summary.build_fingerprint != build
            || summary.feature_ledger_hash != self.plan.feature_ledger_hash
            || summary.model_schema_hash != schema.content_hash()
            || summary.original_capabilities_hash != schema.original_capabilities_hash()
            || summary.original_counts != original.counts
            || summary.track != original.configuration.track
            || summary.model_capabilities != original.capabilities.baselines
            || summary.limited_scope != original.capabilities.limited_scope
            || summary.research_eligible
            || summary.models.keys().copied().collect::<Vec<_>>() != ResearchBaseline::ALL
            || self.days.len() != original.capabilities.sources.len()
            || self
                .days
                .iter()
                .try_fold(0usize, |n, d| n.checked_add(d.candidates))
                != Some(original.counts.registered)
        {
            return Err(conflict("comparison_frozen_origin").into());
        }
        for (ordinal, (day, source)) in self
            .days
            .iter()
            .zip(&original.capabilities.sources)
            .enumerate()
        {
            check()?;
            day.context.validate()?;
            if day.ordinal != ordinal
                || day.context.trigger_at != source.as_of
                || day.context.mode != source.mode
                || day.context.provenance != source.provenance
                || !digest(&day.candidate_day_hash)
                || !digest(&day.content_hash)
                || day
                    .source_material_hashes
                    .keys()
                    .copied()
                    .collect::<Vec<_>>()
                    != ComparisonMaterialKind::ALL
                || day.source_material_hashes.values().any(|s| !digest(s))
            {
                return Err(conflict("comparison_frozen_days").into());
            }
        }
        let first = &original.capabilities.sources[0];
        for (hash, source) in &self.sources {
            check()?;
            source.validate_for(&ComparisonFeatureContext {
                trigger_at: original.context.read_as_of,
                mode: first.mode,
                provenance: first.provenance,
            })?;
            if &source.fingerprint()? != hash {
                return Err(conflict("comparison_frozen_sources").into());
            }
        }
        let held = size(
            &(self, request, original, &schema),
            rules.maximum_frozen_bytes,
        )?;
        self.plan.validate(
            rules,
            rules
                .maximum_frozen_bytes
                .checked_sub(held + 3)
                .ok_or_else(capacity)?,
            check,
        )?;
        check()?;
        Ok(ValidatedComparisonHeader {
            header: self,
            schema,
        })
    }
}

impl<'a> ValidatedComparisonHeader<'a> {
    pub(crate) fn for_registration(
        registration: &'a super::comparison_runs::ComparisonRegistration,
    ) -> Result<Self> {
        let header = registration.header();
        let schema =
            comparison_model_schema(&header.original.capabilities, &registration.request().rules)?;
        Ok(Self { header, schema })
    }
    pub fn header(&self) -> &ComparisonFrozenHeader {
        self.header
    }
    pub fn schema(&self) -> &ComparisonModelSchema {
        &self.schema
    }
}

fn capacity() -> crate::domain::error::DomainError {
    crate::domain::error::DomainError::new(
        "capacity_exceeded",
        "comparison_frozen_workspace",
        "frozen header, pages and validation workspace exceed shared capacity",
    )
}
