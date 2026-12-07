//! Actual complete write preparation; no current owner, receipt or SourceComplete authority.
use super::{
    comparison_queries::ComparisonReadContext,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_input_preparation::{
        Identity, PreparedValidationInputPage, PreparedValidationInputScan,
    },
    validation_input_reads::VerifiedValidationInputs,
    validation_preparation_encoding::encode,
    validation_registered_sources::RegistrationSourceCheck,
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_statistics_registration::ValidationStatisticsUsage,
    validation_work_plan::{
        ValidationStatisticsPlan, ValidationStatisticsWork, ValidationStatisticsWorkUnit,
    },
};
use crate::domain::{state_inputs::conflict, validation_rules::ValidationRules};
use serde::Serialize;
use uuid::Uuid;

const SCRATCH: usize = 65536;

/// A scan seals prepared inputs; it is not the later source statistics completion unit.
#[derive(Debug, PartialEq, Eq)]
pub enum ValidationInputWriteKind {
    Page {
        unit_ordinal: usize,
        unit_hash: String,
        page_ordinal: usize,
        first_sample: usize,
        samples: usize,
    },
    CompleteScan {
        pages: usize,
        registered_samples: usize,
    },
}

/// Original complete source/page or scan bytes, ready for a future owned atomic write.
/// ```compile_fail
/// let _: dx::application::validation_input_publication::PreparedValidationInputWrite = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn replace(p: &mut dx::application::validation_input_publication::PreparedValidationInputWrite) {
///     p.content().clear();
/// }
/// ```
#[derive(Debug)]
pub struct PreparedValidationInputWrite {
    protocol_id: Uuid,
    source_index: usize,
    plan_hash: String,
    statistics_hash: String,
    source_content: String,
    content: String,
    content_hash: String,
    kind: ValidationInputWriteKind,
    usage: ValidationStatisticsUsage,
}
impl PreparedValidationInputWrite {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn plan_hash(&self) -> &str {
        &self.plan_hash
    }
    pub fn statistics_hash(&self) -> &str {
        &self.statistics_hash
    }
    pub fn source_content(&self) -> &str {
        &self.source_content
    }
    pub(crate) fn source_text(&self) -> &String {
        &self.source_content
    }
    pub(crate) fn body_text(&self) -> &String {
        &self.content
    }
    pub fn content(&self) -> &str {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn kind(&self) -> &ValidationInputWriteKind {
        &self.kind
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
    pub fn retained_bytes(&self) -> usize {
        self.source_content.capacity() + self.content.capacity() + SCRATCH
    }
}

/// All borrowed proofs are actual originals. `reserved_bytes` includes any other live values.
pub struct ValidationInputPublicationPreparation<'a> {
    pub plan: &'a ValidationStatisticsPlan,
    pub encoding: &'a ValidationStatisticsEncoding,
    pub inputs: &'a VerifiedValidationInputs,
    pub previous_usage: ValidationStatisticsUsage,
    pub reserved_bytes: usize,
}

#[derive(Serialize)]
struct Source<'a> {
    job_id: Uuid,
    source_ordinal: usize,
    scenario_id: &'a str,
    comparison_job_id: Uuid,
    identity: Identity,
    comparison_context: &'a ComparisonReadContext,
    registered_samples: usize,
    expected_pages: usize,
}

impl ValidationInputPublicationPreparation<'_> {
    pub fn page(
        &self,
        page: &PreparedValidationInputPage,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<PreparedValidationInputWrite> {
        check()?;
        page.matches_inputs(self.inputs)?;
        let source = self.source(check)?;
        let unit = evaluation_units(
            self.plan.units(),
            source.source_ordinal,
            source.registered_samples,
            Some((
                page.evaluation().ordinal(),
                page.first_sample(),
                page.evaluation().rows().len(),
            )),
            check,
        )?
        .ok_or_else(|| conflict("validation_input_commit_page_unit"))?;
        if page.evaluation().publication().job_id != source.comparison_job_id {
            return Err(conflict("validation_input_commit_comparison").into());
        }
        let kind = ValidationInputWriteKind::Page {
            unit_ordinal: unit.ordinal,
            unit_hash: unit.content_hash.clone(),
            page_ordinal: page.evaluation().ordinal(),
            first_sample: page.first_sample(),
            samples: page.evaluation().rows().len(),
        };
        self.finish(
            source,
            page,
            page.retained_bytes(),
            page.content_hash(),
            kind,
            check,
        )
    }

    pub fn scan(
        &self,
        scan: &PreparedValidationInputScan,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<PreparedValidationInputWrite> {
        check()?;
        scan.matches_inputs(self.inputs)?;
        let source = self.source(check)?;
        evaluation_units(
            self.plan.units(),
            source.source_ordinal,
            source.registered_samples,
            None,
            check,
        )?;
        let expected = &self.inputs.original().origin().view().original.counts;
        if scan.scan().source_hash() != self.inputs.source_hash()
            || scan.scan().original_counts() != expected
            || scan.scan().pages() != source.expected_pages
            || scan.scan().model_rows() != source.registered_samples * 7
            || scan.scan().components() != source.registered_samples * 8
        {
            return Err(conflict("validation_input_commit_complete_scan").into());
        }
        let kind = ValidationInputWriteKind::CompleteScan {
            pages: source.expected_pages,
            registered_samples: source.registered_samples,
        };
        let retained = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                size(scan, ValidationRules::baseline().maximum_frozen_bytes)?,
                SCRATCH,
            ],
        )?;
        self.finish(source, scan, retained, scan.content_hash(), kind, check)
    }

    fn source(&self, check: RegistrationSourceCheck<'_>) -> Result<Source<'_>> {
        check()?;
        let parent = self.inputs.registration().document().parent();
        if self.plan.content_hash() != self.encoding.plan_hash()
            || self.plan.protocol_hash() != self.encoding.protocol_hash()
            || self.plan.parent_hash() != self.encoding.parent_hash()
            || self.plan.protocol_hash() != parent.protocol_hash()
            || self.plan.parent_hash() != parent.content_hash()
            || self.plan.retry() != &self.inputs.registration().document().request().retry
            || self.previous_usage.reference_visits
                < self
                    .encoding
                    .reference_visits()
                    .max(self.plan.reference_visits())
                    .max(self.inputs.original().reference_visits())
            || self.previous_usage.source_bytes < self.inputs.original().source_bytes_used()
        {
            return Err(conflict("validation_input_commit_original_plan").into());
        }
        self.previous_usage.validate()?;
        let view = self.inputs.original().origin().view();
        Ok(Source {
            job_id: self.inputs.registration().job().id,
            source_ordinal: self.inputs.source_index(),
            scenario_id: self.inputs.scenario_id(),
            comparison_job_id: view.context.job_id,
            identity: Identity::from_inputs(self.inputs)?,
            comparison_context: &view.context,
            registered_samples: view.original.counts.registered,
            expected_pages: view.plan.input_pages().len(),
        })
    }

    fn finish(
        &self,
        source: Source<'_>,
        original: &impl Serialize,
        retained: usize,
        hash: &str,
        kind: ValidationInputWriteKind,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<PreparedValidationInputWrite> {
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let source_size = size(&source, maximum)?;
        let content_size = size(original, maximum)?;
        let held = budget(
            maximum,
            &[
                self.reserved_bytes,
                self.inputs.retained_bytes(),
                self.plan.retained_bytes(),
                self.encoding.retained_bytes(),
                retained,
                SCRATCH,
            ],
        )?;
        let output = budget(maximum, &[source_size, content_size, SCRATCH])?;
        // Exact-size encoding never grows its buffer. Charge both output and encoding workspace.
        let workspace = budget(maximum, &[held, output, output])?;
        let rows = match kind {
            ValidationInputWriteKind::Page { samples, .. } => samples,
            ValidationInputWriteKind::CompleteScan { .. } => 0,
        };
        let usage =
            self.previous_usage
                .charge(0, self.plan.units().len() + rows * 8 + 6, workspace)?;
        check()?;
        let result = PreparedValidationInputWrite {
            protocol_id: source.job_id,
            source_index: source.source_ordinal,
            plan_hash: self.plan.content_hash().into(),
            statistics_hash: self.encoding.content_hash().into(),
            source_content: encode(&source, source_size, check)?,
            content: encode(original, content_size, check)?,
            content_hash: hash.into(),
            kind,
            usage,
        };
        check()?;
        Ok(result)
    }
}

// Verify every original page in this source. Other work never substitutes for a page or zero.
pub(super) fn evaluation_units<'a>(
    units: &'a [ValidationStatisticsWorkUnit],
    source: usize,
    rows: usize,
    wanted: Option<(usize, usize, usize)>,
    check: RegistrationSourceCheck<'_>,
) -> Result<Option<&'a ValidationStatisticsWorkUnit>> {
    let rules = ValidationRules::baseline();
    if source >= 16 || rows > rules.maximum_samples || units.len() > rules.maximum_work_units {
        return Err(conflict("validation_input_commit_scope").into());
    }
    let mut pages = 0;
    let mut selected = None;
    for (index, unit) in units.iter().enumerate() {
        check()?;
        if unit.ordinal != index {
            return Err(conflict("validation_input_commit_unit_order").into());
        }
        if let ValidationStatisticsWork::EvaluationPage {
            source_index,
            page_ordinal,
            first_sample,
            samples,
        } = unit.work
        {
            if source_index != source {
                continue;
            }
            let first = pages * rules.batch_size;
            if page_ordinal != pages
                || first_sample != first
                || first >= rows
                || samples != (rows - first).min(rules.batch_size)
            {
                return Err(conflict("validation_input_commit_page_range").into());
            }
            if let Some(coordinates) = wanted
                && coordinates == (page_ordinal, first_sample, samples)
            {
                selected = Some(unit);
            }
            pages += 1;
        }
    }
    if pages != rows.div_ceil(rules.batch_size) || (wanted.is_some() && selected.is_none()) {
        return Err(conflict("validation_input_commit_page_inventory").into());
    }
    check()?;
    Ok(selected)
}

#[cfg(test)]
#[path = "validation_input_publication_tests.rs"]
mod tests;
