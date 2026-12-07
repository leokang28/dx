//! Borrow complete original dependency evidence, anchored to an actual comparison publication.
use super::{
    comparison_queries::ComparisonReadContext,
    comparison_samples::{ComparisonSampleBinding, size},
    comparison_summary_preparation::budget,
    error::Result,
    research_queries::{ResearchReadContext, ResearchView},
    research_runs::ResearchRegistration,
    research_samples::{ResearchSamplePosition, ResearchSamplePreparation},
    research_source_index::ResearchSourceIndex,
    validation_evaluation_pages::ValidationEvaluationPage,
    validation_evaluation_source::ValidationEvaluationSource,
};
use crate::domain::{
    policy::content_hash, research_dependencies::ResearchDependencySample,
    research_isolation::ResearchIsolatedSample, research_partitions::ResearchPartitionAssignment,
    state_inputs::conflict,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-dependency-source-v1";
const SCRATCH: usize = 32 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

/// Complete original evidence, never a self-declared ledger or a successful-row subset.
/// ```compile_fail
/// let _: dx::application::validation_dependencies::ValidationDependencySource<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationDependencySource<'a> {
    version: &'static str,
    source_hash: &'a str,
    scenario_id: &'a str,
    source_scenario_id: &'a str,
    comparison_context: &'a ComparisonReadContext,
    research_context: &'a ResearchReadContext,
    content_hash: String,
    #[serde(skip)]
    registration: &'a ResearchRegistration,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    source_reserved: usize,
    #[serde(skip)]
    maximum_bytes: usize,
}

impl<'a> ValidationDependencySource<'a> {
    /// The existing source supplies physical authority. Hash both complete bodies only once.
    /// `reserved` includes all other live material, excluding source and this registration.
    /// ```compile_fail
    /// use dx::application::{validation_dependencies::ValidationDependencySource,
    /// research_runs::ResearchRegistration, comparison_queries::ComparisonView};
    /// fn bypass(view: &ComparisonView, registration: &ResearchRegistration) {
    ///     let _ = ValidationDependencySource::bind(view, registration, 0, &|| Ok(()));
    /// }
    /// ```
    pub fn bind(
        source: &'a ValidationEvaluationSource<'_>,
        registration: &'a ResearchRegistration,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        let maximum = source.rules.maximum_frozen_bytes;
        let prepared = &registration.prepared;
        let bytes = size(registration, maximum)?;
        let retained = budget(maximum, &[bytes, SCRATCH])?;
        let source_reserved = budget(maximum, &[source.reserved, source.retained])?;
        let workspace = budget(
            maximum,
            &[
                size(&prepared.source, maximum)?.max(size(&prepared.preparation, maximum)?),
                SCRATCH,
            ],
        )?;
        budget(
            maximum,
            &[source_reserved, reserved, retained, workspace, workspace],
        )?;
        if prepared.preparation.samples.len() > source.rules.maximum_samples {
            return Err(conflict("validation_dependency_population").into());
        }
        verify_registration(&source.view().original, registration, check)?;
        let mut result = Self {
            version: VERSION,
            source_hash: source.content_hash(),
            scenario_id: source.scenario_id(),
            source_scenario_id: source.source_scenario_id(),
            comparison_context: &source.view().context,
            research_context: &source.view().original.context,
            content_hash: String::new(),
            registration,
            retained,
            source_reserved,
            maximum_bytes: maximum,
        };
        let encoded = size(&result, maximum)?;
        budget(
            maximum,
            &[
                source_reserved,
                reserved,
                retained,
                encoded,
                encoded,
                SCRATCH,
            ],
        )?;
        result.content_hash = content_hash(&(VERSION, &result))?;
        check()?;
        Ok(result)
    }

    pub fn preparation(&self) -> &ResearchSamplePreparation {
        &self.registration.prepared.preparation
    }
    pub(super) fn original_target(&self) -> &crate::domain::research_request::ResearchTarget {
        &self.registration.request.target
    }
    pub(super) fn preparation_hash(&self) -> &str {
        &self.registration.prepared.content_hash
    }
    /// Calendar, canonical snapshots and physical ancestry aliases remain complete and immutable.
    pub fn original_source(&self) -> &ResearchSourceIndex {
        &self.registration.prepared.source
    }
    pub fn source_hash(&self) -> &str {
        self.source_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Includes the borrowed original registration; source/models and other live values are separate.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    /// All material already held by this proof, including its original source and models.
    pub(super) fn working_bytes(&self) -> Result<usize> {
        budget(self.maximum_bytes, &[self.source_reserved, self.retained])
    }

    /// Check one actual complete page; the original evaluation scan still proves full coverage.
    /// Caller reservation includes any live original input/prediction pages and other results.
    pub fn verify_page(
        &self,
        page: &ValidationEvaluationPage,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        budget(
            self.maximum_bytes,
            &[
                self.source_reserved,
                self.retained,
                reserved,
                size(page, self.maximum_bytes)?,
                SCRATCH,
            ],
        )?;
        let prepared = self.preparation();
        let plan = prepared
            .batches
            .get(page.ordinal())
            .ok_or_else(|| conflict("validation_dependency_page"))?;
        if page.source_hash() != self.source_hash
            || plan.ordinal != page.ordinal()
            || page.rows().is_empty()
            || page.rows().len() != plan.samples
        {
            return Err(conflict("validation_dependency_page").into());
        }
        for (offset, row) in page.rows().iter().enumerate() {
            check()?;
            let ordinal = plan
                .first_sample
                .checked_add(offset)
                .ok_or_else(|| conflict("validation_dependency_row"))?;
            let position = prepared
                .samples
                .get(ordinal)
                .ok_or_else(|| conflict("validation_dependency_row"))?;
            let partition = prepared
                .partitions
                .assignments
                .get(position.partition)
                .ok_or_else(|| conflict("validation_dependency_row"))?;
            let isolation = prepared
                .isolation
                .samples
                .get(position.isolation)
                .ok_or_else(|| conflict("validation_dependency_row"))?;
            let dependency = prepared
                .dependencies
                .samples
                .get(ordinal)
                .ok_or_else(|| conflict("validation_dependency_row"))?;
            verify_row(
                ordinal,
                row.original(),
                position,
                partition,
                isolation,
                dependency,
            )?;
        }
        check()?;
        Ok(())
    }
}

fn verify_registration(
    original: &ResearchView,
    registration: &ResearchRegistration,
    check: Check<'_>,
) -> Result<()> {
    let context = &original.context;
    let prepared = &registration.prepared;
    let preparation = &prepared.preparation;
    if registration.job_id != context.job_id
        || registration.registered_at != context.registered_at
        || registration.business_hash != context.business_hash
        || registration.request != original.configuration
        || prepared.build_fingerprint != context.build_fingerprint
        || prepared.content_hash != context.preparation_hash
        || prepared.source.content_hash != context.source_index_hash
        || preparation.counts != original.counts
        || preparation.dependencies.counts != original.dependencies
        || preparation.samples.len() != original.counts.registered
        || preparation.dependencies.samples.len() != original.counts.registered
        || preparation.batches.len() != original.batches.len()
        || preparation
            .batches
            .iter()
            .zip(&original.batches)
            .any(|(plan, index)| plan != &index.plan)
    {
        return Err(conflict("validation_dependency_original_registration").into());
    }
    check()?;
    // The actual original view anchors both complete roots. Never trust the fields alone.
    if prepared.fingerprint(&registration.request)? != context.preparation_hash {
        return Err(conflict("validation_dependency_preparation_body").into());
    }
    check()?;
    if prepared.source.fingerprint(&registration.request)? != context.source_index_hash {
        return Err(conflict("validation_dependency_source_body").into());
    }
    check()?;
    Ok(())
}

fn verify_row(
    ordinal: usize,
    row: &ComparisonSampleBinding,
    position: &ResearchSamplePosition,
    partition: &ResearchPartitionAssignment,
    isolation: &ResearchIsolatedSample,
    dependency: &ResearchDependencySample,
) -> Result<()> {
    if row.ordinal != ordinal
        || row.sample_id != position.sample_id
        || row.original_sample_hash != position.sample_hash
        || row.partition != *partition
        || row.isolation != *isolation
        || row.dependency != *dependency
        || row.snapshot_id != dependency.input.snapshot_id
    {
        return Err(conflict("validation_dependency_row").into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "validation_dependencies_tests.rs"]
mod tests;
