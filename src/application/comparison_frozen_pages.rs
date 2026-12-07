use super::*;
use crate::{
    application::{
        comparison_cohorts::ComparisonCohortRow,
        comparison_samples::ComparisonSampleFeatures,
        comparison_work_plan::COMPARISON_WORK_VERSION,
        research_pages::{ResearchPageProgress, ResearchSamplePage},
    },
    domain::comparison_cohorts::{ComparisonCohortInput, select_comparison_sample},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonFrozenPage {
    pub(crate) version: String,
    pub(crate) header_hash: String,
    pub(crate) ordinal: usize,
    pub(crate) original_page_hash: String,
    pub(crate) features: Vec<ComparisonSampleFeatures>,
    pub(crate) cohorts: Vec<ComparisonCohortRow>,
    pub(crate) content_hash: String,
}
impl ComparisonFrozenPage {
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn fingerprint(&self, rules: &ComparisonRules) -> Result<String> {
        rules.validate()?;
        if self.features.len() > rules.batch_size || self.cohorts.len() > rules.batch_size {
            return Err(conflict("comparison_frozen_page_count").into());
        }
        size(self, rules.maximum_batch_bytes)?;
        Ok(content_hash(&(
            &self.version,
            &self.header_hash,
            self.ordinal,
            &self.original_page_hash,
            &self.features,
            &self.cohorts,
        ))?)
    }
}

pub struct ValidatedComparisonPage<'a> {
    page: &'a ComparisonFrozenPage,
}
impl ValidatedComparisonPage<'_> {
    pub fn features(&self) -> &[ComparisonSampleFeatures] {
        &self.page.features
    }
    pub fn cohorts(&self) -> &[ComparisonCohortRow] {
        &self.page.cohorts
    }
    pub fn ordinal(&self) -> usize {
        self.page.ordinal
    }
    pub fn content_hash(&self) -> &str {
        &self.page.content_hash
    }
}

impl ValidatedComparisonHeader<'_> {
    pub fn validate_page<'a>(
        &self,
        page: &'a ComparisonFrozenPage,
        original: &ResearchSamplePage,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<ValidatedComparisonPage<'a>> {
        self.validate_page_reserved(page, original, 0, check)
    }
    pub(crate) fn validate_page_reserved<'a>(
        &self,
        page: &'a ComparisonFrozenPage,
        original: &ResearchSamplePage,
        reserved: usize,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<ValidatedComparisonPage<'a>> {
        check()?;
        let header = self.header;
        let rules = ComparisonRules::baseline();
        let allowance = rules
            .maximum_frozen_bytes
            .checked_sub(reserved)
            .ok_or_else(capacity)?;
        let held = reserved + size(&(header, &self.schema, page, original), allowance)?;
        original.validate_against(&header.original)?;
        let expected = header
            .plan
            .input_pages
            .get(page.ordinal)
            .ok_or_else(|| conflict("comparison_frozen_page_ordinal"))?;
        if page.version != COMPARISON_FROZEN_VERSION
            || page.header_hash != header.content_hash
            || page.ordinal != original.batch.ordinal
            || page.original_page_hash != original.batch.content_hash
            || page.features.len() != expected.samples
            || page.cohorts.len() != expected.samples
            || page.content_hash != page.fingerprint(&rules)?
        {
            return Err(conflict("comparison_frozen_page").into());
        }
        let mut roots = Vec::with_capacity(expected.samples);
        for ((feature, cohort), row) in page
            .features
            .iter()
            .zip(&page.cohorts)
            .zip(&original.batch.samples)
        {
            check()?;
            feature.validate_against(
                row,
                self.schema.feature_schema_hash(),
                &header.definitions,
                &header.sources,
                &rules,
            )?;
            size(cohort, rules.maximum_sample_bytes)?;
            let binding = &feature.original;
            let available = rules
                .maximum_frozen_bytes
                .checked_sub(held + 3)
                .ok_or_else(capacity)?;
            let selection = select_comparison_sample(
                &self.schema,
                header.original.configuration.track,
                ComparisonCohortInput {
                    context: &binding.context,
                    cells: &feature.cells,
                    isolation: &binding.isolation,
                    label: binding.outcome.label.as_ref(),
                },
                &header.sources,
                &rules,
            )?;
            size(&(&selection, &roots), available)?;
            if cohort.ordinal != row.ordinal
                || cohort.original_sample_hash != row.content_hash
                || cohort.feature_row_hash != feature.content_hash
                || cohort.original_dependency != row.dependency
                || cohort.selection != selection
            {
                return Err(conflict("comparison_frozen_selection").into());
            }
            drop(selection);
            roots.push((
                binding.sample_id.as_str(),
                binding.original_sample_hash.as_str(),
                feature.content_hash.as_str(),
                cohort.selection.content_hash.as_str(),
            ));
            size(&roots, available)?;
        }
        if content_hash(&(
            COMPARISON_WORK_VERSION,
            &header.plan.range_hash,
            &header.plan.request_hash,
            expected.first_sample,
            &roots,
        ))? != expected.content_hash
        {
            return Err(conflict("comparison_frozen_input_root").into());
        }
        check()?;
        Ok(ValidatedComparisonPage { page })
    }
}

/// Full collection is separate from validating an individual worker input page.
pub struct ComparisonFrozenProgress<'a, 'b> {
    header: &'a ValidatedComparisonHeader<'b>,
    original: ResearchPageProgress<'b>,
}
impl<'a, 'b> ComparisonFrozenProgress<'a, 'b> {
    pub fn new(header: &'a ValidatedComparisonHeader<'b>) -> Result<Self> {
        Ok(Self {
            header,
            original: ResearchPageProgress::new(&header.header.original)?,
        })
    }
    pub fn accept(
        &mut self,
        page: &ComparisonFrozenPage,
        original: &ResearchSamplePage,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<()> {
        self.header.validate_page(page, original, check)?;
        self.original.accept(original)
    }
    pub fn finish(self) -> Result<()> {
        self.original.finish()?;
        Ok(())
    }
}
